//! The panel of the chosen process: who it is, seven tabs (Info with its loads over the range,
//! open files, environment, system calls, file locks, cores, disk class) and what can be done
//! to it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Div, FontWeight, ScrollStrategy, SharedString, Stateful, Task, UniformListScrollHandle, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative, uniform_list,
};

use super::kit::{self, Tips, mono, sans};
use super::paint::{self, Plot};
use super::{AmApp, Moment};
use crate::format;
use crate::keymap::{Action, DetailTab, Modal};
use crate::model::{IoPrio, Kind, ProcRow};
use crate::strict;
use crate::sys::act;
use crate::sys::inspect::{self, Facts};
use crate::table;
use crate::theme::{Theme, alpha, theme};

/// Every line of facts and lists.
const LINE: f32 = 22.;
/// Children listed under "Started by it".
const KIDS: usize = 5;

/// What the panel keeps between frames.
#[derive(Default)]
pub struct Panel {
    pub(super) facts: Option<Facts>,
    facts_at: Option<(u32, Instant)>,
    facts_task: Option<Task<()>>,
    /// The list of calls; it stays at its end unless someone scrolled up.
    calls: UniformListScrollHandle,
    /// The room for it, measured while painting.
    calls_h: Rc<Cell<f32>>,
}

/// The process whose trace is in sight: nothing stays traced behind another tab or process.
fn trace_in_sight(tab: DetailTab, panel: bool, chosen: Option<u32>) -> Option<u32> {
    chosen.filter(|_| panel && tab == DetailTab::Trace)
}

/// Before every frame: the reads of the Info tab follow the chosen process, and a trace ends
/// as soon as it is out of sight.
pub fn sync(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) {
    let chosen = m.sel_row().map(ProcRow::owner_pid);
    // a narrow window shows the panel or the list, the battery view covers both
    let panel = (!app.widths.narrow || app.side_open) && app.modal != Some(Modal::Battery);
    if app.strace.as_ref().is_some_and(|s| trace_in_sight(app.dtab, panel, chosen) != Some(s.pid)) {
        app.detach_strace();
    }
    let Some(pid) = m.alive_row().map(ProcRow::owner_pid) else { return };
    // the kernel moves a new process into its unit a moment after the start: look again
    if app.panel.facts_at.is_some_and(|(p, at)| p == pid && (app.paused || at.elapsed() < Duration::from_secs(5))) {
        return;
    }
    app.panel.facts_at = Some((pid, Instant::now()));
    let task = cx.background_spawn(async move { inspect::facts(pid) });
    app.panel.facts_task = Some(cx.spawn(async move |this, cx| {
        let f = task.await;
        this.update(cx, |app, cx| {
            app.panel.facts = Some(f);
            cx.notify();
        })
        .ok();
    }));
}

/// Choose a process from the panel: open the branches it sits in, and drop a search or a user
/// filter that hides it.
pub(super) fn go_to(app: &mut AmApp, pid: u32, cx: &mut Context<AmApp>) {
    let before = (app.sel, app.chosen.take());
    let m = app.moment();
    for p in table::ancestors(&m.rows, pid) {
        app.collapsed.remove(&p);
    }
    let shows = |app: &mut AmApp| {
        app.choose(pid);
        app.moment().sel_row().is_some_and(|r| r.pid == pid)
    };
    app.follow = None;
    if !shows(app) {
        app.filter.clear();
        app.user = None;
        if !shows(app) {
            (app.sel, app.chosen) = before;
            app.toast("The list does not show it now".into());
            cx.notify();
            return;
        }
    }
    app.reveal = true;
    app.select_pid(pid, cx);
}

// ── small pieces ──────────────────────────────────────────────────────────

/// As many whole lines as `h` px hold: a list at its end cuts no line at its top.
fn whole_lines(h: f32) -> f32 {
    ((h + 0.5) / LINE).floor() * LINE
}

/// Side padding of the panel.
fn pad(app: &AmApp) -> f32 {
    if app.widths.mid { 16. } else { 20. }
}

/// The air between the two columns of charts and facts.
fn gutter(app: &AmApp) -> f32 {
    if app.widths.mid { 14. } else { 20. }
}

fn small(text: impl Into<SharedString>, color: gpui::Hsla, cx: &Context<AmApp>) -> Div {
    sans(text, 13., cx).line_height(px(19.)).text_color(color)
}

fn num(text: impl Into<SharedString>, color: gpui::Hsla, cx: &Context<AmApp>) -> Div {
    mono(text, 12., cx).line_height(px(16.)).text_color(color)
}

/// A mono line that ends in "…" when it is too long.
fn num_cut(text: impl Into<SharedString>, color: gpui::Hsla, cx: &Context<AmApp>) -> Div {
    kit::clipped(text, color).font_family(theme(cx).font_mono.clone()).text_size(px(12.)).line_height(px(16.))
}

fn heading(text: impl Into<SharedString>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(text.into())
}

/// A sentence that may take two lines.
fn sentence(text: impl Into<SharedString>, color: gpui::Hsla) -> Div {
    div().text_size(px(13.)).line_height(px(18.85)).text_color(color).child(text.into())
}

/// A button inside a tab: a little taller than the footer's.
fn tab_button(id: impl Into<gpui::ElementId>, text: impl Into<SharedString>, primary: bool, cx: &Context<AmApp>) -> Stateful<Div> {
    let ink = theme(cx).fg;
    kit::button(id, text, primary, cx).h(px(32.)).px(px(12.)).when(primary, |d| d.hover(move |s| s.bg(ink).border_color(ink)))
}

/// `~` for the home directory, and store paths without the 32 letters nobody reads.
fn short(text: &str) -> String {
    const STORE: &str = "/nix/store/";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(STORE) {
        let (head, tail) = rest.split_at(i + STORE.len());
        out.push_str(head);
        let hash = tail.as_bytes();
        if hash.len() > 33 && hash[32] == b'-' && hash[..32].iter().all(u8::is_ascii_alphanumeric) {
            out.push_str(&tail[..2]);
            out.push('…');
            rest = &tail[32..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    let home = crate::store::home();
    match home.to_str().filter(|h| h.len() > 1).and_then(|h| out.strip_prefix(h)) {
        Some(tail) if tail.starts_with('/') => format!("~{tail}"),
        _ => out,
    }
}

/// `09:12`, or `5 Nov 09:12` on another day.
fn when(t: f64, now: f64) -> String {
    let clock = format::clock(t, format::ClockFmt::Hm);
    let day = format::start(t, now);
    if day.contains(':') { clock } else { format!("{day} {clock}") }
}

fn state_word(state: char) -> &'static str {
    match state {
        'R' => "runs",
        'S' => "sleeps",
        'D' => "waits for the disk",
        'T' => "is paused",
        't' => "is held by a tracer",
        'I' => "idles",
        'Z' => "has ended, its parent has not noticed",
        'X' => "has ended",
        _ => "state unknown",
    }
}

fn argument_text(r: &ProcRow) -> String {
    if r.kind != Kind::Proc {
        return String::new();
    }
    short(r.cmd.split_once(' ').map(|x| x.1.trim()).unwrap_or(""))
}

/// The name of a process that is not among the rows of the moment.
pub(super) fn name_of(app: &AmApp, m: &Moment, pid: u32) -> String {
    let live = m.snap.as_ref().and_then(|s| s.procs.iter().find(|r| r.pid == pid)).map(|r| r.name.to_string());
    let chosen = app.chosen.as_ref().filter(|c| c.row.pid == pid).map(|c| c.row.name.to_string());
    let past = || {
        let h = app.hist.read().ok()?;
        h.metas.values().filter(|x| x.pid == pid).max_by(|a, b| a.last_t.total_cmp(&b.last_t)).map(|x| x.name.to_string())
    };
    chosen.or(live).or_else(past).unwrap_or_else(|| format!("Process {pid}"))
}

/// When the process (of this row) ended, if it did.
fn ended(app: &AmApp, m: &Moment, r: &ProcRow) -> Option<f64> {
    let key = if r.kind == Kind::Thread { m.rows.iter().find(|x| x.pid == r.ppid)?.key } else { r.key };
    let h = app.hist.read().ok()?;
    match app.ended_at(&h, key) {
        Some(t) => Some(t),
        // too short for the history, or it does not know yet
        None => (r.state == 'X').then(|| app.chosen.as_ref().and_then(|c| c.ended).unwrap_or(m.now)),
    }
}

/// What the kernel tells only about one's own processes (disk traffic, graphics).
pub(super) fn can_know(m: &Moment, r: &ProcRow) -> bool {
    m.snap.as_ref().is_none_or(|s| s.machine.me_uid == 0 || s.machine.me_uid == r.uid)
}

// ── the panel ─────────────────────────────────────────────────────────────

pub fn render(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let p = pad(app);
    // in a narrow window the panel takes the list's place and has a way back to it
    let narrow = app.widths.narrow;
    let frame = if narrow {
        div().flex_1().min_w_0()
    } else {
        div().w(px(app.widths.side())).flex_none().border_l_1().border_color(t.line)
    };
    let back = narrow.then(|| {
        kit::icon_button("side-back", "icons/chevron_left.svg", 18., false, cx).ml(px(-10.)).my(px(-5.)).on_click(cx.listener(|app, _, _, cx| {
            app.side_open = false;
            cx.notify();
        }))
    });
    let Some(r) = m.sel_row().cloned() else {
        // the chosen one may have run at another moment
        let text = match app.sel.filter(|_| !m.live && !m.rows.is_empty()) {
            Some(pid) => format!("{} did not run at this moment.", name_of(app, m, pid)),
            None if m.gone.is_none() && !m.have_rows => "What ran at this moment was not recorded.".into(),
            None => "Nothing ran at this moment.".into(),
        };
        return frame.px(px(20.)).py(px(18.)).children(back).child(sentence(text, t.subtle)).into_any_element();
    };
    let owner = r.owner_pid();
    let end = ended(app, m, &r);
    let over = end.map(|at| format!("It ended at {}", when(at, m.now)));

    let mid = app.widths.mid;
    // the rule is a child: GPUI paints an element's own border over its children
    let rule = div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(t.line);
    let tabs = div().relative().px(px(p)).flex().flex_none().justify_between().child(rule).children(DetailTab::ALL.iter().map(|tab| {
        let (tab, on, ink) = (*tab, app.dtab == *tab, t.fg);
        div()
            .id(("dtab", tab as usize))
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .border_b_1()
            .border_color(if on { t.strong } else { gpui::transparent_black() })
            .text_color(if on { t.strong } else { t.subtle })
            .text_size(px(if mid { 12. } else { 13. }))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(!on, |d| d.hover(move |s| s.text_color(ink)))
            .child(tab.label())
            .on_click(cx.listener(move |app, _, window, cx| app.apply(Action::Tab(tab), window, cx)))
    }));

    // the lists scroll by themselves under their first line, the rest scrolls as a whole
    let body: AnyElement = match (app.dtab, &over) {
        (DetailTab::Info, _) => {
            let i = info(app, m, &r, end, cx);
            scroll(app, i)
        }
        (_, Some(o)) => fixed(app, note(format!("Known only while a process runs. {o}."), cx)),
        (DetailTab::Files, _) => files(app, m, owner, cx),
        (DetailTab::Env, _) => env(app, owner, r.kind == Kind::Kernel, cx),
        (DetailTab::Trace, _) => trace(app, m, &r, cx),
        (DetailTab::Locks, _) => locks(app, m, owner, cx),
        (DetailTab::Affinity, _) => scroll(app, cores(app, m, owner, cx)),
        (DetailTab::Io, _) => scroll(app, disk(app, m, &r, cx)),
    };

    frame
        .flex()
        .flex_col()
        .min_h_0()
        .child(header(m, &r, back, p, cx))
        .child(tabs)
        .child(body)
        .child(footer(app, &r, over, cx))
        .into_any_element()
}

fn header(m: &Moment, r: &ProcRow, back: Option<Stateful<Div>>, p: f32, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    let by = match m.rows.iter().find(|x| x.pid == r.ppid) {
        Some(x) if r.kind == Kind::Thread => format!("a thread of {} {}", x.name, x.pid),
        Some(x) => format!("by {} {}", x.name, x.pid),
        None if r.ppid == 0 => "by the kernel".into(),
        None => format!("by {}", r.ppid),
    };
    let args = argument_text(r);
    let by = format!("{by}, {}", state_word(r.state));
    div()
        .flex_none()
        .pt(px(12.))
        .px(px(p))
        .pb(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .children(back)
                .child(kit::clipped(r.name.to_string(), t.strong).flex_1().text_size(px(18.)).line_height(px(23.4)).font_weight(FontWeight::MEDIUM))
                .child(num(r.pid.to_string(), t.subtle, cx).flex_none()),
        )
        .child(
            // long arguments give way, who started it and what it does stay
            div()
                .flex()
                .text_size(px(13.))
                .line_height(px(18.85))
                .overflow_hidden()
                .when(!args.is_empty(), |d| d.child(kit::clipped(format!("{args},"), t.subtle).mr(px(4.))))
                .child(div().flex_none().whitespace_nowrap().text_color(t.subtle).child(by)),
        )
}

fn footer(app: &AmApp, r: &ProcRow, over: Option<String>, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let mid = app.widths.mid;
    let bar = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_h(px(52.))
        .pl(px(pad(app)))
        .pr(px(if mid { 16. } else { 14. }))
        .border_t_1()
        .border_color(t.line);
    if let Some(o) = over {
        return bar.child(small(o, t.subtle, cx));
    }
    let owner = r.owner_pid();
    let tagged = app.tags.contains(&owner);
    let following = app.follow == Some(r.pid);
    let stop = if app.tags.len() > 1 { format!("Stop {}…", app.tags.len()) } else { "Stop…".into() };
    // "Stop 3…" and "Untag" leave no room for the word in 304 px
    let nice = if mid && app.tags.len() > 1 { r.nice.to_string() } else { format!("nice {}", r.nice) };
    let btn = |id: &'static str, text: String| kit::button(id, text, false, cx).when(mid, |d| d.px(px(8.)));
    let step = |id: &'static str, icon, d: i32, what: &'static str| {
        kit::icon_button(id, icon, 16., false, cx)
            .w(px(if mid { 24. } else { 28. }))
            .tip(cx, move |_, cx| kit::tooltip(what, cx))
            .on_click(cx.listener(move |app, _, w, cx| app.apply(Action::Nice(d), w, cx)))
    };
    bar.child(btn("kill", stop).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Kill, w, cx))))
        .child(btn("tag", if tagged { "Untag" } else { "Tag" }.into()).on_click(cx.listener(move |app, _, _, cx| {
            if !app.tags.remove(&owner) {
                app.tags.insert(owner);
            }
            cx.notify();
        })))
        .child(btn("follow", if following { "Let go" } else { "Follow" }.into()).on_click(cx.listener(|app, _, w, cx| {
            app.apply(Action::Follow, w, cx);
        })))
        // not an auto margin: with one GPUI forgets the gaps
        .child(kit::spacer())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(step("nice-", "icons/minus.svg", -1, "Nicer to it, minus one"))
                .child(num(nice.clone(), t.fg, cx).min_w(px(if nice.len() < 4 { 24. } else { 48. })).flex().justify_center())
                .child(step("nice+", "icons/plus.svg", 1, "Nicer to others, plus one")),
        )
}

/// A tab that scrolls as a whole.
fn scroll(app: &AmApp, child: impl IntoElement) -> AnyElement {
    div()
        .id(("detail-body", app.dtab as usize))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(div().px(px(pad(app))).py(px(14.)).child(child))
        .into_any_element()
}

/// A tab whose list scrolls inside.
fn fixed(app: &AmApp, child: impl IntoElement) -> AnyElement {
    div().flex_1().min_h_0().flex().flex_col().px(px(pad(app))).pt(px(14.)).child(child).into_any_element()
}

/// The first line of a tab with a list.
fn note(text: impl Into<SharedString>, cx: &Context<AmApp>) -> Div {
    sentence(text, theme(cx).subtle).mb(px(10.)).flex_none()
}

/// A line of a list: quiet cells of a fixed width, then the text; hovering shows it whole.
fn open_line(ix: usize, cells: Vec<(f32, String)>, text: Div, whole: String, cx: &Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx);
    div()
        .id(ix)
        .h(px(LINE))
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .children(cells.into_iter().map(|(w, s)| num(s, t.subtle, cx).w(px(w)).flex_none()))
        .child(text)
        .tip(cx, move |_, cx| kit::long_tooltip(whole.clone(), cx))
}

fn loading(app: &AmApp, pid: u32, cx: &Context<AmApp>) -> Option<AnyElement> {
    match &app.inspect {
        Some(i) if i.pid == pid => None,
        _ => Some(fixed(app, note("Reading…", cx))),
    }
}

// ── Info ──────────────────────────────────────────────────────────────────

/// At most ~75 points: neighbours averaged, holes kept.
fn thin(v: &[f32]) -> Vec<f32> {
    let k = v.len().div_ceil(75).max(1);
    v.chunks(k)
        .map(|c| {
            let seen: Vec<f32> = c.iter().copied().filter(|x| x.is_finite()).collect();
            if seen.is_empty() { f32::NAN } else { seen.iter().sum::<f32>() / seen.len() as f32 }
        })
        .collect()
}

struct Chart {
    name: &'static str,
    /// `None`: the kernel does not tell.
    value: Option<String>,
    vals: Vec<f32>,
    max: String,
}

fn chart(c: Chart, cursor: Option<f32>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let known = c.value.is_some();
    let vals = if known { thin(&c.vals) } else { Vec::new() };
    let any = vals.iter().any(|v| v.is_finite());
    let top = paint::max_of(&vals, 0.0).max(0.001) * 1.12;
    let (base, white, mark) = (t.line_2, t.strong, alpha(t.strong, 0.5));
    div()
        .flex_1()
        .min_w_0()
        .child(
            div().flex().items_center().justify_between().child(small(c.name, t.fg_muted, cx)).child(num(c.value.unwrap_or_else(|| "—".into()), t.strong, cx)),
        )
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    paint::hline(window, &b, 41.5, base, false);
                    if any {
                        paint::line(window, &b, &vals, top, Plot { top: 5., height: 35.8 }, white, 1.25);
                    }
                    if let Some(f) = cursor {
                        paint::vline(window, &b, f, mark);
                    }
                },
            )
            .w_full()
            .h(px(42.))
            .mt(px(2.)),
        )
        .child(mono(if any { format!("max {}", c.max) } else { String::new() }, 11., cx).h(px(18.)).mt(px(3.)).line_height(px(16.)).text_color(t.subtle))
}

/// One fact: its name, and the value at the right.
fn fact(name: &'static str, value: impl IntoElement, t: &Theme) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .h(px(LINE))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .text_size(px(13.))
        .child(div().flex_none().whitespace_nowrap().text_color(t.subtle).child(name))
        .child(value)
}

/// Facts two in a row.
fn facts_grid(app: &AmApp, facts: Vec<Div>) -> Div {
    let mut grid = div().flex().flex_col();
    let mut it = facts.into_iter();
    while let Some(a) = it.next() {
        grid = grid.child(div().flex().gap(px(gutter(app))).child(a).children(it.next()));
    }
    grid
}

fn info(app: &mut AmApp, m: &Moment, r: &ProcRow, end: Option<f64>, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let key = if r.kind == Kind::Thread { m.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.key).unwrap_or(0) } else { r.key };
    let ps = app.proc_series(&m.win, &[key]).get(&key).cloned().unwrap_or_default();
    // % of one core, or of the whole machine: as the list counts
    let ncpu = m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32;
    let share = if app.s.display.irix { 1.0 } else { 1.0 / ncpu };
    let (kernel, own) = (r.kind == Kind::Kernel, can_know(m, r));
    let size = |kb: u64| if kb == 0 { "—".to_string() } else { format::kib(kb as f64) };
    let top = |v: &[f32]| paint::max_of(v, 0.0);
    let mbs = |x: f32| format!("{} MB/s", format::percent(x));
    let has_gpu = r.gpu >= 0.05 || (own && m.snap.as_ref().is_some_and(|s| s.machine.gpu.is_some()));
    let knows_io = !kernel && (own || r.rd_bytes + r.wr_bytes > 0);
    let charts = [
        Chart {
            name: "Processor",
            value: Some(format!("{}%", format::percent(r.cpu * share))),
            max: format!("{}%", format::percent(top(&ps.cpu) * share)),
            vals: ps.cpu,
        },
        Chart { name: "Memory", value: (r.rss_kb > 0).then(|| format::kib(r.rss_kb as f64)), max: format::gib(top(&ps.mem) as f64), vals: ps.mem },
        Chart { name: "Graphics", value: has_gpu.then(|| format!("{}%", format::percent(r.gpu))), max: format!("{}%", format::percent(top(&ps.gpu))), vals: ps.gpu },
        Chart { name: "Disk", value: knows_io.then(|| mbs(r.io_rate)), max: mbs(top(&ps.disk)), vals: ps.disk },
    ];
    let cursor = (!m.live).then(|| m.frac());
    let gap = px(gutter(app));
    let [a, b, c, d] = charts.map(|c| chart(c, cursor, cx));
    let four = div().flex().flex_col().gap(px(12.)).child(div().flex().gap(gap).child(a).child(b)).child(div().flex().gap(gap).child(c).child(d));

    let mem_total_kb = (m.frame.mtot as f64 * 1_048_576.0).max(1.0);
    let known = app.panel.facts.as_ref().filter(|f| f.pid == r.owner_pid() && end.is_none());
    let plain = |name, v: String| fact(name, num_cut(v, t.fg, cx), &t);
    let all = |b: u64| if knows_io { format::bytes(b as f64) } else { "—".into() };
    let parent = match m.rows.iter().find(|x| x.pid == r.ppid) {
        Some(x) => {
            let (ppid, strong) = (x.pid, t.strong);
            fact(
                "Parent",
                num_cut(format!("{} {}", x.name, x.pid), t.fg, cx)
                    .id("goparent")
                    .border_b_1()
                    .border_color(t.line_3)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(strong))
                    .on_click(cx.listener(move |app, _, _, cx| go_to(app, ppid, cx))),
                &t,
            )
        }
        None => plain("Parent", if r.ppid == 0 { "the kernel".into() } else { r.ppid.to_string() }),
    };
    let grid = facts_grid(
        app,
        vec![
            plain("User", r.user.to_string()),
            plain("Memory", if r.rss_kb == 0 { "—".into() } else { format!("{:.1}%", r.rss_kb as f64 / mem_total_kb * 100.0) }),
            parent,
            plain("Virtual", size(r.virt_kb)),
            plain("Threads", r.threads.to_string()),
            plain("Shared", size(r.shr_kb)),
            plain("Nice", r.nice.to_string()),
            plain("Read", all(r.rd_bytes)),
            plain("Priority", if r.prio < 0 { "real time".into() } else { r.prio.to_string() }),
            plain("Written", all(r.wr_bytes)),
            plain("Started", when(r.start_t, m.t)),
            plain("Waits", waits(r, app.panel.facts.as_ref().is_some_and(|f| f.counts_waits))),
            plain("Age", format::span((end.map_or(m.t, |e| e.min(m.t)) - r.start_t).max(0.0))),
            plain("Disk class", r.ioprio.map(|p| p.words()).unwrap_or_else(|| "—".into())),
            plain("Time", format::cputime(r.time_s)),
            plain("Network", "no data".into()),
        ],
    )
    .mt(px(14.));

    let label = |s: &'static str| small(s, t.subtle, cx).w(px(66.)).flex_none();
    let unit = known.and_then(|f| f.unit.clone());
    let command = if kernel || r.cmd.is_empty() { None } else { Some(short(&r.cmd)) };
    let cmd = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .mt(px(10.))
        .pt(px(10.))
        .border_t_1()
        .border_color(t.line)
        .children(unit.map(|u| {
            let whole = u.clone();
            div().flex().gap(px(8.)).child(label("Unit")).child(
                num_cut(u, t.fg, cx).line_height(px(19.)).id("unit").tip(cx, move |_, cx| kit::long_tooltip(whole.clone(), cx)),
            )
        }))
        .children(command.as_ref().map(|c| {
            div().flex().gap(px(8.)).child(label("Command")).child(
                div().flex_1().min_w_0().font_family(t.font_mono.clone()).text_size(px(12.)).line_height(px(19.)).text_color(t.fg).child(c.clone()),
            )
        }));
    let has_cmd = known.is_some_and(|f| f.unit.is_some()) || command.is_some();

    div().child(four).child(grid).when(has_cmd, |d| d.child(cmd)).children(kids(m, r, share, cx)).into_any_element()
}

/// The share of time it waited for the disk, if the kernel counts it.
pub(super) fn waits(r: &ProcRow, counted: bool) -> String {
    if counted || r.iowait > 0.0 { format!("{:.1}%", r.iowait) } else { "—".into() }
}

/// "Started by it": the busiest children, and what the whole branch takes.
fn kids(m: &Moment, r: &ProcRow, share: f32, cx: &mut Context<AmApp>) -> Option<Div> {
    if r.kind == Kind::Thread {
        return None;
    }
    let t = theme(cx).clone();
    let mut own: Vec<&ProcRow> = m.rows.iter().filter(|x| x.ppid == r.pid && x.pid != r.pid && x.kind != Kind::Thread && x.state != 'X').collect();
    if own.is_empty() {
        return None;
    }
    own.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.rss_kb.cmp(&a.rss_kb)).then(a.pid.cmp(&b.pid)));
    let branch: std::collections::HashSet<u32> = table::with_descendants(&m.rows, r.pid).into_iter().collect();
    let (cpu, rss) =
        m.rows.iter().filter(|x| x.kind != Kind::Thread && branch.contains(&x.pid)).fold((0.0, 0), |(c, k), x| (c + x.cpu, k + x.rss_kb));
    let size = |kb: u64| if kb == 0 { "—".to_string() } else { format::kib(kb as f64) };
    let sum = if rss == 0 {
        format!("all together {}%", format::percent(cpu * share))
    } else {
        format!("all together {}%, {}", format::percent(cpu * share), format::kib(rss as f64))
    };
    let more = own.len().saturating_sub(KIDS);
    let rows: Vec<Stateful<Div>> = own
        .iter()
        .take(KIDS)
        .map(|k| {
            let (pid, s1) = (k.pid, t.surface);
            let args = argument_text(k);
            let cell = |s: String| num(s, t.fg, cx).w(px(44.)).flex_none().flex().justify_end();
            div()
                .id(("kid", pid as usize))
                .h(px(LINE))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .hover(move |s| s.bg(s1))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .text_size(px(13.))
                        .line_height(px(LINE))
                        .child(div().flex_none().whitespace_nowrap().child(k.name.to_string()))
                        .when(!args.is_empty(), |d| d.child(kit::clipped(args, t.subtle).ml(px(4.)))),
                )
                .child(cell(format::percent(k.cpu * share)))
                .child(cell(size(k.rss_kb)))
                .on_click(cx.listener(move |app, _, _, cx| go_to(app, pid, cx)))
        })
        .collect();
    Some(
        div()
            .mt(px(12.))
            .pt(px(10.))
            .border_t_1()
            .border_color(t.line)
            .child(div().flex().items_center().justify_between().child(small("Started by it", t.fg_muted, cx)).child(num(sum, t.subtle, cx)))
            .children(rows)
            .when(more > 0, |d| d.child(small(format!("and {more} more"), t.subtle, cx).line_height(px(LINE)))),
    )
}

// ── Files, Env, Locks ─────────────────────────────────────────────────────

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", format::group(n as u64), if n == 1 { one } else { many })
}

/// For what is read now while the cursor is in the past.
fn as_of_now(m: &Moment) -> String {
    if m.live { String::new() } else { format!(" As they are now, not at {}.", format::clock(m.t, format::ClockFmt::Hm)) }
}

fn files(app: &AmApp, m: &Moment, pid: u32, cx: &mut Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let fs = match app.inspect.as_ref().map(|i| &i.files) {
        Some(Ok(fs)) => fs,
        Some(Err(e)) => return fixed(app, note(e.clone(), cx)),
        None => return fixed(app, div()),
    };
    // cwd and txt are not descriptors
    let open = fs.iter().filter(|f| f.fd.starts_with(|c: char| c.is_ascii_digit())).count();
    let socks = fs.iter().filter(|f| f.socket).count();
    let mut text = count(open, "open file", "open files");
    if socks > 0 {
        text += &if socks == open { ", all sockets".to_string() } else { format!(", {} of them {}", format::group(socks as u64), if socks == 1 { "a socket" } else { "sockets" }) };
    }
    text.push('.');
    text += &as_of_now(m);
    let list = uniform_list(
        ("files", pid as usize),
        fs.len(),
        cx.processor(|app: &mut AmApp, range: std::ops::Range<usize>, _, cx| {
            let ink = theme(cx).fg;
            let Some(Ok(fs)) = app.inspect.as_ref().map(|i| &i.files) else { return Vec::new() };
            range
                .filter_map(|i| fs.get(i).map(|f| (i, f)))
                .map(|(i, f)| {
                    let whole = f.more.clone().unwrap_or_else(|| f.name.clone());
                    open_line(i, vec![(34., f.fd.clone()), (34., f.kind.clone())], num_cut(short(&f.name), ink, cx), whole, cx)
                })
                .collect()
        }),
    )
    .flex_1();
    fixed(app, div().flex_1().min_h_0().flex().flex_col().child(note(text, cx)).child(list))
}

fn env(app: &AmApp, pid: u32, kernel: bool, cx: &mut Context<AmApp>) -> AnyElement {
    if kernel {
        return fixed(app, note("It is a part of the kernel, nobody started it with values.", cx));
    }
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let n = match app.inspect.as_ref().map(|i| &i.env) {
        Some(Ok(v)) => v.len(),
        Some(Err(e)) => return fixed(app, note(e.clone(), cx)),
        None => 0,
    };
    let list = uniform_list(
        ("env", pid as usize),
        n,
        cx.processor(|app: &mut AmApp, range: std::ops::Range<usize>, _, cx| {
            let (ink, subtle) = (theme(cx).fg, theme(cx).subtle);
            let Some(Ok(v)) = app.inspect.as_ref().map(|i| &i.env) else { return Vec::new() };
            range
                .filter_map(|i| v.get(i).map(|x| (i, x)))
                .map(|(i, (k, x))| {
                    let line = div().flex().min_w_0().child(num(k.clone(), ink, cx).flex_none()).child(num_cut(format!("={}", x), subtle, cx));
                    open_line(i, vec![], line, format!("{k}={x}"), cx)
                })
                .collect()
        }),
    )
    .flex_1();
    let text = if n == 0 { "It was started with no values.".into() } else { format!("What it was started with, {}.", count(n, "value", "values")) };
    fixed(app, div().flex_1().min_h_0().flex().flex_col().child(note(text, cx)).child(list))
}

fn locks(app: &AmApp, m: &Moment, pid: u32, cx: &mut Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let ink = theme(cx).fg;
    let Some(i) = app.inspect.as_ref() else { return fixed(app, div()) };
    if i.locks.is_empty() {
        return scroll(app, note("It holds no file locks.", cx));
    }
    let one = i.locks.len() == 1;
    let name = |p: u32| m.rows.iter().find(|r| r.pid == p).map(|r| format!("{} {p}", r.name)).unwrap_or_else(|| p.to_string());
    let wait = match i.waiters[..] {
        [] => format!("Nothing waits for {}.", if one { "it" } else { "them" }),
        [p] => format!("{} waits for {}.", name(p), if one { "it" } else { "one of them" }),
        _ => format!("{} processes wait for {}.", i.waiters.len(), if one { "it" } else { "them" }),
    };
    let text = format!("{}. {wait}{}", count(i.locks.len(), "file lock", "file locks"), as_of_now(m));
    scroll(
        app,
        div().child(note(text, cx)).children(
            i.locks.iter().enumerate().map(|(n, l)| open_line(n, vec![(40., l.mode.clone())], num_cut(short(&l.path), ink, cx), format!("{} ({})", l.path, l.kind), cx)),
        ),
    )
}

// ── Trace ─────────────────────────────────────────────────────────────────

/// The state before a trace: a question, what it means, the one button, the command.
fn ask(title: &'static str, text: String, extra: Option<String>, button: &'static str, pid: u32, privileged: bool, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div()
        .child(heading(title, cx))
        .child(sentence(text, t.fg_muted).mt(px(6.)))
        .children(extra.map(|e| sentence(e, t.subtle).mt(px(6.))))
        .child(div().flex().mt(px(16.)).child(tab_button("trace-go", button, true, cx).on_click(cx.listener(move |app, _, _, cx| {
            app.attach_strace(pid, privileged);
            app.panel.calls = UniformListScrollHandle::default();
            cx.notify();
        }))))
        .child(num(act::trace_command(pid, privileged), t.subtle, cx).mt(px(16.)))
}

fn trace(app: &mut AmApp, m: &Moment, r: &ProcRow, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let pid = r.owner_pid();
    const WHAT: &str = "What does it ask the kernel for?";
    if r.kind == Kind::Kernel {
        return scroll(app, note("It is a part of the kernel, it asks nobody.", cx));
    }
    let running = app.strace.as_mut().is_some_and(|s| s.pid == pid && s.running());
    let shown = app.strace.as_ref().filter(|s| s.pid == pid).and_then(|s| {
        let l = s.log.lock().ok()?;
        Some((s.privileged, l.denied, l.said.clone(), l.lines.len(), l.rate(Instant::now()), l.slowest(4)))
    });
    let (privileged, denied, said, n, rate, slowest) = shown.unwrap_or_default();
    if !running && n == 0 {
        let explain = "Tracing shows every system call as it happens. The process goes on, a little slower.".to_string();
        // pkexec said no, or there is nobody to ask for a password
        let refused = privileged && !said.is_empty();
        if denied || refused {
            let why = if can_know(m, r) { "This kernel lets a program trace only what it started itself.".into() } else { format!("It belongs to {}, not to you.", r.user) };
            let extra = refused.then(|| format!("Not allowed this time: {}", said.trim_end_matches('.')) + ".");
            return scroll(app, ask("It needs your password", why, extra, "Allow once", pid, true, cx));
        }
        let extra = app.strace_err.clone().or_else(|| (!said.is_empty()).then(|| format!("It did not start: {}.", said.trim_start_matches("strace: ").trim_end_matches('.'))));
        return scroll(app, ask(WHAT, explain, extra, "Start tracing", pid, false, cx));
    }

    let text = match (running, n, rate) {
        (false, ..) => "The trace has ended.".to_string(),
        (true, 0, _) if privileged && said.is_empty() => "Waiting for your password.".into(),
        (true, 0, _) => "No calls yet, it sleeps.".into(),
        (true, _, None) => "Counting the calls.".into(),
        (true, _, Some(r)) => format!("{} a second, a little slower.", count(r.round() as usize, "call", "calls")),
    };
    // stay at the newest call unless someone scrolled up to read
    let at_end = {
        let h = &app.panel.calls.0.borrow().base_handle;
        h.max_offset().height + h.offset().y <= px(LINE)
    };
    if at_end && n > 0 {
        app.panel.calls.scroll_to_item(n - 1, ScrollStrategy::Bottom);
    }
    let list = uniform_list(
        ("calls", pid as usize),
        n,
        cx.processor(|app: &mut AmApp, range: std::ops::Range<usize>, _, cx| {
            let ink = theme(cx).fg;
            let Some(log) = app.strace.as_ref().and_then(|s| s.log.lock().ok()) else { return Vec::new() };
            range
                .filter_map(|i| log.lines.get(i).map(|l| (i, l)))
                .map(|(i, l)| open_line(i, vec![(66., l.at.clone())], num_cut(l.text.clone(), ink, cx), l.raw.clone(), cx))
                .collect()
        }),
    )
    .track_scroll(app.panel.calls.clone())
    .h(px(whole_lines(app.panel.calls_h.get())));
    let room = app.panel.calls_h.clone();
    let list = div().h(px(n as f32 * LINE)).min_h_0().relative().overflow_hidden().child(list).child(
        canvas(
            move |b, window, _| {
                let h = f32::from(b.size.height);
                if (room.replace(h) - h).abs() > 0.5 {
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    );
    let act = if running { "Stop tracing" } else { "Start again" };
    let top = div().flex().flex_none().items_center().gap(px(12.)).mb(px(10.)).child(kit::clipped(text, t.subtle).flex_1().text_size(px(13.)).line_height(px(18.85))).child(
        kit::link("trace-act", act, cx).on_click(cx.listener(move |app, _, _, cx| {
            if running {
                app.detach_strace();
            } else {
                app.attach_strace(pid, privileged);
            }
            cx.notify();
        })),
    );
    // 92 px, wider for a name like clock_nanosleep
    let name_w = slowest.iter().map(|x| x.0.len() as f32 * 7.3).fold(92., f32::max).min(132.);
    let often = (!slowest.is_empty()).then(|| {
        div()
            .flex_none()
            .mt(px(14.))
            .pt(px(10.))
            .pb(px(14.))
            .border_t_1()
            .border_color(t.line)
            // time inside the calls, waiting included; what it computes itself is not in it
            .child(small("Most of its time in calls goes to", t.fg_muted, cx).mb(px(4.)))
            .children(slowest.into_iter().map(|(name, f)| {
                let lit = linear_gradient(90., linear_color_stop(alpha(t.strong, 0.25), 0.), linear_color_stop(t.strong, 1.));
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(num_cut(name, t.fg, cx).w(px(name_w)).flex_none())
                    .child(div().flex_1().h(px(2.)).relative().bg(t.line_2).child(div().absolute().left_0().top_0().bottom_0().w(relative(f)).bg(lit)))
                    .child(num(format!("{:.0}%", f * 100.), t.fg, cx).w(px(44.)).flex_none().flex().justify_end())
            }))
    });
    fixed(app, div().flex_1().min_h_0().flex().flex_col().child(top).child(list).children(often))
}

// ── Cores ─────────────────────────────────────────────────────────────────

fn cores(app: &AmApp, m: &Moment, pid: u32, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let Some(cur) = app.inspect.as_ref().filter(|i| i.pid == pid).and_then(|i| i.affinity.clone()) else {
        return note("Reading…", cx).into_any_element();
    };
    let Some(machine) = m.snap.as_ref().map(|s| s.machine.clone()) else { return div().into_any_element() };
    let from1 = app.s.display.from1 as usize;
    let set = move |cpus: Vec<usize>| {
        move |app: &mut AmApp, cx: &mut Context<AmApp>| {
            if cpus.is_empty() {
                app.toast("It needs at least one core".into());
            } else {
                let o = act::set_affinity(pid, &cpus);
                app.finish(format!("taskset -cp {} {pid}", format::cpu_list(&cpus)), o, cx);
                app.load_inspect(pid, cx);
            }
            cx.notify();
        }
    };
    let many = machine.dies.len() > 1;
    let mut col = div().child(heading("Which cores may it use?", cx).mb(px(14.)));
    for (n, die) in machine.dies.iter().enumerate() {
        let on = die.iter().filter(|c| cur.contains(c)).count();
        let caption = |s: String| mono(s, 11., cx).pt(px(1.)).line_height(px(16.)).text_color(t.subtle);
        let rows: Vec<Div> = die
            .chunks(6)
            .map(|six| {
                let cells: Vec<AnyElement> = (0..6)
                    .map(|i| {
                        let Some(&c) = six.get(i) else { return div().flex_1().into_any_element() };
                        let on = cur.contains(&c);
                        let mut next = cur.clone();
                        if on {
                            next.retain(|x| *x != c);
                        } else {
                            next.push(c);
                        }
                        let (f, strong) = (set(next), t.strong);
                        div()
                            .id(("core", c))
                            .flex_1()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if on { t.subtle } else { t.line })
                            .rounded(strict::small())
                            .when(on, |d| d.bg(t.line))
                            .font_family(t.font_mono.clone())
                            .text_size(px(12.))
                            .text_color(if on { t.strong } else { t.subtle })
                            .hover(move |s| s.text_color(strong))
                            .cursor_pointer()
                            .child((c + from1).to_string())
                            .on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
                            .into_any_element()
                    })
                    .collect();
                div().flex().gap(px(6.)).children(cells)
            })
            .collect();
        col = col.child(
            div()
                .mb(px(14.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .h(px(18.))
                        .mb(px(3.))
                        .child(caption(if many { format!("Die {n}") } else { "Cores".into() }))
                        .child(caption(format!("{on} of {}", die.len()))),
                )
                .child(div().flex().flex_col().gap(px(6.)).children(rows)),
        );
    }
    let mut sets: Vec<(String, Vec<usize>)> = vec![("All".into(), machine.dies.concat())];
    if many {
        sets.extend(machine.dies.iter().enumerate().map(|(n, d)| (format!("Die {n}"), d.clone())));
    }
    if machine.first_threads.len() < sets[0].1.len() {
        sets.push(("One per core".into(), machine.first_threads.clone()));
    }
    col.child(div().flex().flex_wrap().gap(px(6.)).children(sets.into_iter().enumerate().map(|(i, (name, cpus))| {
        let f = set(cpus);
        tab_button(("cores-set", i), name, false, cx).on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
    })))
    .child(num_cut(format!("taskset -cp {} {pid}", format::cpu_list(&cur)), t.subtle, cx).mt(px(16.)))
    .into_any_element()
}

// ── Disk class ────────────────────────────────────────────────────────────

fn ionice(p: IoPrio, pid: u32) -> String {
    if p.class == 3 { format!("ionice -c3 -p {pid}") } else { format!("ionice -c{} -n{} -p {pid}", p.class, p.level) }
}

fn disk(app: &AmApp, m: &Moment, r: &ProcRow, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let pid = r.owner_pid();
    let Some(i) = app.inspect.as_ref().filter(|i| i.pid == pid) else {
        return note("Reading…", cx).into_any_element();
    };
    let cur = i.ioprio.unwrap_or(IoPrio { class: 2, level: 4 });
    let set = move |p: IoPrio| {
        move |app: &mut AmApp, cx: &mut Context<AmApp>| {
            let o = act::set_ioprio(pid, p.class, p.level);
            app.finish(ionice(p, pid), o, cx);
            app.load_inspect(pid, cx);
            cx.notify();
        }
    };
    // "only when idle" has no level: the way back starts in the middle
    let level = if cur.class == 3 { 4 } else { cur.level };
    let choices = [(1u8, "Before everyone", "needs root"), (2, "In turn", "best effort"), (3, "Only when idle", "")].map(|(class, name, hint)| {
        let on = cur.class == class;
        let f = set(IoPrio { class, level });
        let strong = t.strong;
        div()
            .id(("io-class", class as usize))
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(12.))
            .border_t_1()
            .border_color(t.line)
            .text_size(px(14.))
            .text_color(if on { t.strong } else { t.fg_muted })
            .hover(move |s| s.text_color(strong))
            .cursor_pointer()
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .rounded(px(8.))
                    .when(on, |d| d.border(px(5.)).border_color(t.strong))
                    .when(!on, |d| d.border_1().border_color(t.line_3)),
            )
            .child(div().flex_1().child(name))
            .child(small(hint, t.subtle, cx))
            .on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
    });
    let levels = (cur.class != 3).then(|| {
        div()
            .child(div().flex().justify_between().mt(px(16.)).mb(px(6.)).child(small("Level", t.fg_muted, cx)).child(small("0 goes first", t.subtle, cx)))
            .child(div().flex().p(px(3.)).gap(px(2.)).border_1().border_color(t.line_2).rounded(strict::control()).children((0u8..8).map(|l| {
                let on = cur.level == l;
                let f = set(IoPrio { class: cur.class, level: l });
                let strong = t.strong;
                div()
                    .id(("io-level", l as usize))
                    .flex_1()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(strict::segment())
                    .when(on, |d| d.bg(t.line))
                    .font_family(t.font_mono.clone())
                    .text_size(px(12.))
                    .text_color(if on { t.strong } else { t.fg_muted })
                    .hover(move |s| s.text_color(strong))
                    .cursor_pointer()
                    .child(l.to_string())
                    .on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
            })))
    });
    let knows_io = r.kind != Kind::Kernel && (can_know(m, r) || r.rd_bytes + r.wr_bytes > 0);
    let plain = |name, v: Option<String>| fact(name, num_cut(v.unwrap_or_else(|| "—".into()), t.fg, cx), &t);
    let counted = app.panel.facts.as_ref().is_some_and(|f| f.counts_waits);
    let grid = facts_grid(
        app,
        vec![
            plain("Now", knows_io.then(|| format!("{} MB/s", format::percent(r.io_rate)))),
            plain("Read", knows_io.then(|| format::bytes(r.rd_bytes as f64))),
            plain("Waits", Some(waits(r, counted))),
            plain("Written", knows_io.then(|| format::bytes(r.wr_bytes as f64))),
        ],
    );
    div()
        .child(heading("How soon does the disk serve it?", cx).mb(px(8.)))
        .children(choices)
        .children(levels)
        .child(num(ionice(cur, pid), t.subtle, cx).mt(px(16.)))
        .child(grid.mt(px(18.)).pt(px(12.)).border_t_1().border_color(t.line))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_paths() {
        assert_eq!(short("/nix/store/7k0a1b2c3d4e5f6g7h8i9j0k1l2m3n4p-zen/lib/zen -x"), "/nix/store/7k…-zen/lib/zen -x");
        assert_eq!(short("/nix/store/short"), "/nix/store/short");
        let home = crate::store::home();
        if home.to_str().is_some_and(|h| h.len() > 1) {
            assert_eq!(short(&format!("{}/a", home.display())), "~/a");
            assert_eq!(short(&home.display().to_string()), home.display().to_string());
        }
    }

    #[test]
    fn a_trace_ends_out_of_sight() {
        assert_eq!(trace_in_sight(DetailTab::Trace, true, Some(7)), Some(7));
        assert_eq!(trace_in_sight(DetailTab::Info, true, Some(7)), None, "another tab");
        assert_eq!(trace_in_sight(DetailTab::Trace, false, Some(7)), None, "the panel is closed");
        assert_eq!(trace_in_sight(DetailTab::Trace, true, None), None, "nobody is chosen");
    }

    #[test]
    fn lists_of_whole_lines() {
        assert_eq!((whole_lines(0.), whole_lines(65.9), whole_lines(66.), whole_lines(87.)), (0., 66., 66., 66.));
    }

    #[test]
    fn long_series_get_thinner() {
        assert_eq!(thin(&[1., 2.]), [1., 2.]);
        let v = thin(&vec![2.; 144]);
        assert_eq!((v.len(), v[0]), (72, 2.));
        let mut holes = vec![f32::NAN; 144];
        holes[2] = 5.;
        let v = thin(&holes);
        assert!(v[0].is_nan() && v[1] == 5. && v[2].is_nan());
    }

    #[test]
    fn counting_words() {
        assert_eq!(count(1, "file lock", "file locks"), "1 file lock");
        assert_eq!(count(1204, "call", "calls"), "1 204 calls");
    }
}
