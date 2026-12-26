//! The window: one GPUI entity ([`AmApp`]) owning all UI state. Regions render from
//! `region::render(app, &Moment, window, cx)`; key presses go through `keymap` into
//! [`AmApp::apply`].

mod battery;
mod charts;
mod classic;
mod detail;
mod keys;
mod kit;
mod meters;
mod overlays;
mod paint;
mod procs;
mod setup;
mod signal;
mod top;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

use gpui::{Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Task, Window, div, prelude::*};

use crate::columns::{ColId, ORDERS};
use crate::history::{Blank, History, ProcSeries, SysSeries, Window as TimeWindow};
use crate::keymap::{self, Action, Box_, DetailTab, Modal, Mode};
use crate::model::{Event, Key, Kind, PowerFrame, ProcRow, Snapshot, SysFrame};
use crate::power::{self, PowerSeries};
use crate::sampler::{self, Cmd};
use crate::settings::{LAYOUTS, RangeKind, Settings};
use crate::sys::act::{self, Outcome, Strace};
use crate::sys::inspect::{self, Inspect};
use crate::table::{self, Filter, VisRow};
use crate::theme::{self, Design, Theme, ThemeName};

/// Everything the regions need about the moment on screen.
pub struct Moment {
    /// Newest data time.
    pub now: f64,
    pub win: TimeWindow,
    /// Cursor time and bucket.
    pub t: f64,
    pub idx: usize,
    pub live: bool,
    pub frame: SysFrame,
    pub rows: Arc<Vec<ProcRow>>,
    /// False when no per-process history reaches the cursor.
    pub have_rows: bool,
    pub snap: Option<Arc<Snapshot>>,
    pub vis: Vec<VisRow>,
    pub sel: Option<usize>,
    /// The chosen process (index into `rows`) while the list is empty: the panel keeps it.
    pub unlisted: Option<usize>,
    /// The chosen process has ended and left the list: its last row, as the panel shows it.
    pub ended: Option<ProcRow>,
    pub series: Arc<SysSeries>,
    /// Keys started / exiting near the cursor.
    pub new_keys: HashSet<Key>,
    pub old_keys: HashSet<Key>,
    /// The battery at the cursor (None without a battery, or no sample near the cursor).
    pub power: Option<PowerFrame>,
    /// The draw averaged over the 5 minutes before the cursor (on battery only).
    pub avg_draw: Option<f32>,
    /// Bucketed battery series (None on a machine without a battery).
    pub pseries: Option<Arc<PowerSeries>>,
    /// The cursor sits in a hole in the battery samples (suspend, nothing recording).
    pub pgap: Option<power::Gap>,
    /// Nothing was measured at the cursor: the machine was off or asleep, or nobody recorded.
    pub gone: Option<Blank>,
}

impl Moment {
    pub fn sel_row(&self) -> Option<&ProcRow> {
        self.sel.and_then(|i| self.vis.get(i)).map(|v| v.ix).or(self.unlisted).map(|i| &self.rows[i]).or(self.ended.as_ref())
    }
    /// The chosen process, if there is still something to act on.
    pub fn alive_row(&self) -> Option<&ProcRow> {
        self.sel_row().filter(|r| r.state != 'X')
    }
    pub fn frac(&self) -> f32 {
        if self.win.n > 1 { self.idx as f32 / (self.win.n - 1) as f32 } else { 1.0 }
    }
}

/// What the view was paused on. The history goes on meanwhile: a job may be found only later
/// that had begun before, and a process may end.
struct Frozen {
    snap: Arc<Snapshot>,
    events: Vec<Event>,
}

impl Frozen {
    fn at(snap: &Arc<Snapshot>, hist: &History) -> Frozen {
        Frozen { snap: snap.clone(), events: hist.events.iter().cloned().collect() }
    }

    fn runs(&self, key: Key) -> bool {
        self.snap.procs.iter().any(|r| r.key == key)
    }
}

/// The chosen process as it was last seen: it stays chosen after its end.
pub struct Chosen {
    pub row: ProcRow,
    /// Its line in the list.
    at: usize,
    /// When the live view first missed it.
    pub ended: Option<f64>,
}

/// What the choice comes to at the moment on screen.
#[derive(Debug, PartialEq)]
enum Found {
    /// A line of the list.
    Line(usize),
    /// It runs, but the list is empty: an index into the rows.
    Unlisted(usize),
    /// It has ended and is no longer in the list: it stays chosen until the user moves on.
    Ended,
    /// It did not run at this moment of the past; it is there again when the cursor moves on.
    Away,
    /// A thread that is gone, or threads are hidden: its process.
    Process(u32),
    /// Nobody is chosen, or a filter hides the one who is: the first line.
    First,
}

fn find_chosen(rows: &[ProcRow], vis: &[VisRow], live: bool, pid: Option<u32>, known: Option<&ProcRow>) -> Found {
    let Some(pid) = pid else { return Found::First };
    // another process may have got the same number since
    let same = |r: &ProcRow| r.pid == pid && known.is_none_or(|k| k.key == r.key);
    if let Some(i) = vis.iter().position(|v| same(&rows[v.ix])) {
        return Found::Line(i);
    }
    if let Some(i) = rows.iter().position(same) {
        return if vis.is_empty() { Found::Unlisted(i) } else { Found::First };
    }
    match known {
        _ if !live || rows.is_empty() => Found::Away,
        Some(k) if k.kind == Kind::Thread && rows.iter().any(|r| r.pid == k.ppid) => Found::Process(k.ppid),
        Some(_) => Found::Ended,
        None => Found::First,
    }
}

/// The line `d` steps from the chosen one. `gone`: it has ended, and where it was; the line
/// after it has moved up into its place.
fn line_from(sel: Option<usize>, gone: Option<usize>, d: isize) -> isize {
    match (sel, gone) {
        (Some(s), _) => s as isize + d,
        (None, Some(at)) if d > 0 => at as isize + d - 1,
        (None, Some(at)) => at as isize + d,
        (None, None) => d - 1,
    }
}

/// The highlight of an open dropdown while it is on no line (what is set is not in the menu):
/// one step from here is the first line.
const NOWHERE: usize = usize::MAX;

/// (window, history version, keys, series)
type PSeriesCache = (TimeWindow, u64, Vec<Key>, Arc<HashMap<Key, ProcSeries>>);

/// A process that has ended, as its last row: it no longer does anything.
fn ended_row(r: &ProcRow) -> ProcRow {
    ProcRow { state: 'X', cpu: 0.0, gpu: 0.0, io_rate: 0.0, rd_rate: 0.0, wr_rate: 0.0, ..r.clone() }
}

type Probe = Rc<Cell<Option<Bounds<Pixels>>>>;

pub struct AmApp {
    pub focus: FocusHandle,
    pub hist: Arc<RwLock<History>>,
    cmd: mpsc::Sender<Cmd>,
    pub snap: Option<Arc<Snapshot>>,
    frozen: Option<Frozen>,
    pub s: Settings,
    pub cursor: Option<f64>,
    pub hover: Option<f64>,
    pub paused: bool,
    pub sel: Option<u32>,
    pub chosen: Option<Chosen>,
    pub tags: HashSet<u32>,
    pub collapsed: HashSet<u32>,
    pub follow: Option<u32>,
    pub user: Option<u32>,
    /// The search: narrows the list while it is not empty.
    pub filter: String,
    /// Typing into it.
    pub finding: bool,
    pub modal: Option<Modal>,
    pub mi: usize,
    pub sig: i32,
    sig_buf: String,
    pub setup_tab: usize,
    pub setup_screen: usize,
    /// What the open signal dialog is about.
    pub stop: signal::Stop,
    /// Setup: the control the arrows are on (`None`: on the page names), the open
    /// theme menu, the page's scroll and whether to bring the control into view.
    pub setup_at: Option<setup::Ctl>,
    pub setup_menu: bool,
    pub setup_scroll: gpui::ScrollHandle,
    pub setup_reveal: Rc<Cell<bool>>,
    pub dtab: DetailTab,
    /// Narrow windows only: the panel of the chosen process is open over the list.
    pub side_open: bool,
    pub iface: usize,
    /// What the last action did, shown in the footer for a few seconds.
    pub toast: Option<(String, Instant)>,
    /// The window's width and its class, taken at every render.
    pub win_w: f32,
    pub widths: kit::Widths,
    pub scroll_top: usize,
    pub body_rows: Rc<Cell<usize>>,
    /// Width of the process table (measured while painting; 0 until then).
    pub table_w: Rc<Cell<f32>>,
    reveal: bool,
    pub chart_probe: Probe,
    pub chart_w: Rc<Cell<f32>>,
    /// The scrubber of the classic design.
    slider_probe: Probe,
    // history: the pointer drags the time cursor; the stretches without data (charts.rs)
    pub time_drag: Rc<Cell<bool>>,
    blanks: charts::BlanksCache,
    dying: Vec<(Instant, ProcRow)>,
    hist_rows: Option<(f64, u64, Arc<Vec<ProcRow>>)>,
    series: Option<(TimeWindow, u64, Arc<SysSeries>)>,
    pseries: Option<PSeriesCache>,
    power_series: Option<(TimeWindow, u64, Arc<PowerSeries>)>,
    /// (sample count, last sample time) → the battery view's report.
    battery_report: Option<((usize, f64), Arc<power::Report>)>,
    battery_scroll: gpui::ScrollHandle,
    pub inspect: Option<Inspect>,
    inspect_at: Option<(u32, Instant)>,
    inspect_task: Option<Task<()>>,
    pub strace: Option<Strace>,
    pub strace_err: Option<String>,
    // what the panel of the chosen process keeps
    panel: detail::Panel,
    strace_tx: mpsc::Sender<()>,
    theme_forced: bool,
    theme_seen: Option<(Option<SystemTime>, String)>,
    _tasks: Vec<Task<()>>,
}

impl AmApp {
    pub fn new(theme_forced: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut s = Settings::load();
        // a theme picked in Setup, unless the command line names one
        if let Some(name) = s.own_theme().filter(|_| !theme_forced) {
            cx.set_global(Theme::resolved(name, cx));
        }
        s.use_design(theme::theme(cx).name.design());
        s.match_preset();
        let hist = Arc::new(RwLock::new(History::new()));
        let (tx, rx) = smol::channel::bounded::<Arc<Snapshot>>(2);
        let cmd = sampler::spawn(hist.clone(), Some(tx), Duration::from_millis(s.interval_ms));
        let _ = cmd.send(Cmd::Threads(!s.display.hide_threads));
        let focus = cx.focus_handle();
        focus.focus(window);

        let mut tasks = Vec::new();
        // live snapshots
        tasks.push(cx.spawn(async move |this, cx| {
            while let Ok(snap) = rx.recv().await {
                if this.update(cx, |app, cx| app.on_snapshot(snap, cx)).is_err() {
                    break;
                }
            }
        }));
        // strace output, theme file, toasts: a light 250 ms tick
        let (strace_tx, strace_rx) = mpsc::channel::<()>();
        tasks.push(cx.spawn(async move |this, cx| {
            let mut n = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                n = n.wrapping_add(1);
                let mut strace_new = false;
                while strace_rx.try_recv().is_ok() {
                    strace_new = true;
                }
                let r = this.update(cx, |app, cx| {
                    if strace_new {
                        cx.notify();
                    }
                    if app.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_secs(6)) {
                        app.toast = None;
                        cx.notify();
                    }
                    if !app.dying.is_empty() && app.dying.iter().any(|d| d.0.elapsed() > Duration::from_millis(2000)) {
                        app.dying.retain(|d| d.0.elapsed() <= Duration::from_millis(2000));
                        cx.notify();
                    }
                    if n.is_multiple_of(4) {
                        app.check_theme(cx);
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        }));

        AmApp {
            focus,
            hist,
            cmd,
            snap: None,
            frozen: None,
            s,
            cursor: None,
            hover: None,
            paused: false,
            sel: None,
            chosen: None,
            tags: HashSet::new(),
            collapsed: HashSet::new(),
            follow: None,
            user: None,
            filter: String::new(),
            finding: false,
            modal: None,
            mi: 0,
            sig: 15,
            sig_buf: String::new(),
            setup_tab: 0,
            setup_screen: 0,
            stop: signal::Stop::default(),
            setup_at: None,
            setup_menu: false,
            setup_scroll: gpui::ScrollHandle::new(),
            setup_reveal: Rc::new(Cell::new(false)),
            dtab: DetailTab::Info,
            side_open: false,
            iface: 0,
            toast: None,
            win_w: 1232.,
            widths: kit::Widths::of(1232.),
            scroll_top: 0,
            body_rows: Rc::new(Cell::new(20)),
            table_w: Rc::new(Cell::new(0.)),
            reveal: true,
            chart_probe: Rc::new(Cell::new(None)),
            chart_w: Rc::new(Cell::new(1160.0)),
            slider_probe: Rc::new(Cell::new(None)),
            time_drag: Rc::new(Cell::new(false)),
            blanks: Default::default(),
            dying: Vec::new(),
            hist_rows: None,
            series: None,
            pseries: None,
            power_series: None,
            battery_report: None,
            battery_scroll: gpui::ScrollHandle::new(),
            inspect: None,
            inspect_at: None,
            inspect_task: None,
            strace: None,
            strace_err: None,
            panel: detail::Panel::default(),
            strace_tx,
            theme_forced,
            theme_seen: None,
            _tasks: tasks,
        }
    }

    fn on_snapshot(&mut self, snap: Arc<Snapshot>, cx: &mut Context<Self>) {
        if self.snap.as_ref().is_some_and(|p| p.seq >= snap.seq) {
            return;
        }
        if let Some(prev) = &self.snap
            && self.s.display.highlight
        {
            let alive: HashSet<(u32, Key)> = snap.procs.iter().map(|r| (r.pid, r.key)).collect();
            for r in prev.procs.iter() {
                if r.kind != Kind::Thread && !alive.contains(&(r.pid, r.key)) {
                    self.dying.push((Instant::now(), ended_row(r)));
                }
            }
        }
        if let Some(f) = self.follow
            && !self.paused
            && !snap.procs.iter().any(|r| r.pid == f)
        {
            self.follow = None;
            self.toast("The process it followed has ended".into());
        }
        self.snap = Some(snap);
        if let Some((pid, at)) = self.inspect_at
            && !self.paused
            && at.elapsed() > Duration::from_secs(2)
            && self.dtab != DetailTab::Info
        {
            self.load_inspect(pid, cx);
        }
        if !self.paused {
            cx.notify();
        }
    }

    fn check_theme(&mut self, cx: &mut Context<Self>) {
        if self.theme_forced || self.s.own_theme().is_some() {
            return;
        }
        let path = theme::state_file();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if self.theme_seen.as_ref().is_some_and(|s| s.0 == mtime) {
            return;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let changed = self.theme_seen.as_ref().is_none_or(|s| s.1 != text);
        self.theme_seen = Some((mtime, text.clone()));
        if changed
            && let Some(name) = ThemeName::from_label(&text)
            && theme::theme(cx).name != name
        {
            self.wear(name, cx);
        }
    }

    /// Another theme, and with it maybe the other design: what is chosen, open and typed stays.
    fn wear(&mut self, name: ThemeName, cx: &mut Context<Self>) {
        cx.set_global(Theme::resolved(name, cx));
        cx.notify();
        if self.s.design() == name.design() {
            return;
        }
        self.s.use_design(name.design());
        self.s.match_preset();
        // the places of the arrows and the lines of the order menu are not the same
        (self.setup_at, self.setup_menu) = (None, false);
        match self.modal {
            Some(Modal::Sort) => self.mi = self.sort_line(),
            Some(Modal::Layout | Modal::Iface) => self.modal = None,
            _ => {}
        }
        self.setup_screen = self.setup_screen.min(self.s.screens.len() - 1);
        self.hover = None;
        self.reveal = true;
    }

    /// Drawn as before Lumen (`classic`).
    fn is_classic(&self) -> bool {
        self.s.design() == Design::Classic
    }

    /// Where the order is in the open menu.
    fn sort_line(&self) -> usize {
        let place = if self.is_classic() { self.s.cols().iter().position(|c| *c == self.s.sort) } else { ORDERS.iter().position(|o| o.0 == self.s.sort) };
        place.unwrap_or(NOWHERE)
    }

    pub fn set_theme(&mut self, name: ThemeName, cx: &mut Context<Self>) {
        self.wear(name, cx);
        // Picking one by hand wins over the shell's state file until it changes again.
        self.theme_forced = false;
        let path = theme::state_file();
        self.theme_seen = Some((std::fs::metadata(&path).and_then(|m| m.modified()).ok(), std::fs::read_to_string(&path).unwrap_or_default()));
        cx.notify();
    }

    pub fn toast(&mut self, text: String) {
        self.toast = Some((text, Instant::now()));
    }

    fn save_settings(&self, cx: &mut Context<Self>) {
        let json = self.s.to_json();
        cx.background_spawn(async move {
            let p = crate::settings::path();
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, json);
        })
        .detach();
    }

    // ── the moment on screen ──────────────────────────────────────────────

    pub fn mode(&self) -> Mode {
        if let Some(m) = self.modal {
            Mode::Modal(m)
        } else if self.finding {
            Mode::Find
        } else {
            Mode::Main
        }
    }

    fn shown_snap(&self) -> Option<Arc<Snapshot>> {
        self.frozen.as_ref().map(|f| f.snap.clone()).or_else(|| self.snap.clone())
    }

    /// The events that touch a window: while paused, those known then.
    fn events_in(&self, w: &TimeWindow) -> Vec<Event> {
        match &self.frozen {
            Some(f) => crate::history::within(&f.events, w),
            None => self.hist.read().map(|h| h.events_in(w)).unwrap_or_default(),
        }
    }

    /// When a process ended, as far as the view knows: one that ended after the pause runs.
    fn ended_at(&self, h: &History, key: Key) -> Option<f64> {
        let m = h.metas.get(&key).filter(|m| !m.alive)?;
        self.frozen.as_ref().is_none_or(|f| !f.runs(key)).then_some(m.last_t)
    }

    pub fn window_now(&self) -> TimeWindow {
        let now = self.shown_snap().map(|s| s.t).unwrap_or_else(sampler::now_unix);
        let (n, step) = self.s.range.grid();
        TimeWindow::ending(now, n, step)
    }

    pub fn moment(&mut self) -> Moment {
        let snap = self.shown_snap();
        let now = snap.as_ref().map(|s| s.t).unwrap_or_else(sampler::now_unix);
        let win = self.window_now();
        let version = self.hist.read().map(|h| h.version).unwrap_or(0);

        let series = match &self.series {
            Some((w, v, s)) if *w == win && (*v == version || self.paused) => s.clone(),
            _ => {
                let s = Arc::new(self.hist.read().map(|h| h.sys_series(&win)).unwrap_or_default());
                self.series = Some((win, version, s.clone()));
                s
            }
        };

        let pinned = self.hover.or(self.cursor);
        let live = pinned.is_none();
        let (t, idx) = match pinned {
            Some(t) => {
                let i = win.clamp_index(t);
                (win.t_of(i).min(now), i)
            }
            None => (now, win.n - 1),
        };
        let mut have_rows = true;
        let (frame, rows) = if live {
            let frame = snap.as_ref().map(|s| s.frame.clone()).unwrap_or_default();
            let mut rows = snap.as_ref().map(|s| s.procs.clone()).unwrap_or_default();
            if !self.dying.is_empty() && !self.paused {
                let mut v: Vec<ProcRow> = (*rows).clone();
                let present: HashSet<u32> = v.iter().map(|r| r.pid).collect();
                v.extend(self.dying.iter().filter(|d| !present.contains(&d.1.pid)).map(|d| d.1.clone()));
                rows = Arc::new(v);
            }
            (frame, rows)
        } else {
            let h = self.hist.read();
            let frame = h.as_ref().ok().and_then(|h| h.sys_over(&win, idx).or_else(|| h.sys_at(t).cloned())).unwrap_or_default();
            let rows = match &self.hist_rows {
                Some((qt, v, r)) if *qt == t && (*v == version || self.paused) => r.clone(),
                _ => {
                    let r = h.as_ref().ok().and_then(|h| h.rows_at(t)).map(|(_, r)| r);
                    have_rows = r.is_some();
                    let r = Arc::new(r.unwrap_or_default());
                    drop(h);
                    self.hist_rows = Some((t, version, r.clone()));
                    r
                }
            };
            if rows.is_empty() {
                have_rows = false;
            }
            (frame, rows)
        };

        // new / exiting near the cursor
        let (mut new_keys, mut old_keys) = (HashSet::new(), HashSet::new());
        if self.s.display.highlight {
            let hl = (win.step * (win.n as f64 / 40.0).round().max(1.0)).max(3.0);
            for r in rows.iter() {
                if r.state == 'X' {
                    old_keys.insert(r.key);
                } else if t - r.start_t >= 0.0 && t - r.start_t <= hl && r.kind != Kind::Thread {
                    new_keys.insert(r.key);
                }
            }
            if !live && let Ok(h) = self.hist.read() {
                for r in rows.iter() {
                    if self.ended_at(&h, r.key).is_some_and(|end| end >= t && end - t <= hl) {
                        old_keys.insert(r.key);
                    }
                }
            }
        }

        let vis = table::build(&rows, &self.list_opts(), &Filter::parse(&self.filter), &self.collapsed);
        if let Some(f) = self.follow {
            self.sel = Some(f);
        }
        if self.chosen.as_ref().is_some_and(|c| Some(c.row.pid) != self.sel) {
            self.chosen = None;
        }
        let find = |app: &Self| find_chosen(&rows, &vis, live, app.sel, app.chosen.as_ref().map(|c| &c.row));
        let mut found = find(self);
        if let Found::Process(pid) = found {
            self.choose(pid);
            found = find(self);
        }
        if found == Found::First && !vis.is_empty() {
            self.choose(rows[vis[0].ix].pid);
            found = Found::Line(0);
        }
        let (mut sel, mut unlisted, mut ended) = (None, None, None);
        match found {
            Found::Line(i) => sel = Some(i),
            Found::Unlisted(i) => unlisted = Some(i),
            Found::Ended => {
                if let Some(c) = &mut self.chosen {
                    c.ended.get_or_insert(now);
                    ended = Some(ended_row(&c.row));
                }
            }
            Found::Away | Found::Process(_) | Found::First => {}
        }
        if let Some(r) = sel.map(|i| vis[i].ix).or(unlisted).map(|i| &rows[i]) {
            let was = self.chosen.take();
            let ended = match was.as_ref().and_then(|c| c.ended) {
                _ if r.state == 'X' => Some(was.as_ref().and_then(|c| c.ended).unwrap_or(now)),
                at if !live => at,
                _ => None,
            };
            self.chosen = Some(Chosen { row: r.clone(), at: sel.or(was.map(|c| c.at)).unwrap_or(0), ended });
        }
        // keep the selection on screen after keyboard moves
        let page = self.body_rows.get().max(1);
        if let Some(si) = sel
            && (self.reveal || self.follow.is_some())
        {
            if si < self.scroll_top {
                self.scroll_top = si;
            } else if si >= self.scroll_top + page {
                self.scroll_top = si + 1 - page;
            }
            self.reveal = false;
        }
        self.scroll_top = self.scroll_top.min(vis.len().saturating_sub(page.min(vis.len())));

        // live sample, or the one nearest the cursor; series over the window
        let has_bat = snap.as_ref().is_some_and(|s| s.battery.is_some());
        let (mut power_now, mut avg_draw, mut pseries, mut pgap) = (None, None, None, None);
        if has_bat && let Ok(h) = self.hist.read() {
            power_now = if live { snap.as_ref().and_then(|s| s.power.clone()) } else { h.power_at(t).cloned() };
            if power_now.is_none() && !live {
                pgap = power::gap_at(h.power(), t);
            }
            avg_draw = h.avg_draw(power_now.as_ref().filter(|_| live).map_or(t, |p| p.t), 300.0);
            pseries = Some(match &self.power_series {
                Some((w, v, s)) if *w == win && (*v == version || self.paused) => s.clone(),
                _ => {
                    let s = Arc::new(power::series(h.power_for(&win), win.n, win.step, win.end));
                    self.power_series = Some((win, version, s.clone()));
                    s
                }
            });
        }

        let mut m = Moment { now, win, t, idx, live, frame, rows, have_rows, snap, vis, sel, unlisted, ended, series, new_keys, old_keys, power: power_now, avg_draw, pseries, pgap, gone: None };
        m.gone = self.find_gone(&m);
        m
    }

    fn list_opts(&self) -> table::Opts {
        let d = &self.s.display;
        table::Opts {
            tree: d.tree,
            sum: d.sum,
            hide_kernel: d.hide_kernel,
            hide_threads: d.hide_threads,
            user: self.user,
            sort: self.s.sort,
            invert: self.s.invert,
        }
    }

    /// A system battery exists (everything battery-related is hidden otherwise).
    pub fn has_battery(&self) -> bool {
        self.snap.as_ref().is_some_and(|s| s.battery.is_some())
    }

    /// Bucketed series of `keys` over the moment's window (cached per window+version).
    pub fn proc_series(&mut self, win: &TimeWindow, keys: &[Key]) -> Arc<HashMap<Key, ProcSeries>> {
        let version = self.hist.read().map(|h| h.version).unwrap_or(0);
        let mut want: Vec<Key> = keys.iter().copied().filter(|k| *k != 0).collect();
        want.sort_unstable();
        want.dedup();
        if let Some((w, v, k, s)) = &self.pseries
            && w == win
            && (*v == version || self.paused)
        {
            if want.iter().all(|x| k.binary_search(x).is_ok()) {
                return s.clone();
            }
            // several regions ask for different keys in one frame: keep the union
            want.extend(k.iter().copied());
            want.sort_unstable();
            want.dedup();
        }
        let s = Arc::new(self.hist.read().map(|h| h.proc_series(win, &want)).unwrap_or_default());
        self.pseries = Some((*win, version, want, s.clone()));
        s
    }

    // ── keyboard ──────────────────────────────────────────────────────────

    pub fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let press = keymap::from_gpui(&k.key, k.key_char.as_deref(), k.modifiers.shift, k.modifiers.control, k.modifiers.alt);
        if let Some(a) = keymap::action(self.mode(), press) {
            cx.stop_propagation();
            self.apply(a, window, cx);
        }
    }

    pub fn apply(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.moment();
        self.apply_with(a, &m, window, cx);
        cx.notify();
    }

    /// Take `pid` as the chosen process, whoever had the number before.
    fn choose(&mut self, pid: u32) {
        self.sel = Some(pid);
        self.chosen = None;
    }

    /// Why an action has nobody to act on.
    fn nobody(m: &Moment) -> String {
        if m.sel_row().is_some() { "It has already ended" } else { "No process is chosen" }.into()
    }

    fn move_sel(&mut self, m: &Moment, to: isize) {
        if m.vis.is_empty() {
            return;
        }
        let j = to.clamp(0, m.vis.len() as isize - 1) as usize;
        self.choose(m.rows[m.vis[j].ix].pid);
        self.follow = None;
        self.reveal = true;
    }

    /// The tagged pids, or the selected process if it still runs (threads act on their process).
    pub fn targets(&self, m: &Moment) -> Vec<u32> {
        if !self.tags.is_empty() {
            let mut v: Vec<u32> = self.tags.iter().copied().collect();
            v.sort_unstable();
            return v;
        }
        m.alive_row().map(|r| vec![r.owner_pid()]).unwrap_or_default()
    }

    fn set_cursor_idx(&mut self, m: &Moment, idx: isize) {
        if idx >= m.win.n as isize - 1 {
            self.cursor = None;
        } else {
            self.cursor = Some(m.win.t_of(idx.max(0) as usize));
        }
        self.hover = None;
    }

    pub fn go_live(&mut self) {
        self.cursor = None;
        self.hover = None;
        self.paused = false;
        self.frozen = None;
    }

    fn apply_with(&mut self, a: Action, m: &Moment, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_classic() && classic::act(self, &a, cx) {
            return;
        }
        let gone = self.chosen.as_ref().filter(|_| m.ended.is_some()).map(|c| c.at);
        let line = |d: isize| line_from(m.sel, gone, d);
        let cols: Vec<ColId> = self.s.cols().to_vec();
        match a {
            Action::MoveSel(d) => self.move_sel(m, line(d as isize)),
            Action::PageDown => self.move_sel(m, line(self.body_rows.get().max(2) as isize - 1)),
            Action::PageUp => self.move_sel(m, line(1 - self.body_rows.get().max(2) as isize)),
            Action::SelFirst => self.move_sel(m, 0),
            Action::SelLast => self.move_sel(m, m.vis.len() as isize - 1),
            Action::Cursor(d) => self.set_cursor_idx(m, m.idx as isize + d as isize),
            Action::WiderRange => {
                self.set_range(self.s.range.wider(), cx);
            }
            Action::NarrowerRange => {
                self.set_range(self.s.range.narrower(), cx);
            }
            Action::Pause => {
                self.paused = !self.paused;
                self.cursor = None;
                self.hover = None;
                self.frozen = match (&self.snap, self.hist.read()) {
                    (Some(snap), Ok(h)) if self.paused => Some(Frozen::at(snap, &h)),
                    _ => None,
                };
            }
            Action::Help => self.open_modal(Modal::Help),
            Action::Setup => self.open_modal(Modal::Setup),
            Action::SetupColors => {
                self.open_modal(Modal::Setup);
                self.setup_tab = 3;
            }
            Action::Find => {
                self.finding = true;
                self.side_open = false;
            }
            Action::FindPattern => {
                if !self.filter.starts_with('!') {
                    self.filter = "!".into();
                }
                self.finding = true;
                self.side_open = false;
            }
            Action::Next => {
                if self.filter.is_empty() {
                    self.iface = self.iface.wrapping_add(1);
                } else if !m.vis.is_empty() {
                    self.move_sel(m, line(1) % m.vis.len() as isize);
                }
            }
            Action::SortMenu => {
                self.side_open = false;
                self.mi = self.sort_line();
                self.open_modal(Modal::Sort);
            }
            Action::Battery => {
                if self.has_battery() {
                    self.battery_scroll.set_offset(gpui::Point::default());
                    self.open_modal(Modal::Battery);
                }
            }
            Action::UserMenu => {
                self.side_open = false;
                self.mi = self.user_list(m).iter().position(|u| u.0 == self.user).unwrap_or(0);
                self.open_modal(Modal::User);
            }
            Action::LayoutMenu => {
                self.mi = self.s.layout().unwrap_or(NOWHERE);
                self.open_modal(Modal::Layout);
            }
            Action::Layout(i) => self.set_layout(i, cx),
            Action::IfaceMenu => {
                self.mi = self.iface_index();
                self.open_modal(Modal::Iface);
            }
            Action::Kill => {
                self.open_stop(m);
            }
            Action::Quit => cx.quit(),
            // the switch would do nothing in sight
            Action::ToggleTree if self.user.is_some() => self.toast("One user's processes are a list, the tree is back with everyone".into()),
            Action::ToggleTree => self.toggle_display("tree", cx),
            Action::ToggleThreads => {
                self.toggle_display("hide_threads", cx);
                let _ = self.cmd.send(Cmd::Threads(!self.s.display.hide_threads));
            }
            Action::ToggleKernel => self.toggle_display("hide_kernel", cx),
            Action::TogglePath => {
                self.toggle_display("path", cx);
                if !procs::has_room_for_path(self.table_w.get()) {
                    self.toast(format!("Paths {}, they show in a wider list", if self.s.display.path { "on" } else { "off" }));
                }
            }
            Action::SortPrev | Action::SortNext => {
                let i = cols.iter().position(|c| *c == self.s.sort).unwrap_or(0) as isize;
                let j = if a == Action::SortPrev { i - 1 } else { i + 1 };
                self.s.sort = cols[j.clamp(0, cols.len() as isize - 1) as usize];
                self.save_settings(cx);
            }
            Action::SortBy(c) => {
                self.s.sort = c;
                self.s.invert = false;
                self.save_settings(cx);
            }
            Action::Invert => {
                self.s.invert = !self.s.invert;
                self.save_settings(cx);
            }
            Action::Expand => {
                if let Some(r) = m.sel_row() {
                    self.collapsed.remove(&r.pid);
                }
            }
            Action::Collapse => {
                if let Some(r) = m.sel_row() {
                    self.collapsed.insert(r.pid);
                }
            }
            Action::ToggleAllFolds => {
                if self.collapsed.is_empty() {
                    self.collapsed = table::parents(&m.rows);
                } else {
                    self.collapsed.clear();
                }
            }
            // no such part on this machine
            Action::ToggleBox(Box_::Bat) if !self.has_battery() => {}
            Action::ToggleBox(b) => {
                let bx = &mut self.s.boxes;
                match b {
                    Box_::Cpu => bx.cpu = !bx.cpu,
                    Box_::Mem => bx.mem = !bx.mem,
                    Box_::Net => bx.net = !bx.net,
                    Box_::Gpu => bx.gpu = !bx.gpu,
                    Box_::Hist => bx.hist = !bx.hist,
                    Box_::Bat => bx.bat = !bx.bat,
                    Box_::Disk => bx.disk = !bx.disk,
                }
                self.save_settings(cx);
            }
            // history
            Action::EveryCore => {
                self.s.every_core = !self.s.every_core;
                self.save_settings(cx);
            }
            Action::IfaceNext => self.iface = self.iface.wrapping_add(1),
            Action::NextScreen | Action::PrevScreen => {
                let n = self.s.screens.len();
                self.show_table(if a == Action::NextScreen { (self.s.screen + 1) % n } else { (self.s.screen + n - 1) % n }, cx);
            }
            Action::ClearFilter if self.widths.narrow && self.side_open => self.side_open = false,
            Action::ClearFilter => {
                self.clear_search(m);
                self.hover = None;
            }
            Action::Tab(tab) => self.set_tab(tab, m, cx),
            Action::Nice(d) => self.renice(m, d, cx),
            Action::TagMove => {
                if let Some(r) = m.alive_row() {
                    let pid = r.owner_pid();
                    if !self.tags.remove(&pid) {
                        self.tags.insert(pid);
                    }
                    self.move_sel(m, line(1));
                }
            }
            Action::TagChildren => {
                if let Some(r) = m.alive_row() {
                    for p in table::with_descendants(&m.rows, r.owner_pid()) {
                        self.tags.insert(p);
                    }
                }
            }
            Action::UntagAll => self.tags.clear(),
            Action::Follow => {
                self.follow = if self.follow.is_some() { None } else { m.alive_row().map(|r| r.pid) };
            }
            Action::PromptChar(c) => {
                // on to what the search finds
                if m.ended.is_some() {
                    (self.sel, self.chosen) = (None, None);
                }
                self.filter.push(c);
                self.scroll_top = 0;
            }
            Action::PromptBack => {
                self.filter.pop();
            }
            // a "!" alone looks for nothing
            Action::PromptDone if matches!(Filter::parse(&self.filter), Filter::All) => self.clear_search(m),
            Action::PromptDone => self.finding = false,
            Action::PromptCancel => self.clear_search(m),
            // Esc closes the theme menu before the dialog
            Action::Close if self.modal == Some(Modal::Setup) && self.setup_menu => self.setup_menu = false,
            Action::Close => self.modal = None,
            Action::ModalMove(d) => match self.modal {
                // the view scrolls
                Some(Modal::Battery) => {
                    let (at, max) = (self.battery_scroll.offset(), self.battery_scroll.max_offset().height);
                    let y = (at.y - gpui::px(d as f32 * 40.)).clamp(-max, gpui::px(0.));
                    self.battery_scroll.set_offset(gpui::point(at.x, y));
                }
                Some(Modal::Kill) => self.sig = (self.sig + d).clamp(1, 31),
                Some(Modal::User) => self.mi = (self.mi as i32 + d).clamp(0, self.user_list(m).len() as i32 - 1).max(0) as usize,
                Some(Modal::Layout) => self.mi = (self.mi as i32 + d).clamp(0, LAYOUTS.len() as i32 - 1) as usize,
                Some(Modal::Iface) => self.mi = (self.mi as i32 + d).clamp(0, self.iface_count() as i32 - 1).max(0) as usize,
                Some(Modal::Sort) => self.mi = (self.mi as i32 + d).clamp(0, ORDERS.len() as i32) as usize,
                _ => {}
            },
            Action::ModalPick => match self.modal {
                Some(menu) if menu.is_menu() && self.mi == NOWHERE => self.modal = None,
                Some(Modal::Kill) => self.send_signal(cx),
                Some(Modal::User) => {
                    let list = self.user_list(m);
                    self.user = list.get(self.mi).and_then(|u| u.0);
                    self.modal = None;
                    self.show_chosen(m);
                }
                Some(Modal::Layout) => {
                    self.modal = None;
                    self.set_layout(self.mi, cx);
                }
                Some(Modal::Iface) => {
                    self.modal = None;
                    self.iface = self.mi;
                }
                Some(Modal::Sort) => {
                    // under the columns: "Turn it over"
                    match ORDERS.get(self.mi) {
                        Some(o) => (self.s.sort, self.s.invert) = (o.0, false),
                        None => self.s.invert = !self.s.invert,
                    }
                    self.modal = None;
                    self.save_settings(cx);
                }
                _ => {}
            },
            Action::SigDigit(d) => {
                let (b, sig) = keymap::sig_after_digit(&self.sig_buf, d);
                self.sig_buf = b;
                if let Some(s) = sig {
                    self.sig = s;
                }
            }
            Action::SetupTab(d) => self.setup_page(d),
            Action::SigPlain(d) => {
                self.sig_buf.clear();
                self.sig = signal::plain_step(self.sig, d);
            }
            Action::SigDeep => self.stop.deep = self.stop.has_kids() && !self.stop.deep,
            a @ (Action::SetupMove(..) | Action::SetupShift(_) | Action::SetupPress) => self.setup_key(a, window, cx),
        }
    }

    /// The whole list again, with the chosen process in sight.
    fn clear_search(&mut self, m: &Moment) {
        self.finding = false;
        if !self.filter.is_empty() {
            self.filter.clear();
            self.show_chosen(m);
        }
    }

    /// The list changes its shape: unfold the branches the chosen process sits in and scroll
    /// to it.
    fn show_chosen(&mut self, m: &Moment) {
        if let Some(pid) = self.sel {
            for p in table::ancestors(&m.rows, pid) {
                self.collapsed.remove(&p);
            }
        }
        self.reveal = true;
    }

    fn open_modal(&mut self, m: Modal) {
        self.finding = false;
        (self.setup_at, self.setup_menu) = (None, false);
        self.modal = Some(m);
    }

    pub fn toggle_display(&mut self, id: &str, cx: &mut Context<Self>) {
        self.s.display.toggle(id);
        if id == "hide_threads" {
            let _ = self.cmd.send(Cmd::Threads(!self.s.display.hide_threads));
        }
        self.save_settings(cx);
        cx.notify();
    }

    pub fn set_interval(&mut self, dir: i32, cx: &mut Context<Self>) {
        self.s.interval_step(dir);
        let _ = self.cmd.send(Cmd::Interval(Duration::from_millis(self.s.interval_ms)));
        self.save_settings(cx);
        cx.notify();
    }

    pub fn set_range(&mut self, r: RangeKind, cx: &mut Context<Self>) {
        self.s.range = r;
        self.cursor = None;
        self.hover = None;
        self.save_settings(cx);
        cx.notify();
    }

    /// Another table, in the order it is made for: disk traffic, or processor time.
    pub fn show_table(&mut self, i: usize, cx: &mut Context<Self>) {
        if i == self.s.screen {
            return;
        }
        self.s.screen = i;
        (self.s.sort, self.s.invert) = (if procs::is_disk_table(self.s.cols()) { ColId::IoRate } else { ColId::Cpu }, false);
        self.screens_changed(cx);
    }

    /// Show the parts of one of the named layouts.
    pub fn set_layout(&mut self, i: usize, cx: &mut Context<Self>) {
        self.s.boxes = LAYOUTS[i.min(LAYOUTS.len() - 1)].1;
        self.save_settings(cx);
        cx.notify();
    }

    /// how many network interfaces there are, and which of them is on screen.
    pub fn iface_count(&self) -> usize {
        self.snap.as_ref().map_or(0, |s| s.ifaces.len())
    }

    pub fn iface_index(&self) -> usize {
        self.iface % self.iface_count().max(1)
    }

    /// A line of the open dropdown: the pointer moves the same highlight as the arrows, a
    /// click picks it like Enter (`Action::ModalPick` with `mi` on it).
    pub fn menu_item(
        &self,
        id: impl Into<gpui::ElementId>,
        i: usize,
        text: impl Into<gpui::SharedString>,
        note: impl Into<gpui::SharedString>,
        checked: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        kit::menu_item(id, text, note, checked, self.mi == i, cx)
            .on_mouse_move(cx.listener(move |app, _, _, cx| {
                if app.mi != i {
                    app.mi = i;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.mi = i;
                app.apply(Action::ModalPick, window, cx);
            }))
    }

    pub fn screens_changed(&mut self, cx: &mut Context<Self>) {
        self.s.fix();
        self.save_settings(cx);
        cx.notify();
    }

    /// (uid or None for all, label, how many lines the list has then) for the user dropdown.
    pub fn user_list(&self, m: &Moment) -> Vec<(Option<u32>, String, usize)> {
        let (all, mut by) = table::by_user(&m.rows, &self.list_opts(), &Filter::parse(&self.filter));
        if let Some(u) = self.user {
            by.entry(u).or_default();
        }
        let mut v: Vec<_> = by.into_iter().map(|(u, n)| (Some(u), Self::user_name(m, u), n)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(&b.1)));
        v.insert(0, (None, "Everyone".into(), all));
        v
    }

    pub fn user_name(m: &Moment, uid: u32) -> String {
        m.rows.iter().find(|r| r.uid == uid).map(|r| r.user.to_string()).unwrap_or_else(|| uid.to_string())
    }

    // ── acting on processes ───────────────────────────────────────────────

    fn finish(&mut self, what: String, outcome: Outcome, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Done => self.toast(format!("{what}, done")),
            Outcome::Gone => self.toast("It has already ended".into()),
            Outcome::Failed(e) => self.toast(format!("{what}: {e}")),
            Outcome::Denied(cmd) => {
                let shown = format!("pkexec {}", cmd.join(" "));
                self.toast(shown.clone());
                let task = cx.background_spawn(async move { act::pkexec(&cmd) });
                cx.spawn(async move |this, cx| {
                    let r = task.await;
                    this.update(cx, |app, cx| {
                        app.toast(match r {
                            Ok(()) => format!("{shown}, done"),
                            Err(e) => format!("{shown}: {e}"),
                        });
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    pub fn renice(&mut self, m: &Moment, d: i32, cx: &mut Context<Self>) {
        let ts = self.targets(m);
        let Some(first) = ts.first().copied() else {
            self.toast(Self::nobody(m));
            return;
        };
        // from the kernel: the rows are up to an interval old, and two quick presses are two steps
        let cur = act::nice(first).or_else(|| m.rows.iter().find(|r| r.pid == first).map(|r| r.nice)).unwrap_or(0);
        let nice = (cur + d).clamp(-20, 19);
        let mut denied: Vec<u32> = Vec::new();
        let mut last = Outcome::Done;
        for pid in &ts {
            match act::renice(*pid, nice) {
                Outcome::Denied(_) => denied.push(*pid),
                o @ (Outcome::Gone | Outcome::Failed(_)) => last = o,
                Outcome::Done => {}
            }
        }
        let list: Vec<String> = ts.iter().map(|p| p.to_string()).collect();
        let what = format!("renice -n {nice} -p {}", list.join(" "));
        if !denied.is_empty() {
            let mut cmd = vec!["renice".to_string(), "-n".into(), nice.to_string(), "-p".into()];
            cmd.extend(denied.iter().map(|p| p.to_string()));
            self.finish(what, Outcome::Denied(cmd), cx);
        } else {
            self.finish(what, last, cx);
        }
    }

    pub fn set_tab(&mut self, tab: DetailTab, m: &Moment, cx: &mut Context<Self>) {
        self.dtab = tab;
        self.side_open = true;
        if let Some(r) = m.alive_row() {
            let pid = r.owner_pid();
            if tab != DetailTab::Info {
                self.load_inspect(pid, cx);
            }
        }
    }

    pub fn load_inspect(&mut self, pid: u32, cx: &mut Context<Self>) {
        let nice = self.snap.as_ref().and_then(|s| s.procs.iter().find(|r| r.pid == pid).map(|r| r.nice)).unwrap_or(0);
        self.inspect_at = Some((pid, Instant::now()));
        let task = cx.background_spawn(async move { inspect::inspect(pid, nice) });
        self.inspect_task = Some(cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                if app.inspect_at.is_some_and(|(p, _)| p == r.pid) {
                    app.inspect = Some(r);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    pub fn attach_strace(&mut self, pid: u32, privileged: bool) {
        self.detach_strace();
        match Strace::attach(pid, privileged, self.strace_tx.clone()) {
            Ok(s) => {
                self.strace = Some(s);
                self.strace_err = None;
            }
            Err(e) => self.strace_err = Some(e),
        }
    }

    pub fn detach_strace(&mut self) {
        if let Some(mut s) = self.strace.take() {
            s.detach();
        }
    }

    pub fn select_pid(&mut self, pid: u32, cx: &mut Context<Self>) {
        self.choose(pid);
        self.side_open = true;
        self.follow = None;
        if self.dtab != DetailTab::Info && self.inspect.as_ref().is_none_or(|i| i.pid != pid) {
            self.load_inspect(pid, cx);
        }
        cx.notify();
    }
}

impl Render for AmApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx).clone();
        self.win_w = f32::from(window.viewport_size().width);
        // the classic design is drawn one way at every width
        self.widths = kit::Widths::of(if self.is_classic() { classic::WIDTH } else { self.win_w });
        // only a narrow window shows the panel instead of the list
        self.side_open &= self.widths.narrow;
        let m = self.moment();
        // detail data follows the selection
        if let Some(r) = m.alive_row() {
            let pid = r.owner_pid();
            if self.dtab != DetailTab::Info && self.inspect_at.is_none_or(|(p, _)| p != pid) {
                self.load_inspect(pid, cx);
            }
        }
        kit::cover(self.modal.is_some(), cx);
        // its own reads, and no trace goes on behind another process
        detail::sync(self, &m, cx);
        let boxes = self.s.boxes;
        let only_side = self.widths.narrow && self.side_open;
        let root = div()
            .id("ashd-am")
            .key_context("AshdAm")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, _| this.focus.focus(window)))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.fg)
            .font_family(t.font_sans.clone())
            .overflow_hidden();
        if self.is_classic() {
            return classic::render(self, root, m, window, cx);
        }
        // its view takes the whole window
        if self.modal == Some(Modal::Battery) {
            if self.has_battery() {
                return root.child(battery::view(self, &m, cx));
            }
            self.modal = None;
        }
        root.child(top::render(self, &m, cx))
            .when(boxes.cpu || boxes.mem || boxes.net || boxes.gpu || boxes.disk || (boxes.bat && m.pseries.is_some()), |d| d.child(meters::render(self, &m, cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .when(!only_side, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .when(boxes.hist, |d| d.child(charts::render(self, &m, window, cx)))
                                .child(procs::render(self, &m, window, cx)),
                        )
                    })
                    .when(!self.widths.narrow || only_side, |d| d.child(detail::render(self, &m, cx))),
            )
            .child(overlays::bottom_bar(self, &m, window, cx))
            .when(self.modal.is_some_and(Modal::is_menu), |d| d.child(overlays::click_away(cx)))
            .children(overlays::modal(self, &m, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::Opts;

    fn row(key: Key, pid: u32, name: &str) -> ProcRow {
        ProcRow { key, pid, ppid: 1, kind: Kind::Proc, name: name.into(), state: 'S', ..Default::default() }
    }

    fn list(rows: &[ProcRow], filter: &str) -> Vec<VisRow> {
        table::build(rows, &Opts { tree: false, ..Default::default() }, &Filter::parse(filter), &HashSet::new())
    }

    #[test]
    fn a_process_that_ended_stays_chosen() {
        let (init, sleep) = (row(1, 1, "init"), row(2, 26, "sleep"));
        let both = [init.clone(), sleep.clone()];
        let left = [init.clone()];
        let find = |rows: &[ProcRow], filter: &str, live| find_chosen(rows, &list(rows, filter), live, Some(26), Some(&sleep));
        assert_eq!(find(&both, "", true), Found::Line(1));
        assert_eq!(find(&left, "", true), Found::Ended, "not the first line");
        assert_eq!(find(&left, "sleep", true), Found::Ended, "with a search that finds nobody too");
        assert_eq!(find(&left, "", false), Found::Away, "in the past it is only not there");
        assert_eq!(find(&[init.clone(), row(3, 26, "other")], "", true), Found::Ended, "its number in other hands");
        // it runs, a search hides it
        assert_eq!(find(&both, "init", true), Found::First);
        assert_eq!(find(&both, "nobody", true), Found::Unlisted(1));
        assert_eq!(find_chosen(&both, &list(&both, ""), true, None, None), Found::First);
        // threads that are no longer listed
        let thread = ProcRow { key: 0, pid: 27, ppid: 26, kind: Kind::Thread, ..sleep.clone() };
        assert_eq!(find_chosen(&both, &list(&both, ""), true, Some(27), Some(&thread)), Found::Process(26));
        assert_eq!(find_chosen(&left, &list(&left, ""), true, Some(27), Some(&thread)), Found::Ended);
    }

    #[test]
    fn a_paused_view_learns_nothing_new() {
        let w = TimeWindow { n: 10, step: 10.0, end: 100.0 };
        let job = |t, text: &str| Event { t, kind: crate::model::EventKind::Run, text: text.into(), end: Some(95.0) };
        let mut h = History::new();
        h.put_event(job(20.0, "cargo build"));
        let snap = Arc::new(Snapshot { procs: Arc::new(vec![row(2, 26, "sleep")]), ..Default::default() });
        let f = Frozen::at(&snap, &h);
        // found after the pause, though it began before
        h.put_event(job(60.0, "nix copy"));
        assert_eq!(crate::history::within(&f.events, &w).len(), 1);
        assert_eq!(h.events_in(&w).len(), 2);
        assert!(f.runs(2) && !f.runs(3));
    }

    #[test]
    fn steps_from_where_it_was() {
        assert_eq!((line_from(Some(4), None, 1), line_from(Some(4), None, -1)), (5, 3));
        // the fifth line has ended, the sixth is the fifth now
        assert_eq!((line_from(None, Some(4), 1), line_from(None, Some(4), -1)), (4, 3));
        assert_eq!(line_from(None, None, 1), 0);
    }
}
