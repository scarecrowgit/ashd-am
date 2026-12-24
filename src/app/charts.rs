//! The history: the loads over the range, one row and one colour each, with the chosen
//! process in white; under them the jobs, each a line from its beginning to its end; the time
//! cursor over all of it. The part up to the cursor is lit, what comes after it is grey.
//! Hover previews a moment, click pins it, drag moves it. On a machine with a battery two more
//! rows: its level and the machine's draw. Where nothing was measured the lines break, and the
//! lanes say why when that is known.

use std::cell::RefCell;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, DispatchPhase, Div, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TextRun, Window, canvas, div, font, point,
    prelude::*, px, relative,
};

use super::kit::{self, mono};
use super::paint::{self, Plot};
use super::{AmApp, Moment};
use crate::format::{self, ClockFmt};
use crate::history::{Blank, BlankKind, ProcSeries, Window as TimeWindow, bridge, event_t, event_words, job_name};
use crate::keymap::Action;
use crate::model::{BatStatus, Event, EventKind, Kind};
use crate::power;
use crate::settings::RangeKind;
use crate::theme::{Theme, alpha, theme};

/// Air over the first row and beside the block.
const TOP: f32 = 6.;
const SIDE: f32 = 20.;
const TICKS_H: f32 = 20.;
const LANE_H: f32 = 18.;
/// 1 Gb/s, for the fixed network scale.
const GIGABIT: f32 = 125.;
/// An event seen this recently still goes on (frames come every 2 s, every 5 s at the slowest).
const GOING_ON: f64 = 8.;

/// (window, history version, stretches without data)
pub type BlanksCache = RefCell<Option<(TimeWindow, u64, Arc<Vec<Blank>>)>>;

// ── what the moment under the cursor was like ─────────────────────────────

impl AmApp {
    fn blanks(&self, m: &Moment) -> Arc<Vec<Blank>> {
        let Ok(h) = self.hist.read() else { return Arc::default() };
        let mut cache = self.blanks.borrow_mut();
        match &*cache {
            Some((w, v, b)) if *w == m.win && (*v == h.version || self.paused) => b.clone(),
            _ => {
                let b = Arc::new(h.blanks(&m.win, m.now));
                *cache = Some((m.win, h.version, b.clone()));
                b
            }
        }
    }

    /// Nothing was measured at the moment under the cursor: since when, until when, why. For
    /// `Moment::gone`.
    pub(super) fn find_gone(&self, m: &Moment) -> Option<Blank> {
        if m.live || m.series.cpu.get(m.idx).is_none_or(|v| v.is_finite()) {
            return None;
        }
        let (from, to) = (m.t - m.win.step, m.t);
        let overlap = |b: &Blank| b.t1.min(to) - b.t0.max(from);
        let blanks = self.blanks(m);
        let best = blanks.iter().filter(|b| overlap(b) >= 0.0).max_by(|a, b| overlap(a).total_cmp(&overlap(b)));
        Some(best.copied().unwrap_or(Blank { t0: from, t1: to, kind: BlankKind::Unmeasured, open: false }))
    }

    /// The sentence of the top line about a past moment: "35 min ago, cargo test was running,
    /// memory was short"; "4 d 21 h ago, forge was off". The longest first, then what still
    /// says the most in less room; the last one may be cut.
    pub fn past_sentence(&self, m: &Moment) -> Vec<String> {
        let ago = format!("{} ago", format::span((m.now - m.t).max(0.0)));
        if let Some(b) = m.gone {
            let host = m.snap.as_ref().map(|s| s.machine.host.as_str()).unwrap_or("it");
            return shorter(&ago, None, &[b.words(host)]);
        }
        let events = self.hist.read().map(|h| h.events_in(&m.win)).unwrap_or_default();
        let (job, said) = went_on(&events, m.t - m.win.step, m.t, m.win.span());
        shorter(&ago, job, &said)
    }
}

/// The sentence about a past moment in fewer and fewer words. `job` is its name and what it
/// did, `said` the warnings: they say more than the job, and the job more than how long ago it
/// was (the clock is in the heading).
fn shorter(ago: &str, job: Option<(String, &str)>, said: &[String]) -> Vec<String> {
    let with = |first: Option<String>| first.into_iter().chain(said.iter().cloned()).collect::<Vec<_>>().join(", ");
    let full = with(job.as_ref().map(|(name, did)| format!("{name} {did}")));
    let brief = if said.is_empty() { full.clone() } else { with(job.map(|(name, _)| name)) };
    // the last warning is the worst: the kernel had to stop something
    let most = said.last().unwrap_or(&full).clone();
    let mut out: Vec<String> = Vec::new();
    for (first, rest) in [(true, &full), (true, &brief), (false, &brief), (true, &most), (false, &most)] {
        let s = match (first, rest.is_empty()) {
            (_, true) => ago.to_string(),
            (true, _) => format!("{ago}, {rest}"),
            (false, _) => rest.clone(),
        };
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// What went on between `from` and `to`: the job and what it did, and the warnings.
fn went_on(events: &[Event], from: f64, to: f64, span: f64) -> (Option<(String, &'static str)>, Vec<String>) {
    let overlap = |e: &Event| event_t(e).min(to) - e.t.max(from);
    let then = || events.iter().filter(|e| overlap(e) >= 0.0);
    // what ran most of the time; something open all day says less than a short job
    let job = then().filter(|e| e.kind == EventKind::Run).min_by(|a, b| {
        let long = |e: &Event| event_t(e) - e.t > span * 0.5;
        long(a).cmp(&long(b)).then(overlap(b).total_cmp(&overlap(a))).then((event_t(a) - a.t).total_cmp(&(event_t(b) - b.t)))
    });
    let job = job.map(|e| {
        let (name, film) = job_name(&e.text);
        (name, if film { "was on" } else { "was running" })
    });
    let mut said: Vec<String> = Vec::new();
    for kind in [EventKind::Warn, EventKind::Err] {
        for w in then().filter(|e| e.kind == kind).map(event_words) {
            if !said.contains(&w) {
                said.push(w);
            }
        }
    }
    (job, said)
}

// ── rows ──────────────────────────────────────────────────────────────────

struct Row {
    name: &'static str,
    value: String,
    /// The second line: whose value, and the value.
    who: String,
    own: String,
    color: Hsla,
    total: Vec<f32>,
    /// A quieter second line (what went out, what went into the battery).
    second: Option<Vec<f32>>,
    /// The chosen process.
    mine: Option<Vec<f32>>,
    max: f32,
    h: f32,
    /// One line per core in place of the total.
    cores: Option<Vec<Vec<f32>>>,
}

fn plot_of(h: f32) -> Plot {
    // the mock draws in `h` units over the `h - 1` px above the hairline
    let k = (h - 1.) / h;
    Plot { top: 6.2 * k, height: (h - 7.) * k }
}

fn at(vals: &[f32], i: usize) -> f32 {
    vals.get(i).copied().unwrap_or(f32::NAN)
}

/// `0.4`, `12.3`, `140`; "—" when unknown.
fn f1(v: f32) -> String {
    if !v.is_finite() {
        "—".into()
    } else if v >= 99.95 {
        format!("{v:.0}")
    } else {
        format!("{:.1}", v.max(0.0))
    }
}

fn with(v: String, unit: &str) -> String {
    if v == "—" { v } else { format!("{v}{unit}") }
}

fn whole(v: f32) -> String {
    if v.is_finite() { format!("{v:.0}%") } else { "—".into() }
}

fn gib(v: f32) -> String {
    if v.is_finite() { format::gib(v as f64) } else { "—".into() }
}

fn load_rows(app: &mut AmApp, m: &Moment, gone: bool, h: f32, t: &Theme) -> Vec<Row> {
    let (n, idx, s, f) = (m.win.n, m.idx, &m.series, &m.frame);
    let ncpu = m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32;
    let sel = m.sel_row().filter(|_| !gone).cloned();
    let ps: Option<ProcSeries> = sel.as_ref().and_then(|r| {
        // a thread has no history of its own
        let key = if r.kind == Kind::Thread { m.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.key).unwrap_or(0) } else { r.key };
        app.proc_series(&m.win, &[key]).get(&key).cloned()
    });
    let who = sel.as_ref().map(|r| r.name.replace(char::is_control, " ")).unwrap_or_default();
    let own = |v: Option<String>| v.unwrap_or_default();
    let ifaces = m.snap.as_ref().map(|s| s.ifaces.as_slice()).unwrap_or_default();
    let iface = if ifaces.is_empty() { "" } else { ifaces[app.iface % ifaces.len()].name.as_str() };

    // live, the newest bucket may still be empty: the line reaches the cursor all the same
    let series = |v: Option<&[f32]>, now: f32| -> Vec<f32> {
        let mut v = v.map(<[f32]>::to_vec).filter(|v| v.len() == n).unwrap_or_else(|| vec![f32::NAN; n]);
        if m.live && !v[n - 1].is_finite() {
            v[n - 1] = now;
        }
        v
    };
    let value = |v: &[f32], now: f32| if m.live { now } else { at(v, idx) };
    let mine = |v: Option<Vec<f32>>, max: f32| v.filter(|v| paint::max_of(v, 0.0) > max * 0.045);

    let cpu = series(Some(&s.cpu), f.cpu);
    let mem = series(Some(&s.mem), f.mem);
    let net = f.net_of(iface);
    let down = series(s.net_of(iface).map(|n| n.0), net.map(|p| p.down).unwrap_or(f32::NAN));
    let up = series(s.net_of(iface).map(|n| n.1), net.map(|p| p.up).unwrap_or(f32::NAN));
    let gpu_now = f.gpu.as_ref().map(|g| g.util).unwrap_or(f32::NAN);
    let gpu = series(Some(&s.gpu), gpu_now);
    let disk = series(Some(&s.disk), f.dr + f.dw);

    let most = paint::max_of(&down, 0.0).max(paint::max_of(&up, 0.0));
    let net_max = if app.s.display.net_fixed { GIGABIT.max(most) } else { most.max(1.0) * 1.12 };
    let disk_max = paint::max_of(&disk, 1.0) * 1.08;
    let mem_max = m.snap.as_ref().map(|s| s.frame.mtot).unwrap_or(0.0).max(paint::max_of(&mem, 1.0));
    // a graphics card nobody can read has no row
    let has_gpu = gpu.iter().any(|v| v.is_finite()) || m.snap.as_ref().is_some_and(|s| s.frame.gpu.is_some());
    // die by die, like the cores in the loads
    let order = m.snap.as_ref().map(|s| s.machine.dies.concat()).unwrap_or_default();
    let cores = app.s.every_core.then(|| order.iter().filter_map(|c| s.cores.get(*c)).map(|c| series(Some(c), f32::NAN)).collect::<Vec<_>>());
    let map_h = paint::cores_height(if m.pseries.is_some() { 57. } else { 73. }, order.len());

    let row = |name, value, own, color, total, mine, max| Row { name, value, who: who.clone(), own, color, total, second: None, mine, max, h, cores: None };
    let mut rows = vec![
        Row {
            h: if cores.is_some() { map_h } else { h },
            cores,
            ..row(
                "Processor",
                whole(value(&cpu, f.cpu)),
                own(sel.as_ref().map(|r| with(f1(r.cpu / ncpu), "%"))),
                t.prism[0],
                cpu,
                mine(ps.as_ref().map(|p| p.cpu.iter().map(|v| v / ncpu).collect()), 100.0),
                100.0,
            )
        },
        row(
            "Memory",
            gib(value(&mem, f.mem)),
            own(sel.as_ref().map(|r| format::kib(r.rss_kb as f64))),
            t.prism[1],
            mem,
            mine(ps.as_ref().map(|p| p.mem.clone()), mem_max),
            mem_max,
        ),
        Row {
            who: "at most".into(),
            second: Some(up),
            ..row("Network", with(f1(value(&down, net.map(|p| p.down).unwrap_or(f32::NAN))), " MB/s"), if gone { String::new() } else { f1(most) }, t.prism[2], down, None, net_max)
        },
    ];
    if has_gpu {
        rows.push(row(
            "Graphics",
            whole(value(&gpu, gpu_now)),
            own(sel.as_ref().map(|r| with(f1(r.gpu), "%"))),
            t.prism[3],
            gpu,
            mine(ps.as_ref().map(|p| p.gpu.clone()), 100.0),
            100.0,
        ));
    }
    rows.push(row(
        "Disks",
        with(f1(value(&disk, f.dr + f.dw)), " MB/s"),
        own(sel.as_ref().map(|r| f1(r.io_rate))),
        t.prism[4],
        disk,
        mine(ps.map(|p| p.disk), disk_max),
        disk_max,
    ));
    rows
}

/// The battery's level and the draw. On the charger the machine's draw is not known: the draw
/// row then says what goes into the battery, as its quieter line.
fn battery_rows(app: &AmApp, m: &Moment, h: f32, t: &Theme) -> Vec<Row> {
    let Some(ps) = m.pseries.clone() else { return Vec::new() };
    let hold = |v: &[f32]| {
        let mut v = v.to_vec();
        bridge(&mut v, (crate::history::HOLE / m.win.step) as usize);
        v
    };
    let (mut level, mut draw, mut charge) = (hold(&ps.level), hold(&ps.draw), hold(&ps.charge));
    let p = m.power.as_ref();
    // in a hole wider than a bucket the nearest sample is not of this moment
    let known = m.live || at(&level, m.idx).is_finite();
    let p = p.filter(|_| known);
    let now = |series: &[f32], live: Option<f32>| if m.live { live.unwrap_or(f32::NAN) } else { at(series, m.idx) };
    let (w, into) = (now(&draw, p.and_then(|p| p.draw())), now(&charge, p.and_then(|p| p.charge_rate())));
    // live, the newest bucket may still be empty: the lines reach the cursor all the same
    if m.live {
        for (v, x) in [(&mut level, p.map_or(f32::NAN, |p| p.level)), (&mut draw, w), (&mut charge, into)] {
            if let Some(last) = v.last_mut().filter(|l| !l.is_finite()) {
                *last = x;
            }
        }
    }
    let who = match p.map(|p| (p.status, p.plugged())) {
        Some((BatStatus::Discharging, _)) => "on battery",
        Some((_, true)) => "on the charger",
        _ => "",
    };
    let (draw_who, draw_own) = if w.is_finite() {
        match average_since_unplug(app, m.t) {
            // no room for the longer words in a small window
            Some((avg, true)) if !app.widths.mid => ("since unplugged", watts(avg)),
            Some((avg, true)) => ("unplugged", watts(avg)),
            Some((avg, false)) => ("on average", watts(avg)),
            None => ("", String::new()),
        }
    } else if into.is_finite() {
        ("into the battery", watts(into))
    } else {
        ("", String::new())
    };
    let max = paint::max_of(&draw, 0.0).max(paint::max_of(&charge, 0.0)) * 1.12;
    let row = |name, value, who: &str, own, total, second, max| Row { name, value, who: who.into(), own, color: t.fg, total, second, mine: None, max, h, cores: None };
    vec![
        row("Battery", whole(now(&level, p.map(|p| p.level))), who, String::new(), level, None, 100.0),
        row("Draw", watts(w), draw_who, draw_own, draw, Some(charge), max.max(14.0)),
    ]
}

fn watts(w: f32) -> String {
    if w.is_finite() { format!("{} W", format::watts(w as f64)) } else { "—".into() }
}

/// The average draw of the time on battery up to `t`; false when it began before the record.
fn average_since_unplug(app: &AmApp, t: f64) -> Option<(f32, bool)> {
    let h = app.hist.read().ok()?;
    let frames = h.power();
    let frames = &frames[..frames.partition_point(|f| f.t <= t)];
    let s = power::since_unplug(frames)?;
    let u = power::usage(frames, s.start, s.end.unwrap_or(t));
    let w = u.spent_wh / (u.on_battery / 3600.0);
    // energy that moved: a gauge that stands still is no draw of 0.0 W
    (u.on_battery >= 60.0 && u.spent_wh >= 0.05 && w >= 0.05).then_some((w as f32, !s.from_data_start))
}

fn label(r: &Row, w: f32, gap: f32, on: Option<bool>, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let name = div().id(r.name).child(r.name);
    let name = match on {
        // every core, or all together
        Some(on) => name
            .cursor_pointer()
            .when(on, |d| d.text_color(t.fg))
            .hover(move |s| s.text_color(t.strong))
            .tooltip(|_, cx| kit::tooltip("Every core, or all together", cx))
            .on_click(cx.listener(|app, _, window, cx| app.apply(Action::EveryCore, window, cx))),
        None => name,
    };
    let line = || div().flex().justify_between().gap(px(8.)).whitespace_nowrap();
    div()
        .w(px(w))
        .flex_none()
        .pr(px(gap))
        .child(
            line()
                .mt(px(3.))
                .h(px(17.))
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(t.fg_muted)
                .child(name)
                .child(mono(r.value.clone(), 12., cx).relative().top(px(1.)).line_height(px(17.)).text_color(t.strong)),
        )
        .child(
            line()
                .mt(px(1.))
                .h(px(15.))
                .text_size(px(12.))
                .line_height(px(15.))
                .child(kit::clipped(r.who.clone(), t.subtle).flex_1())
                .child(mono(r.own.clone(), 11., cx).flex_none().line_height(px(15.)).text_color(t.fg)),
        )
}

/// `keep` the values up to the cursor, or those from it on.
fn part(v: &[f32], idx: usize, before: bool) -> Vec<f32> {
    v.iter().enumerate().map(|(i, x)| if (before && i <= idx) || (!before && i >= idx) { *x } else { f32::NAN }).collect()
}

fn plot(r: Row, idx: usize, frac: f32, t: &Theme) -> Div {
    let (bg, rest, dark, white) = (t.bg, t.line_2, t.line_3, t.strong);
    let future = idx + 1 < r.total.len();
    let p = plot_of(r.h);
    let (past, after) = (part(&r.total, idx, true), part(&r.total, idx, false));
    let second = r.second.as_ref().map(|v| part(v, idx, true));
    let mine = r.mine.as_ref().map(|v| part(v, idx, true));
    div().flex_1().min_w_0().border_b_1().border_color(t.line).child(
        canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                if let Some(cores) = &r.cores {
                    paint::cores(window, &b, cores, idx, r.color, dark);
                } else {
                    paint::area(window, &b, &past, r.max, p, alpha(r.color, 0.07));
                    if future {
                        paint::line(window, &b, &after, r.max, p, rest, 1.5);
                    }
                    if let Some(v) = &second {
                        paint::line(window, &b, v, r.max, p, paint::over(bg, r.color, 0.45), 1.);
                    }
                    paint::lit_line(window, &b, &past, r.max, p, (r.color, bg), frac);
                }
                // among the cores there is no scale for one process
                if let Some(v) = mine.as_ref().filter(|_| r.cores.is_none()) {
                    paint::line(window, &b, v, r.max, p, white, 1.25);
                }
            },
        )
        .size_full(),
    )
}

// ── jobs ──────────────────────────────────────────────────────────────────

/// A line in the lanes, from `x0` to `x1` of the width.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    x0: f32,
    x1: f32,
    name: String,
    /// White: it goes on at the cursor, or it is about memory.
    on: bool,
    /// Off, asleep, not measured.
    blank: bool,
    /// Who gets a lane first.
    rank: u8,
}

/// Where a span went: its lane (`None`: the name has no room, the line stays) and whether the
/// name sits against the right edge.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    lane: Option<usize>,
    right: bool,
}

/// Give every span a lane where neither its line nor its name (`name_w`, as wide as the
/// plot is 1) meets another.
fn place(spans: &[Span], name_w: &[f32], lanes: usize) -> Vec<Place> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| spans[a].rank.cmp(&spans[b].rank).then(spans[a].x0.total_cmp(&spans[b].x0)));
    let mut taken: Vec<Vec<(f32, f32)>> = vec![Vec::new(); lanes];
    let mut out = vec![Place { lane: None, right: false }; spans.len()];
    for i in order {
        let (s, w) = (&spans[i], name_w[i]);
        let right = s.x0 + w > 1.0;
        let x = if right { 1.0 - w } else { s.x0 };
        let (from, to) = (x.min(s.x0), s.x1.max(x + w));
        let lane = taken.iter().position(|l| l.iter().all(|&(a, b)| to <= a || from >= b));
        if let Some(l) = lane {
            taken[l].push((from, to));
        }
        out[i] = Place { lane, right };
    }
    out
}

/// Where a time sits in the plots: a bucket is drawn at its end.
fn frac_of(w: &TimeWindow, t: f64) -> f32 {
    ((t - w.t_of(0)) / w.step / (w.n.max(2) - 1) as f64) as f32
}

/// The rank of a stretch nobody measured, the least of the news.
const UNMEASURED: u8 = 6;

fn spans(events: &[Event], blanks: &[Blank], w: &TimeWindow, now: f64, cursor: Option<f64>, host: &str, min_w: f32) -> Vec<Span> {
    // (from, to, name, kind, goes on)
    let mut runs: Vec<(f64, f64, String, EventKind)> = Vec::new();
    let mut last: std::collections::HashMap<String, usize> = Default::default();
    for e in events.iter().filter(|e| e.t <= now) {
        let (name, end) = (event_words(e), event_t(e).min(now));
        // the same again right after: one line
        if let Some(&i) = last.get(&name)
            && e.t - runs[i].1 <= w.span() * 0.005
        {
            runs[i].1 = runs[i].1.max(end);
            continue;
        }
        last.insert(name.clone(), runs.len());
        runs.push((e.t, end, name, e.kind));
    }
    let here = |a: f64, b: f64| match cursor {
        Some(t) => a <= t && b > t - w.step,
        None => b >= now - GOING_ON,
    };
    let mut out: Vec<Span> = runs
        .into_iter()
        .map(|(a, b, name, kind)| {
            let running = b >= now - GOING_ON;
            let long = b - a.max(w.start()) > w.span() * 0.5;
            let loud = kind == EventKind::Warn && name == "memory was short" || kind == EventKind::Err && name.starts_with("the kernel");
            let rank = match kind {
                _ if loud => 1,
                EventKind::Run if long => 4,
                EventKind::Run if running => 0,
                EventKind::Run => 2,
                _ => 5,
            };
            let (x0, x1) = (frac_of(w, a).clamp(0.0, 1.0 - min_w), if running { 1.0 } else { frac_of(w, b).min(1.0) });
            Span { x0, x1: x1.max(x0 + min_w), name, on: loud || here(a, b), blank: false, rank }
        })
        .collect();
    // before the first frame there never was a record: that is no news
    for b in blanks.iter().filter(|b| !(b.open && b.kind == BlankKind::Unmeasured) && b.t1 - b.t0 >= w.span() * 0.01) {
        let (x0, x1) = (frac_of(w, b.t0).clamp(0.0, 1.0 - min_w), frac_of(w, b.t1).min(1.0));
        let name = match b.kind {
            BlankKind::Off => b.words(host),
            BlankKind::Asleep => "asleep".into(),
            BlankKind::Unmeasured => "not measured".into(),
        };
        out.push(Span { x0, x1: x1.max(x0 + min_w), name, on: cursor.is_some_and(|t| b.t0 <= t && b.t1 > t - w.step), blank: true, rank: if b.kind == BlankKind::Unmeasured { UNMEASURED } else { 3 } });
    }
    out
}

// ── ticks ─────────────────────────────────────────────────────────────────

/// Round times of the range: (where, text).
fn ticks(w: &TimeWindow, range: RangeKind) -> Vec<(f32, String)> {
    let (t0, t1) = (w.t_of(0), w.end);
    let mut out = Vec::new();
    let mut day = format::local_midnight(t0);
    while day <= t1 {
        let next = format::local_midnight(day + 36.0 * 3600.0);
        if range == RangeKind::D7 {
            out.push((day, format::clock(day, ClockFmt::DayHm).chars().take(3).collect::<String>()));
        } else {
            let every = match range {
                RangeKind::M5 => 60.0,
                RangeKind::H1 => 600.0,
                _ => 3.0 * 3600.0,
            };
            let first = ((t0 - day) / every).ceil().max(0.0);
            let mut t = day + first * every;
            while t <= t1 && t < next {
                out.push((t, format::clock(t, ClockFmt::Hm)));
                t += every;
            }
        }
        if next <= day {
            break;
        }
        day = next;
    }
    out.into_iter().filter(|(t, _)| *t >= t0).map(|(t, s)| (frac_of(w, t), s)).collect()
}

// ── the block ─────────────────────────────────────────────────────────────

pub(super) fn text_w(window: &Window, text: &str, family: &gpui::SharedString, size: f32) -> f32 {
    let text = format::one_line(text).into_owned();
    let run = TextRun { len: text.len(), font: font(family.clone()), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
    f32::from(window.text_system().shape_line(text.into(), px(size), &[run], None).width)
}

/// The moment a pointer at `f` of the width means; `None` for now.
fn pointed(w: &TimeWindow, f: f32) -> Option<f64> {
    let i = (f * (w.n - 1) as f32).round() as usize;
    (f <= 0.985 && i < w.n - 1).then(|| w.t_of(i))
}

pub fn render(app: &mut AmApp, m: &Moment, window: &mut Window, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let (idx, frac) = (m.idx, m.frac());
    let gone = m.gone;
    let battery = m.pseries.is_some();
    let row_h = if battery {
        34.
    } else if app.widths.wide {
        42.
    } else {
        38.
    };
    let (label_w, label_gap) = if app.widths.mid { (134., 12.) } else { (150., 18.) };

    let mut rows = load_rows(app, m, gone.is_some(), row_h, &t);
    if app.s.boxes.bat {
        rows.extend(battery_rows(app, m, row_h, &t));
    }

    // ── curves, and where the cursor crosses them ──
    let mut top = TOP;
    let mut dots: Vec<(f32, Hsla)> = Vec::new();
    let mut curves = div().flex().flex_col();
    for r in rows {
        let v = at(&r.total, idx);
        if r.cores.is_none() && v.is_finite() {
            dots.push((top + plot_of(r.h).y(v, r.max), r.color));
        }
        top += r.h;
        let on = (r.name == "Processor").then_some(app.s.every_core);
        curves = curves.child(div().h(px(r.h)).flex().child(label(&r, label_w, label_gap, on, cx)).child(plot(r, idx, frac, &t)));
    }

    let probe = app.chart_probe.clone();
    if let Some(b) = probe.get() {
        app.chart_w.set(f32::from(b.size.width));
    }
    let width = app.chart_w.get().max(100.0);

    // ── jobs ──
    let mut events = app.hist.read().map(|h| h.events_in(&m.win)).unwrap_or_default();
    // a suspend is a stretch without data, not a job
    events.retain(|e| !(e.kind == EventKind::Info && (e.text == crate::history::ASLEEP || e.text == "resume from suspend")));
    if battery && let Ok(h) = app.hist.read() {
        // plug / unplug and 20 % / 10 %; the suspends among them are stretches too
        events.extend(power::events(h.power(), m.win.start(), m.win.end + 1.0).into_iter().filter(|e| !e.text.starts_with("slept")));
        events.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
    let host = m.snap.as_ref().map(|s| s.machine.host.clone()).unwrap_or_default();
    let lanes = if matches!(app.s.range, RangeKind::M5 | RangeKind::H1) { 2 } else { 3 };
    let mut spans = spans(&events, &app.blanks(m), &m.win, m.now, (!m.live).then_some(m.t), &host, 2.0 / width);
    let mut widths: Vec<f32> = spans.iter().map(|s| (text_w(window, &s.name, &t.font_sans, 12.) + 12.) / width).collect();
    // the monitor is closed often: only a line long enough to carry the words says so
    for (s, w) in spans.iter_mut().zip(&mut widths) {
        if s.rank == UNMEASURED && *w > s.x1 - s.x0 {
            s.name.clear();
            *w = 0.;
        }
    }
    let places = place(&spans, &widths, lanes);
    // a line whose name has no room lies under those that have one
    let mut placed: Vec<(Span, Place)> = spans.into_iter().zip(places).collect();
    placed.sort_by_key(|(_, p)| p.lane.is_some());
    let jobs = div().relative().h(px(lanes as f32 * LANE_H + 2.)).ml(px(label_w)).children(placed.into_iter().flat_map(|(s, p)| {
        let y = p.lane.unwrap_or(0) as f32 * LANE_H;
        let line = if s.blank {
            t.line_2
        } else if s.on {
            t.strong
        } else {
            t.line_3
        };
        let ink = if s.on {
            t.strong
        } else if s.blank {
            t.subtle
        } else {
            t.fg_muted
        };
        let bar = div().absolute().top(px(y + 16.)).h(px(1.)).left(relative(s.x0)).w(relative(s.x1 - s.x0)).bg(line);
        let name = p.lane.map(|_| {
            let name = div().absolute().top(px(y)).text_size(px(12.)).line_height(px(15.)).whitespace_nowrap().text_color(ink).child(format::one_line(&s.name).into_owned());
            if p.right { name.right_0() } else { name.left(relative(s.x0)) }
        });
        std::iter::once(bar).chain(name)
    }));

    // ── ticks, and the time at the cursor's foot ──
    let now = if m.live && !app.paused { "now".to_string() } else { format::clock(m.t, app.s.range.clock()) };
    let now_w = text_w(window, &now, &t.font_mono, 11.);
    let x = frac * width;
    let mut scale = div().relative().h(px(TICKS_H)).ml(px(label_w));
    for (f, text) in ticks(&m.win, app.s.range) {
        let w = text_w(window, &text, &t.font_mono, 11.);
        let left = f * width - w / 2.;
        let near = (f - frac).abs() <= 0.055 || (f * width - x).abs() < (w + now_w) / 2. + 8.;
        if near || left < 0. || left + w > width + 8. {
            continue;
        }
        scale = scale.child(mono(text, 11., cx).absolute().top(px(1.)).left(px(left)).line_height(px(18.)).text_color(t.subtle));
    }
    let foot = mono(now, 11., cx).absolute().bottom(px(-1.)).line_height(px(18.)).bg(t.bg).text_color(t.strong);
    let foot = if frac > 0.95 {
        foot.pl(px(6.)).left(px(x + 4. - now_w - 6.))
    } else if frac < 0.05 {
        foot.px(px(6.)).left(px(x - 4.))
    } else {
        foot.px(px(6.)).left(px(x - now_w / 2. - 6.))
    };

    // ── the cursor over everything ──
    let mouse = app.s.display.mouse;
    let (white, bg) = (t.strong, t.bg);
    let drag = app.time_drag.clone();
    let (me, held, bounds) = (cx.entity().downgrade(), drag.clone(), probe.clone());
    let cursor = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let x = (b.origin.x + px(x)).floor();
            let line = gpui::Bounds { origin: point(x, b.origin.y), size: gpui::size(px(1.), b.size.height - px(19.)) };
            window.paint_quad(gpui::fill(line, alpha(white, 0.5)));
            for (y, color) in dots {
                paint::dot(window, point(x + px(0.5), b.origin.y + px(y)), color, bg);
            }
            // a drag goes on wherever the pointer is
            if held.get() {
                let release = held.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble || !held.get() {
                        return;
                    }
                    if ev.pressed_button != Some(MouseButton::Left) {
                        held.set(false);
                    } else if let Some(f) = paint::frac_x(&bounds, ev.position.x) {
                        let _ = me.update(cx, |app, cx| {
                            app.cursor = pointed(&app.window_now(), f);
                            app.hover = None;
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| release.set(false));
            }
        },
    )
    .absolute()
    .inset_0();
    let time = div()
        .id("time")
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(SIDE + label_w))
        .right(px(SIDE))
        .child(paint::bounds_probe(probe.clone()))
        .child(cursor)
        .child(foot)
        .when(mouse, |d| {
            let (p1, p2) = (probe.clone(), probe);
            let (d1, d2) = (drag.clone(), drag);
            d.cursor_crosshair()
                .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _, cx| {
                    if d1.get() {
                        return;
                    }
                    if let Some(f) = paint::frac_x(&p1, ev.position.x) {
                        let w = app.window_now();
                        // at the right edge: now, unless that would only show the pinned moment
                        let over = pointed(&w, f).or(app.cursor.map(|_| w.end));
                        if app.hover != over {
                            app.hover = over;
                            cx.notify();
                        }
                    }
                }))
                .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                    if !*hovered && app.hover.is_some() {
                        app.hover = None;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                        if let Some(f) = paint::frac_x(&p2, ev.position.x) {
                            app.cursor = pointed(&app.window_now(), f);
                            app.hover = None;
                            d2.set(true);
                            cx.notify();
                        }
                    }),
                )
        });

    div()
        .relative()
        .flex_none()
        .pt(px(TOP))
        .px(px(SIDE))
        .border_b_1()
        .border_color(t.line)
        .child(curves)
        .child(jobs)
        .child(scale)
        .child(time)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: EventKind, t: f64, end: Option<f64>, text: &str) -> Event {
        Event { t, kind, text: text.into(), end }
    }

    fn span(x0: f32, x1: f32, rank: u8) -> Span {
        Span { x0, x1, name: "x".into(), on: false, blank: false, rank }
    }

    #[test]
    fn the_sentence_about_a_moment() {
        use EventKind::*;
        let v = [
            ev(Run, 0.0, Some(9000.0), "zen"),
            ev(Run, 1000.0, Some(1720.0), "cargo test -p x"),
            ev(Warn, 1500.0, Some(1600.0), "memory was short"),
            ev(Err, 1590.0, None, "OOM killer: cc1plus (pid 1)"),
            ev(Run, 5000.0, Some(6000.0), "mpv /films/Low tide.mkv"),
            ev(Info, 1500.0, None, "unplugged · 40%"),
        ];
        let all = |t: f64| {
            let (job, said) = went_on(&v, t - 30.0, t, 3600.0);
            shorter("5 min ago", job, &said)
        };
        let at = |t: f64| all(t)[0].clone();
        assert_eq!(at(1200.0), "5 min ago, cargo test was running");
        assert_eq!(at(1540.0), "5 min ago, cargo test was running, memory was short");
        assert_eq!(at(1600.0), "5 min ago, cargo test was running, memory was short, the kernel stopped cc1plus");
        assert_eq!(at(3000.0), "5 min ago, zen was running");
        assert_eq!(at(5500.0), "5 min ago, Low tide.mkv was on");
        assert_eq!(all(9500.0), ["5 min ago"]);
        // step by step in less room, the warning goes last
        assert_eq!(
            all(1540.0)[1..],
            ["5 min ago, cargo test, memory was short", "cargo test, memory was short", "5 min ago, memory was short", "memory was short"]
        );
        assert_eq!(all(1600.0).last().unwrap(), "the kernel stopped cc1plus");
        assert_eq!(all(1200.0), ["5 min ago, cargo test was running", "cargo test was running"]);
        assert_eq!(shorter("2 h ago", None, &["forge was off".into()]), ["2 h ago, forge was off", "forge was off"]);
    }

    #[test]
    fn names_never_meet() {
        // the running one first, then from the left; a third in the same place finds no lane
        let v = [span(0.10, 0.20, 2), span(0.18, 0.30, 2), span(0.19, 0.21, 2), span(0.9, 1.0, 0)];
        let p = place(&v, &[0.15; 4], 2);
        assert_eq!(p[3], Place { lane: Some(0), right: true });
        assert_eq!((p[0].lane, p[1].lane, p[2].lane), (Some(0), Some(1), None));
        // a name reaches past a short line, so the next one moves down
        let p = place(&[span(0.0, 0.01, 2), span(0.1, 0.11, 2)], &[0.2, 0.2], 2);
        assert_ne!(p[0].lane, p[1].lane);
    }

    #[test]
    fn lines_as_long_as_the_jobs() {
        use EventKind::*;
        let w = TimeWindow { n: 121, step: 30.0, end: 3630.0 };
        let now = 3625.0;
        let v = [
            ev(Run, 1000.0, Some(1720.0), "cargo test"),
            ev(Run, 1725.0, Some(1900.0), "cargo test"),
            ev(Run, 3000.0, Some(now - 1.0), "mpv a.mkv"),
            ev(Run, 200.0, None, "nix copy"),
        ];
        let off = [
            Blank { t0: 0.0, t1: 100.0, kind: BlankKind::Unmeasured, open: true },
            Blank { t0: 2000.0, t1: 2900.0, kind: BlankKind::Off, open: false },
        ];
        let s = spans(&v, &off, &w, now, None, "forge", 0.003);
        assert_eq!(s.iter().map(|s| (s.name.as_str(), s.on)).collect::<Vec<_>>(), [("cargo test", false), ("a.mkv", true), ("nix copy", false), ("forge was off", false)]);
        assert!((s[0].x0 - 970.0 / 3600.0).abs() < 1e-3 && (s[0].x1 - 1870.0 / 3600.0).abs() < 1e-3, "one line for both runs");
        assert_eq!(s[1].x1, 1.0);
        assert!((s[2].x1 - s[2].x0 - 0.003).abs() < 1e-5, "a mark without an end is short");
        let then = spans(&v, &off, &w, now, Some(2500.0), "forge", 0.003);
        assert_eq!(then.iter().map(|s| s.on).collect::<Vec<_>>(), [false, false, false, true]);
    }

    #[test]
    fn ticks_are_round_times() {
        let end = 1_797_500_000.0;
        for (range, few, many) in [(RangeKind::M5, 4, 5), (RangeKind::H1, 5, 6), (RangeKind::H24, 7, 8), (RangeKind::D7, 6, 7)] {
            let (n, step) = range.grid();
            let v = ticks(&TimeWindow::ending(end, n, step), range);
            assert!((few..=many).contains(&v.len()), "{range:?} {v:?}");
            assert!(v.iter().all(|(f, _)| (0.0..=1.0).contains(f)), "{v:?}");
        }
        let (n, step) = RangeKind::H1.grid();
        assert!(ticks(&TimeWindow::ending(end, n, step), RangeKind::H1).iter().all(|(_, s)| s.ends_with('0')));
    }

    #[test]
    fn the_right_edge_is_now() {
        let w = TimeWindow { n: 60, step: 5.0, end: 300.0 };
        assert_eq!((pointed(&w, 1.0), pointed(&w, 0.99)), (None, None));
        assert_eq!(pointed(&w, 0.0), Some(w.t_of(0)));
        assert_eq!(pointed(&w, 0.5), Some(w.t_of(30)));
    }

    #[test]
    fn numbers() {
        assert_eq!((f1(0.24), f1(25.44), f1(144.4), f1(f32::NAN)), ("0.2".into(), "25.4".into(), "144".into(), "—".into()));
        assert_eq!((with(f1(f32::NAN), " MB/s"), whole(12.4)), ("—".into(), "12%".into()));
    }
}
