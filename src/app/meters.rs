//! The loads under the top line: processor (every core, by die), memory, network, graphics,
//! disks and, on a machine with a battery, the battery. Each is a column of the same height
//! whose light line on top is lit as far as its load goes. All show the moment under the
//! cursor; what the machine cannot tell is left out, and at a moment nobody measured every
//! value is "—".

use gpui::{AnyElement, Context, Div, FontWeight, Hsla, canvas, div, prelude::*, px};

use super::kit::{self, Widths, bar, mono};
use super::paint::{self, Plot};
use super::{AmApp, Moment};
use crate::format;
use crate::keymap::{Action, Box_, Modal};
use crate::model::{BatStatus, IfaceInfo, PowerFrame};
use crate::power;
use crate::settings::CpuStyle;
use crate::theme::{Theme, ThemeName, theme};

/// Rows in a column, and the height of one.
const ROWS: usize = 6;
const ROW_H: f32 = 18.;
const NONE: &str = "—";

/// Nothing was measured at the moment on screen (the machine was off or asleep, or nothing
/// recorded).
fn gone(m: &Moment) -> bool {
    m.frame.t == 0.0 || m.gone.is_some()
}

pub fn render(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let w = app.widths;
    // its button is hidden there
    if w.narrow && app.modal == Some(Modal::Iface) {
        app.modal = None;
    }
    let b = app.s.boxes;
    let has_gpu = m.snap.as_ref().is_none_or(|s| s.machine.gpu.is_some());
    let bat = m.pseries.is_some();

    let grid = CoreGrid::of(m, bat);
    // (part, share of the width, the same at 1100 and below)
    let mut parts: Vec<(Box_, f32, f32)> = Vec::new();
    if b.cpu {
        let (wide, mid) = match grid.cols {
            ..=2 => (1.7, 1.4),
            3 => (2.2, 1.6),
            _ => (2.75, 1.85),
        };
        parts.push((Box_::Cpu, wide, mid));
    }
    if b.mem {
        parts.push((Box_::Mem, 1., 1.1));
    }
    if b.net {
        parts.push((Box_::Net, 1., 1.));
    }
    if b.gpu && has_gpu {
        parts.push((Box_::Gpu, 1., 1.));
    }
    if b.disk {
        parts.push((Box_::Disk, if bat { 1.1 } else { 1.24 }, 1.05));
    }
    if b.bat && bat {
        parts.push((Box_::Bat, 1.1, 1.25));
    }
    if parts.is_empty() {
        return div().into_any_element();
    }
    let share = |wide: f32, mid: f32| if w.narrow { 1. } else if w.mid { mid } else { wide };
    let all: f32 = parts.iter().map(|p| share(p.1, p.2)).sum();
    let ends = parts.len() - 1;
    let cols: Vec<(f32, f32, Load)> = parts
        .into_iter()
        .enumerate()
        .map(|(i, (part, wide, mid))| {
            // what is left between the paddings below
            let side = if w.mid { 14. } else { 16. };
            let pads = if i == 0 { 20. } else { side + 1. } + if i == ends { 20. } else { side };
            let room = app.win_w * share(wide, mid) / all - pads;
            let load = match part {
                Box_::Cpu => cpu(app, m, &grid, room, &t, cx),
                Box_::Mem => mem(m, w, room, &t, cx),
                Box_::Net => net(app, m, room, &t, cx),
                Box_::Gpu => gpu(app, m, room, &t, cx),
                Box_::Disk => disks(app, m, room, &t, cx),
                Box_::Bat | Box_::Hist => battery(app, m, w, room, &t, cx),
            };
            (wide, mid, load)
        })
        .collect();

    let last = cols.len() - 1;
    let cells = cols.into_iter().enumerate().map(|(i, (wide, mid, load))| {
        let (side, top, bottom) = if w.narrow {
            (14., 8., 8.)
        } else if w.mid {
            (14., 11., 12.)
        } else {
            (16., 11., 12.)
        };
        let share = share(wide, mid);
        let click = load.click.clone();
        // the padding goes inside, or it would count against the shares
        kit::grow(div(), share).min_w_0().h_full().child(
            div()
                .id(("load", i))
                .relative()
                .size_full()
                .pt(px(top))
                .pb(px(bottom))
                .pl(px(if i == 0 { 20. } else { side + 1. }))
                .pr(px(if i == last {
                    20.
                } else if w.narrow {
                    10.
                } else {
                    side
                }))
                .when_some(click, |d, a| d.cursor_pointer().on_click(cx.listener(move |app, _, window, cx| app.apply(a.clone(), window, cx))))
                // hairlines are elements: a border would be painted over the light
                .when(i > 0, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(1.)).bg(t.line)))
                .child(kit::light_line(load.share, load.color).when(i > 0, |d| d.left_0()))
                .child(load.head)
                .when(!w.narrow, |d| d.children(load.body)),
        )
    });
    div()
        .flex()
        .flex_none()
        .relative()
        .h(px(if w.narrow { 60. } else { 184. }))
        .py(px(1.))
        .child(div().absolute().left_0().right_0().top_0().h(px(1.)).bg(t.line))
        .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(t.line))
        .children(cells)
        .into_any_element()
}

/// One column.
struct Load {
    /// How far its light line goes, 0..=1.
    share: f32,
    color: Hsla,
    head: Div,
    body: Vec<AnyElement>,
    click: Option<Action>,
}

// ── pieces ────────────────────────────────────────────────────────────────────────────────

/// No room for the unit of a rate in the head: the number is in MB/s then.
fn unitless(w: Widths, room: f32) -> bool {
    w.mid || room < 125.
}

/// "6.7G Memory": the value large, its unit and the name after it (under it in a narrow window).
fn head(value: String, unit: &str, name: &'static str, w: Widths, room: f32, t: &Theme) -> Div {
    let big = div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.strong);
    let small = |s: String| div().flex_none().text_size(px(13.)).text_color(t.fg_muted).child(s);
    if w.narrow {
        return div()
            .whitespace_nowrap()
            .overflow_hidden()
            .child(big.text_size(px(20.)).line_height(px(24.)).child(value))
            .child(small(name.into()).line_height(px(18.)));
    }
    // GPUI has no baselines: the small text sits 4 px lower in its line
    div()
        .h(px(30.))
        .flex()
        .items_start()
        .gap(px(7.))
        .whitespace_nowrap()
        .line_height(px(30.))
        .child(big.text_size(px(24.)).pt(px(1.)).child(value))
        .when(!unit.is_empty() && !unitless(w, room), |d| d.child(small(unit.into()).pt(px(5.)).ml(px(-3.))))
        .child(small(name.into()).pt(px(5.)))
}

/// The line under the head: where the numbers come from, and a state on the right.
fn caption(left: impl IntoElement, right: String, t: &Theme) -> Div {
    div()
        .h(px(18.))
        .mb(px(3.))
        .flex()
        .justify_between()
        .gap(px(6.))
        .font_family(t.font_mono.clone())
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(t.subtle)
        .whitespace_nowrap()
        .child(left)
        .child(div().flex_none().child(right))
}

/// The left text of a caption, or nothing when it would have to be cut: a number cut in two
/// says something else.
fn whole(text: String, right: &str, room: f32) -> String {
    let n = text.chars().count() + right.chars().count();
    if n as f32 * 6.6 + 6. > room { String::new() } else { text }
}

fn source(text: impl Into<gpui::SharedString>, t: &Theme) -> Div {
    kit::clipped(text, t.subtle).flex_1()
}

/// How the rows of a column are laid out: widths of the names and of the values.
#[derive(Clone, Copy)]
struct RowFmt {
    name: f32,
    value: f32,
    color: Hsla,
    w: Widths,
    /// The width of the column.
    room: f32,
}

/// What a line between a name and a value needs to still say something.
const LINE_MIN: f32 = 12.;
/// The extra text of a row in a wide window, with its gap.
const MORE_W: f32 = 105.;

impl RowFmt {
    /// The lines give way first: names and values stay whole.
    fn lined(&self) -> bool {
        !self.w.mid && self.room >= self.name + self.value + 16. + LINE_MIN
    }

    fn more(&self) -> bool {
        self.w.wide && self.room >= self.name + self.value + 16. + LINE_MIN + MORE_W
    }
}

struct Row {
    name: String,
    value: String,
    /// The line between them, 0..=1.
    share: Option<f32>,
    /// More, shown in a wide window only. `Some("")` keeps its place.
    more: Option<String>,
}

fn row(name: impl Into<String>, value: impl Into<String>, share: impl Into<Option<f32>>) -> Row {
    Row { name: name.into(), value: value.into(), share: share.into(), more: None }
}

fn line_box() -> Div {
    div().h(px(ROW_H)).flex().items_center().gap(px(8.)).text_size(px(13.)).line_height(px(ROW_H)).whitespace_nowrap()
}

fn value(text: impl Into<gpui::SharedString>, t: &Theme, cx: &Context<AmApp>) -> Div {
    mono(text, 12., cx).flex_none().line_height(px(ROW_H)).text_color(t.fg)
}

impl Row {
    fn draw(self, f: RowFmt, t: &Theme, cx: &Context<AmApp>) -> AnyElement {
        let lined = self.share.is_some() && f.lined();
        let name = kit::clipped(self.name, t.fg_muted);
        // Ash's face is wider
        let room = f.name + if t.name == ThemeName::Ash { 4. } else { 0. };
        line_box()
            .when(!f.lined(), |d| d.gap(px(6.)))
            // a name without a line may use the room of the line
            .child(match (lined, f.name > 0.) {
                (true, true) => name.flex_none().w(px(room)),
                (true, false) => name.flex_none(),
                _ => name.flex_1(),
            })
            .when_some(self.share.filter(|_| lined), |d, s| d.child(bar(s, 2., f.color, cx).min_w(px(12.))))
            .when_some(self.more.filter(|_| f.more()), |d, x| d.child(value(x, t, cx).text_color(t.subtle).min_w(px(87.)).mr(px(10.)).flex().justify_end()))
            .child(value(self.value, t, cx).when(f.lined(), |d| d.min_w(px(f.value)).flex().justify_end()))
            .into_any_element()
    }
}

/// The last `n` buckets up to `idx`; those before the window are "no data".
fn tail(vals: &[f32], idx: usize, n: usize) -> Vec<f32> {
    (0..n).map(|i| (idx + i + 1).checked_sub(n).and_then(|j| vals.get(j)).copied().unwrap_or(f32::NAN)).collect()
}

/// A curve over a hairline.
fn spark(vals: Vec<f32>, max: f32, plot: Plot, color: Hsla, width: f32, t: &Theme) -> gpui::Canvas<()> {
    let base = t.line;
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            paint::hline(window, &b, f32::from(b.size.height) - 0.5, base, false);
            paint::line(window, &b, &vals, max, plot, color, width);
        },
    )
}

/// `6.7G`, `412G`; below a tenth in megabytes.
fn gb(g: f32) -> String {
    if g > 0.0 && g < 0.05 { format::gib(g as f64) } else { one(g) + "G" }
}

/// One decimal, none from 100 on.
fn one(v: f32) -> String {
    if v >= 99.95 { format!("{v:.0}") } else { format!("{:.1}", v.max(0.0)) }
}

/// What is used of a size, in the unit of the size: `412/930G`, `2.1/3.6T`.
fn of_size(used: f64, size: f64) -> String {
    let (unit, div) = [("T", 40), ("G", 30)].into_iter().find(|u| size >= (1u64 << u.1) as f64).unwrap_or(("M", 20));
    let d = (1u64 << div) as f64;
    let n = |v: f64| if v < 9.95 && (unit == "T" || size / d < 9.95) { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{}/{}{unit}", n(used / d), n(size / d))
}

/// A network rate as (number, unit).
fn net_rate(v: f32) -> (String, &'static str) {
    if v < 0.05 { (format!("{:.0}", v.max(0.0) * 1000.0), "KB/s") } else { (one(v), "MB/s") }
}

fn celsius(c: f32) -> String {
    format!("{} °C", c.round() as i32)
}

fn percent(v: f32) -> String {
    format!("{}%", v.round() as i32)
}

// ── processor ─────────────────────────────────────────────────────────────────────────────

/// Where the cores go: the CPUs of each die, columns and rows inside a die.
struct CoreGrid {
    dies: Vec<Vec<usize>>,
    per_die: usize,
    rows: usize,
    /// Columns in all.
    cols: usize,
}

impl CoreGrid {
    fn of(m: &Moment, small: bool) -> CoreGrid {
        let machine = m.snap.as_ref().map(|s| s.machine.clone()).unwrap_or_default();
        Self::plan(machine.dies.clone(), small)
    }

    /// `small`: a laptop, where six columns share the width.
    fn plan(dies: Vec<Vec<usize>>, small: bool) -> CoreGrid {
        let most = dies.iter().map(Vec::len).max().unwrap_or(0);
        let nice = match (dies.len(), most) {
            (2.., _) | (_, ..=8) => 2,
            (_, ..=18) if small => 3,
            _ => 4,
        };
        let per_die = nice.max(most.div_ceil(ROWS));
        CoreGrid { cols: per_die * dies.len(), rows: most.div_ceil(per_die), per_die, dies }
    }

    /// Rows left under the cores.
    fn free(&self) -> usize {
        ROWS.saturating_sub(self.rows)
    }
}

/// Drop facts until the rest fits into `room`: those that give way first, first.
fn fit_facts(mut facts: Vec<(String, u8)>, room: f32) -> Vec<(String, u8)> {
    // mono 12, 12 px between them
    let width = |f: &[(String, u8)]| f.iter().map(|x| x.0.chars().count() as f32 * 7.2 + 12.).sum::<f32>();
    while width(&facts) > room {
        let Some(first) = facts.iter().map(|f| f.1).max() else { break };
        facts.retain(|f| f.1 != first);
    }
    facts
}

fn cpu(app: &AmApp, m: &Moment, grid: &CoreGrid, room: f32, t: &Theme, cx: &Context<AmApp>) -> Load {
    let (f, o, w, gone) = (&m.frame, &app.s.display, app.widths, gone(m));
    let color = t.prism[0];
    let load = if gone { NONE.to_string() } else { f.load.map(|l| if l < 10. { format!("{l:.2}") } else { format!("{l:.1}") }).join(" ") };
    let rapl = m.snap.as_ref().and_then(|s| s.rapl).filter(|_| m.live && o.watts);
    let power = m.power.as_ref().filter(|_| !gone && o.watts);
    let cores_w = rapl.map(|r| r.cores).or_else(|| power.and_then(|p| p.cores_w));

    // facts on the right of the head, each with how early it gives way when they do not fit
    let mut facts: Vec<(String, u8)> = Vec::new();
    if !gone {
        // a wide window has room for it; asked for in Setup it is the last to go
        if w.wide || o.detail {
            let early = if o.detail { 0 } else { 5 };
            facts.extend([("programs", f.usr), ("kernel", f.sys), ("rest", f.nice + f.irq)].map(|(n, v)| (format!("{n} {}", one(v)), early)));
        }
        if !w.mid && o.freq {
            facts.extend(f.freq.map(|g| (format!("{g:.1} GHz"), 3)));
        }
        if o.temp {
            facts.extend(f.ctemp.map(|c| (celsius(c), 1)));
        }
        // a laptop has it in the battery column
        if !w.mid && !app.has_battery() {
            facts.extend(rapl.map(|r| (format!("{} W", format::watts(r.package as f64)), 4)));
        }
        if !w.mid && grid.free() == 0 {
            facts.push((format!("load {load}"), 2));
        }
    }
    let facts = fit_facts(facts, room - 113.);
    let head = head(if gone { NONE.into() } else { percent(f.cpu) }, "", "Processor", w, room, t)
        .when(!w.narrow, |d| d.child(div().flex_1().flex().justify_end().gap(px(12.)).pt(px(5.)).children(facts.into_iter().map(|(x, _)| mono(x, 12., cx).flex_none().text_color(t.subtle)))));

    let machine = m.snap.as_ref().map(|s| s.machine.clone()).unwrap_or_default();
    let split = |c: usize| -> (f32, f32) {
        // programs, kernel
        let x = f.cores.get(c).copied().unwrap_or(0.0);
        if m.live
            && let Some(s) = m.snap.as_ref().and_then(|s| s.cores.get(c))
        {
            return (s.user + s.nice, s.system + s.irq);
        }
        let all = (f.usr + f.sys + f.nice + f.irq).max(1e-3);
        (x * (f.usr + f.nice) / all, x * (f.sys + f.irq) / all)
    };
    let core = |c: usize| {
        let x = f.cores.get(c).copied().unwrap_or(0.0);
        let meter = match app.s.cpu_style {
            CpuStyle::Graph if !gone => {
                // the root keeps small loads visible
                let vals = tail(m.series.cores.get(c).map(Vec::as_slice).unwrap_or_default(), m.idx, 26);
                let vals = vals.into_iter().map(|v| (v.clamp(0.0, 100.0) / 100.0).powf(0.62)).collect();
                spark(vals, 1.0, Plot { top: 1., height: 14. }, color, 1.25, t).flex_1().min_w_0().h(px(16.)).into_any_element()
            }
            CpuStyle::Text => div().flex_1().into_any_element(),
            _ => {
                let (p, k) = if gone {
                    (0.0, 0.0)
                } else if o.detail {
                    split(c)
                } else {
                    (x, 0.0)
                };
                let kernel = div().absolute().top_0().bottom_0().left(gpui::relative(p.clamp(0.0, 100.0) / 100.0)).w(gpui::relative(k.clamp(0.0, 100.0) / 100.0)).bg(t.fg_muted);
                bar(p / 100.0, 2., color, cx).when(k > 0.0, |d| d.child(kernel)).into_any_element()
            }
        };
        line_box()
            .when(grid.cols > 8, |d| d.gap(px(4.)))
            .when(grid.cols <= 8, |d| {
                d.child(mono(format!("{}", if o.from1 { c + 1 } else { c }), 11., cx).flex_none().w(px(16.)).line_height(px(ROW_H)).text_color(t.subtle))
            })
            .child(meter)
            .when(grid.cols <= 4 && !w.mid, |d| d.child(value(if gone { NONE.into() } else { percent(x) }, t, cx).w(px(30.)).flex().justify_end()))
    };
    let several = grid.dies.len() > 1;
    let gap = match grid.cols {
        9.. => 4.,
        _ if w.mid => 12.,
        _ => 16.,
    };
    let dies = grid.dies.iter().enumerate().map(|(i, die)| {
        let left = match (several, i) {
            (false, _) => machine.cpu_model.clone(),
            (true, 0) if !w.mid && !machine.cpu_model.is_empty() => format!("{}, die 0", machine.cpu_model),
            _ => format!("die {i}"),
        };
        let right = match (several, f.dtemp.get(i)) {
            (false, _) => format!("{} threads", die.len()),
            _ if gone && o.temp => NONE.into(),
            (true, Some(c)) if o.temp => celsius(*c),
            _ => String::new(),
        };
        let columns = die.chunks(grid.rows.max(1)).map(|c| div().flex_1().min_w_0().children(c.iter().map(|c| core(*c)))).collect::<Vec<_>>();
        // a last column that is not there keeps its place
        let missing = grid.per_die - columns.len();
        div()
            .flex_1()
            .min_w_0()
            .child(caption(source(left, t), right, t))
            .child(div().flex().gap(px(gap)).children(columns).children((0..missing).map(|_| div().flex_1())))
    });
    let mut body = vec![div().flex().gap(px(if w.mid { 16. } else { 28. })).children(dies).into_any_element()];
    let fmt = RowFmt { name: 0., value: 0., color, w, room };
    let mut under = vec![row("Load", load, None)];
    under.extend(cores_w.map(|c| row("Cores and cache", format!("{} W", format::watts(c as f64)), None)));
    body.extend(under.into_iter().take(grid.free()).map(|r| r.draw(fmt, t, cx)));
    Load { share: if gone { 0.0 } else { f.cpu / 100.0 }, color, head, body, click: None }
}

// ── memory ────────────────────────────────────────────────────────────────────────────────

fn mem(m: &Moment, w: Widths, room: f32, t: &Theme, cx: &Context<AmApp>) -> Load {
    let (f, gone) = (&m.frame, gone(m));
    // the size does not change: at a moment without data it is the one of now
    let now = m.snap.as_ref().map(|s| &s.frame);
    let or_now = |v: f32, n: Option<f32>| if v > 0.0 && !gone { v } else { n.unwrap_or(0.0) };
    let total = or_now(f.mtot, now.map(|n| n.mtot)).max(0.001);
    let swap = or_now(f.stot, now.map(|n| n.stot));
    let color = t.prism[1];
    let fmt = RowFmt { name: 46., value: 36., color, w, room };
    let r = |name: &str, v: f32, of: f32| if gone { row(name, NONE, 0.0) } else { row(name, gb(v), v / of) };
    let mut rows = vec![
        r("Used", f.mem, total),
        r("Shared", f.shm, total),
        r("Buffers", f.buf, total),
        r("Cache", f.cache, total),
        r("Free", (total - f.mem - f.buf - f.cache).max(0.0), total),
    ];
    if swap > 0.0 {
        rows.push(r("Swap", f.swap, swap));
    }
    let left = if gone { NONE.into() } else { format!("{} left", gb(f.avail)) };
    let mut body = vec![caption(source(whole(format!("of {}", gb(total)), &left, room), t), left, t).into_any_element()];
    body.extend(rows.into_iter().map(|r| r.draw(fmt, t, cx)));
    Load { share: if gone { 0.0 } else { f.mem / total }, color, head: head(if gone { NONE.into() } else { gb(f.mem) }, "", "Memory", w, room, t), body, click: None }
}

// ── network ───────────────────────────────────────────────────────────────────────────────

/// `192.168.1.42, 1 Gb/s`, `off`.
fn iface_note(i: &IfaceInfo) -> String {
    if !i.up {
        return "off".into();
    }
    format!("{}, {}", i.addr.split('/').next().unwrap_or(&i.addr), i.link)
}

fn net(app: &AmApp, m: &Moment, room: f32, t: &Theme, cx: &mut Context<AmApp>) -> Load {
    let (w, gone) = (app.widths, gone(m));
    let color = t.prism[2];
    let ifaces = m.snap.as_ref().map(|s| s.ifaces.clone()).unwrap_or_default();
    let i = app.iface_index();
    let Some(ifc) = ifaces.get(i).cloned() else {
        let body = vec![caption(source("no interface", t), String::new(), t).into_any_element()];
        return Load { share: 0.0, color, head: head(NONE.into(), "", "Network", w, room, t), body, click: None };
    };
    let point = m.frame.net_of(&ifc.name).cloned().unwrap_or_default();
    let (down, up) = m.series.net_of(&ifc.name).unwrap_or_default();
    let fixed = app.s.display.net_fixed;
    let most = |v: &[f32], now: f32| paint::max_of(v, if now.is_finite() { now } else { 0.0 });
    let (most_down, most_up) = (most(down, point.down), most(up, point.up));
    let share = point.down / if fixed { 125.0 } else { most_down.max(1.0) * 1.12 };

    let open = app.modal == Some(Modal::Iface);
    let strong = t.strong;
    let color_now = if open { t.strong } else { t.fg_muted };
    let pick = div()
        .id("iface")
        .group("iface")
        .flex()
        .items_center()
        .gap(px(2.))
        .min_w_0()
        .cursor_pointer()
        .text_color(color_now)
        .hover(move |s| s.text_color(strong))
        .child(div().min_w_0().overflow_hidden().child(ifc.name.clone()))
        .child(kit::icon("icons/chevron_down.svg", 12., if open { t.strong } else { t.subtle }).group_hover("iface", move |s| s.text_color(strong)))
        .on_click(cx.listener(|app, _, window, cx| app.apply(Action::IfaceMenu, window, cx)));
    let link = if ifc.up { ifc.link.clone() } else { "off".into() };
    let mut body = vec![caption(pick, link, t).into_any_element()];

    let fmt = RowFmt { name: 0., value: 0., color, w, room };
    if gone {
        body.extend([row("In", NONE, 0.0), row("Out", NONE, 0.0), row("All", NONE, None)].map(|r| r.draw(fmt, t, cx)));
    } else {
        for (name, now, most, series) in [("In", point.down, most_down, down), ("Out", point.up, most_up, up)] {
            let (n, unit) = net_rate(now);
            let vals = tail(series, m.idx, 60);
            // what is next to nothing stays low instead of filling the height
            let max = if fixed { 125.0 } else { paint::max_of(&vals, 0.1) * 1.05 };
            body.push(
                line_box()
                    .child(div().flex_1().text_color(t.fg_muted).child(name))
                    .when(w.wide, |d| {
                        let (n, unit) = net_rate(most);
                        d.child(value(if unit == "MB/s" { format!("at most {n}") } else { format!("at most {n} {unit}") }, t, cx).text_color(t.subtle))
                    })
                    .child(value(format!("{n} {unit}"), t, cx))
                    .into_any_element(),
            );
            body.push(spark(vals, max, Plot { top: 4.5, height: 22. }, color, 1.5, t).w_full().h(px(27.)).into_any_element());
        }
        let all = format!("{}, {}", format::bytes(point.rx_total), format::bytes(point.tx_total));
        // in the narrowest column the numbers stand alone rather than behind a "…"
        let name = if all.chars().count() as f32 * 7.2 + 24. > room { "" } else { "All" };
        body.push(row(name, all, None).draw(fmt, t, cx));
    }
    if open && !w.narrow {
        let items = ifaces.iter().enumerate().map(|(k, x)| app.menu_item(("iface", k), k, x.name.clone(), iface_note(x), k == i, cx).into_any_element()).collect();
        body.push(kit::menu(300., |c| c.left(px(9.)).top(px(62.)), items, cx).into_any_element());
    }
    let (n, unit) = match (gone, unitless(w, room)) {
        (true, _) => (NONE.into(), ""),
        // without its unit the number is always in MB/s
        (_, true) => (one(point.down), ""),
        _ => net_rate(point.down),
    };
    Load { share: if gone { 0.0 } else { share }, color, head: head(n, unit, "Network", w, room, t), body, click: None }
}

// ── graphics ──────────────────────────────────────────────────────────────────────────────

fn gpu(app: &AmApp, m: &Moment, room: f32, t: &Theme, cx: &Context<AmApp>) -> Load {
    let (w, o, gone) = (app.widths, &app.s.display, gone(m));
    let info = m.snap.as_ref().and_then(|s| s.machine.gpu.clone()).unwrap_or_default();
    // a frame without the card is a moment without its numbers
    let none = gone || m.frame.gpu.is_none();
    let g = m.frame.gpu.clone().unwrap_or_default();
    let color = t.prism[3];
    let fmt = RowFmt { name: 38., value: 50., color, w, room };
    let r = |name: &str, v: String, share: Option<f32>| if none { row(name, NONE, share.map(|_| 0.0)) } else { row(name, v, share) };
    let clock = o.freq.then(|| {
        r(
            "Clock",
            if g.sclk >= 1000. { format!("{:.1} GHz", g.sclk / 1000.) } else { format!("{:.0} MHz", g.sclk) },
            (info.clock_max > 0.).then(|| g.sclk / info.clock_max),
        )
    });
    let engine = |name: &str, v: Option<f32>| v.map(|v| r(name, percent(v), Some(v / 100.)));
    let mut rows: Vec<Row> = Vec::new();
    rows.extend(engine("Video", g.video));
    if info.integrated {
        // the chip has no meter of its own: RAPL's share of the package, when it is there
        let power = m.snap.as_ref().and_then(|s| s.rapl).filter(|_| m.live).map(|r| r.gpu).or_else(|| m.power.as_ref().and_then(|p| p.gpu_w));
        rows.extend(power.filter(|_| o.watts).map(|p| r("Power", format!("{} W", format::watts(p as f64)), None)));
        rows.extend(clock);
        if !none {
            rows.extend(engine("3D", Some(g.util)));
        }
        rows.extend(engine("Copy", g.copy));
    } else {
        let short = |v: f32| if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") };
        if none || g.vram_total > 0. {
            rows.push(r("VRAM", format!("{}/{:.0}G", short(g.vram_used), g.vram_total), Some(g.vram_used / g.vram_total.max(0.001))));
        }
        if o.watts {
            let cap = g.power_cap > 0.;
            let watts = if cap { format!("{:.0}/{:.0}W", g.power, g.power_cap) } else { format!("{:.0}W", g.power) };
            rows.push(r("Power", watts, (none || cap).then(|| g.power / g.power_cap.max(1.))));
        }
        rows.extend(clock);
        if o.temp {
            rows.push(r("Heat", celsius(g.temp), Some(g.temp / 110.)));
        }
        rows.extend(info.fan_max.map(|max| r("Fan", format!("{:.0} rpm", g.fan), (max > 0.).then(|| g.fan / max))));
    }
    let (left, right) = match (info.integrated, none) {
        (true, _) => (info.name.clone(), "in the chip".to_string()),
        (false, _) if !o.temp => (info.driver.clone(), String::new()),
        (false, true) => (info.driver.clone(), NONE.into()),
        (false, false) => (info.driver.clone(), celsius(g.temp)),
    };
    let name = info.name.clone();
    let left = div().id("gpu-name").flex_1().min_w_0().flex().child(source(left, t)).tooltip(move |_, cx| kit::tooltip(name.clone(), cx));
    let mut body = vec![caption(left, right, t).into_any_element()];
    body.extend(rows.into_iter().map(|r| r.draw(fmt, t, cx)));
    Load { share: if none { 0.0 } else { g.util / 100.0 }, color, head: head(if none { NONE.into() } else { percent(g.util) }, "", "Graphics", w, room, t), body, click: None }
}

// ── disks ─────────────────────────────────────────────────────────────────────────────────

/// A mount point as people call it: `~/media`, `KINGSTON`.
fn mount_name(dir: &str, home: &str) -> String {
    if !home.is_empty()
        && let Some(rest) = dir.strip_prefix(home)
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("~{rest}");
    }
    let removable = dir.strip_prefix("/run/media/").and_then(|r| r.split_once('/')).map(|r| r.1);
    removable.or_else(|| dir.strip_prefix("/media/")).or_else(|| dir.strip_prefix("/mnt/")).unwrap_or(dir).to_string()
}

fn disks(app: &AmApp, m: &Moment, room: f32, t: &Theme, cx: &Context<AmApp>) -> Load {
    let (f, w, gone) = (&m.frame, app.widths, gone(m));
    let color = t.prism[4];
    let fmt = RowFmt { name: 66., value: 58., color, w, room };
    let keep = |mut r: Row| {
        r.more = r.more.or(Some(String::new()));
        r
    };
    let mut rows: Vec<Row> = Vec::new();
    // how full each one was is not kept: in the past only the totals are
    if m.live || gone {
        let home = crate::store::home();
        let home = home.to_string_lossy();
        let mut mounts: Vec<_> = m.snap.as_ref().map(|s| s.disks.iter().collect()).unwrap_or_default();
        mounts.sort_by_key(|d: &&crate::model::DiskUse| (d.dir != "/", d.dir.starts_with("/boot") || d.dir.starts_with("/efi")));
        for d in mounts.into_iter().take(ROWS - 2) {
            let name = mount_name(&d.dir, &home);
            rows.push(if gone {
                row(name, NONE, 0.0)
            } else {
                let mut r = row(name, of_size(d.used as f64, d.size as f64), d.used as f32 / d.size.max(1) as f32);
                r.more = Some(format!("r {}  w {}", one(d.r), one(d.w)));
                r
            });
        }
    }
    let disk = f.disk.as_ref().filter(|_| !gone);
    let spare = ROWS - 2 - rows.len();
    let heat = disk.and_then(|d| d.temp).filter(|_| app.s.display.temp).map(|c| row("Heat", celsius(c), c / 100.0));
    let wait = disk.and_then(|d| d.wait).map(|ms| row("Answers in", format!("{} ms", one(ms)), None));
    rows.extend(heat.into_iter().chain(wait).take(spare));
    for (name, v) in [("Read", f.dr), ("Write", f.dw)] {
        rows.push(if gone { row(name, NONE, 0.0) } else { row(name, if v < 9.95 { format!("{v:.1} MB/s") } else { format!("{v:.0} MB/s") }, v / 200.0) });
    }
    let sum = f.dr + f.dw;
    let share = sum / (paint::max_of(&m.series.disk, sum.max(1.0)) * 1.08);
    let (name, busy) = match disk {
        Some(d) => (d.name.clone(), format!("busy {}", percent(d.busy))),
        None if gone => (m.snap.as_ref().and_then(|s| s.frame.disk.as_ref()).map(|d| d.name.clone()).unwrap_or_default(), NONE.into()),
        // a moment recorded before this was
        None => (String::new(), String::new()),
    };
    let mut body = vec![caption(source(name, t), busy, t).into_any_element()];
    body.extend(rows.into_iter().map(|r| keep(r).draw(fmt, t, cx)));
    let (v, unit) = if gone { (NONE.into(), "") } else { (one(sum), "MB/s") };
    Load { share: if gone { 0.0 } else { share }, color, head: head(v, unit, "Disks", w, room, t), body, click: None }
}

// ── battery ───────────────────────────────────────────────────────────────────────────────

/// When the charger was taken out before `t`: the clock, with the day when it was not today.
/// "no" on the charger, None when no sample is that old.
fn unplugged(app: &AmApp, p: &PowerFrame, t: f64) -> Option<String> {
    if p.plugged() {
        return Some("no".into());
    }
    let h = app.hist.read().ok()?;
    let frames = h.power();
    let s = power::since_unplug(&frames[..frames.partition_point(|f| f.t <= t)])?;
    if s.from_data_start || s.end.is_some() {
        return None;
    }
    let fmt = if t - s.start < 86400.0 { format::ClockFmt::Hm } else { format::ClockFmt::DayHm };
    Some(format::clock(s.start, fmt))
}

fn battery(app: &AmApp, m: &Moment, w: Widths, room: f32, t: &Theme, cx: &Context<AmApp>) -> Load {
    let info = m.snap.as_ref().and_then(|s| s.battery.clone()).unwrap_or_default();
    // white: the battery is not a load
    let color = t.fg;
    let fmt = RowFmt { name: 66., value: 44., color, w, room };
    let watts = |v: f32| format!("{} W", format::watts(v as f64));
    // a line full at what this kind of machine draws when it works hard
    let of = |v: f32| v / 15.0;
    let mut rows: Vec<Row> = Vec::new();
    match (&m.power, &m.pgap) {
        (Some(p), _) => {
            let time = |rate: Option<f32>| rate.and_then(|w| power::time_left(p, w)).map(|s| format::span((s / 60.0).floor() * 60.0)).unwrap_or_else(|| NONE.into());
            match p.status {
                BatStatus::Discharging => rows.push(row("Left", time(m.avg_draw.or(p.watts)), None)),
                BatStatus::Charging => rows.push(row("Full in", time(p.watts), None)),
                BatStatus::Full => rows.push(row("Charger", "full", None)),
                BatStatus::Held => rows.push(row("Charger", "holds", None)),
                BatStatus::Unknown => {}
            }
            // the machine's draw on battery, the charge rate on the charger; never a sum
            rows.extend(p.draw().map(|v| row("Draw", watts(v), of(v))));
            rows.extend(p.charge_rate().map(|v| row("Charging", watts(v), None)));
            rows.extend(m.avg_draw.filter(|_| p.discharging()).map(|v| row("Average", watts(v), of(v))));
            rows.extend(p.pkg_w.filter(|_| app.s.display.watts).map(|v| row("Processor", watts(v), of(v))));
            rows.extend(info.cycles.map(|c| row("Cycles", c.to_string(), None)));
            rows.extend(unplugged(app, p, m.t).map(|u| row("Unplugged", u, None)));
        }
        // a hole in the samples: what the ones on either side tell
        (None, Some(g)) => {
            rows.push(if g.asleep { row("Asleep", format::span(g.slept), None) } else { row("No data", format::span(g.t1 - g.t0), None) });
            rows.push(row("Before", percent(g.l0), None));
            rows.push(row("After", percent(g.l1), None));
            rows.extend(g.sleep_w.map(|v| row("Draw", format!("{} W", format::watts(v)), None)));
        }
        (None, None) => {}
    }
    let level = m.power.as_ref().map(|p| p.level);
    let full = info.full.map(|f| format!("{f:.1} Wh")).unwrap_or_default();
    let health = info.health().map(|h| format!("{} healthy", percent(h))).unwrap_or_default();
    let mut body = vec![caption(source(whole(full, &health, room), t), health, t).into_any_element()];
    body.extend(rows.into_iter().map(|r| r.draw(fmt, t, cx)));
    Load {
        share: level.unwrap_or(0.0) / 100.0,
        color,
        head: head(level.map(percent).unwrap_or_else(|| NONE.into()), "", "Battery", w, room, t),
        body,
        click: Some(Action::Battery),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_grids() {
        let g = |dies: &[usize], small| {
            let mut from = 0;
            let dies = dies
                .iter()
                .map(|n| {
                    from += n;
                    (from - n..from).collect()
                })
                .collect();
            let g = CoreGrid::plan(dies, small);
            (g.cols, g.rows, g.free())
        };
        assert_eq!(g(&[12, 12], false), (4, 6, 0), "the desktop of the mock");
        assert_eq!(g(&[8], true), (2, 4, 2), "its laptop");
        assert_eq!(g(&[16], false), (4, 4, 2));
        assert_eq!(g(&[8, 8], false), (4, 4, 2));
        assert_eq!(g(&[16], true), (3, 6, 0));
        assert_eq!(g(&[32], false), (6, 6, 0));
        assert_eq!(g(&[], false).2, 6, "before the first sample");
    }

    #[test]
    fn numbers() {
        assert_eq!((gb(6.71), gb(0.31), gb(0.02), gb(0.0), gb(125.6)), ("6.7G".into(), "0.3G".into(), "20M".into(), "0.0G".into(), "126G".into()));
        let g = (1u64 << 30) as f64;
        assert_eq!(of_size(412.0 * g, 930.0 * g), "412/930G");
        assert_eq!(of_size(2150.0 * g, 3686.0 * g), "2.1/3.6T");
        assert_eq!(of_size(0.09 * g, 0.5 * g), "92/512M");
        assert_eq!(of_size(1.2 * g, 4.0 * g), "1.2/4.0G");
        assert_eq!((net_rate(2.13), net_rate(0.012), net_rate(118.2)), (("2.1".into(), "MB/s"), ("12".into(), "KB/s"), ("118".into(), "MB/s")));
    }

    #[test]
    fn names_of_mounts() {
        let n = |d| mount_name(d, "/home/me");
        assert_eq!((n("/"), n("/home/me"), n("/home/me/media"), n("/home/mel")), ("/".into(), "~".into(), "~/media".into(), "/home/mel".into()));
        assert_eq!((n("/run/media/me/KINGSTON"), n("/mnt/archive"), n("/nix")), ("KINGSTON".into(), "archive".into(), "/nix".into()));
    }

    #[test]
    fn facts_that_fit() {
        let all = || vec![("programs 49.8".to_string(), 5), ("4.2 GHz".to_string(), 3), ("66 °C".to_string(), 1), ("load 12.2 15.2 15.9".to_string(), 2)];
        let left = |room| fit_facts(all(), room).into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(left(400.).len(), 4);
        assert_eq!(left(300.), ["4.2 GHz", "66 °C", "load 12.2 15.2 15.9"]);
        assert_eq!(left(200.), ["66 °C", "load 12.2 15.2 15.9"]);
        assert_eq!(left(60.), ["66 °C"]);
        assert!(left(10.).is_empty());
        assert_eq!((whole("of 31.3G".into(), "25.5G left", 130.), whole("of 31.3G".into(), "25.5G left", 110.)), ("of 31.3G".into(), "".into()));
    }

    #[test]
    fn tails() {
        let v = [1., 2., 3., 4., 5.];
        assert_eq!(tail(&v, 3, 3), [2., 3., 4.]);
        let t = tail(&v, 1, 4);
        assert!(t[0].is_nan() && t[1].is_nan());
        assert_eq!(t[2..], [1., 2.]);
    }
}
