//! The battery view (`b`): it takes the whole window. How long is left; the pack; how long it
//! lasts since the last full charge, today and over seven days; where the draw goes (RAPL);
//! what each day looked like hour by hour; the nights and the stretches between two chargers.
//! Only measured numbers: what is unknown is left out (or "—" where a table needs a cell),
//! and hours without samples stay empty, never idle.

use std::sync::Arc;

use gpui::{AnyElement, Context, Div, FontWeight, Hsla, canvas, div, fill, point, prelude::*, px, relative, size};

use super::kit::{self, mono, sans};
use super::{AmApp, Moment};
use crate::format::{self, ClockFmt};
use crate::keymap::Action;
use crate::model::{BatStatus, BatteryInfo, PowerFrame, Rapl};
use crate::power::{self, Day, Doing, Report, Usage};
use crate::strict;
use crate::theme::{Theme, theme};

/// The report, recomputed when new samples arrive (at most every 10 s of them).
pub(super) fn report(app: &mut AmApp, now: f64) -> Arc<Report> {
    let Ok(h) = app.hist.read() else { return Arc::default() };
    // a paused view ends at its moment
    let frames = h.power();
    let frames = &frames[..frames.partition_point(|f| f.t <= now)];
    let key = (frames.len(), frames.last().map(|f| f.t).unwrap_or(0.0));
    if let Some((k, r)) = &app.battery_report
        && *k == key
    {
        return r.clone();
    }
    let r = Arc::new(power::report(frames, now));
    drop(h);
    app.battery_report = Some((key, r.clone()));
    r
}

// ── words and numbers ─────────────────────────────────────────────────────

pub(super) const NONE: &str = "—";

/// `4 min`, `1 h 08 min`, `94 h 34 min`.
pub(super) fn hm(s: f64) -> String {
    match (s / 60.0).round() as u64 {
        0 => NONE.into(),
        m if m < 60 => format!("{m} min"),
        m => format!("{} h {:02} min", m / 60, m % 60),
    }
}

/// The same for a narrow column: `0 h 30`.
pub(super) fn hm_short(s: f64) -> String {
    match (s / 60.0).round() as u64 {
        0 => NONE.into(),
        m => format!("{} h {:02}", m / 60, m % 60),
    }
}

/// `4.8 Wh`, or a dash for nothing.
pub(super) fn wh(e: f64) -> String {
    if e >= 0.05 { format!("{e:.1} Wh") } else { NONE.into() }
}

/// What a suspend cost: `−2.1%` of the pack, from the energy where the pack's size is known
/// (the level only comes in whole percents).
pub(super) fn drain(e: f64, pct: f64, full: Option<f64>) -> String {
    match full.map_or(pct, |f| e / f * 100.0) {
        p if p < 0.05 => "0%".into(),
        p => format!("−{p:.1}%"),
    }
}

pub(super) fn weekday(t: f64) -> &'static str {
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][format::local(t).wday as usize % 7]
}

/// The day of `t` as seen from `now`: "Today", "Thursday", "17 Dec" from a week ago on.
pub(super) fn day_name(t: f64, now: f64) -> String {
    let today = format::local_midnight(now);
    if t >= today {
        "Today".into()
    } else if t >= format::local_midnight(today - 5.5 * 86400.0) {
        weekday(t).into()
    } else {
        format::start(t, now)
    }
}

/// "Last night" for the long sleep that ended today, else the day it began.
pub(super) fn night_name(t0: f64, t1: f64, now: f64) -> String {
    let today = format::local_midnight(now);
    if t1 >= today && t0 < today + 5.0 * 3600.0 && t1 - t0 >= 3.0 * 3600.0 { "Last night".into() } else { day_name(t0, now) }
}

pub(super) fn clock(t: f64) -> String {
    format::clock(t, ClockFmt::Hm)
}

/// "at 13:39" today, "on Tue 13:39" before.
fn at(t: f64, now: f64) -> String {
    if t >= format::local_midnight(now) { format!("at {}", clock(t)) } else { format!("on {}", format::clock(t, ClockFmt::DayHm)) }
}

/// The heading and the sentence after it. `rate` is the steady draw or charge rate the time
/// left is counted from.
pub(super) fn headline(p: &PowerFrame, rate: Option<f32>, plug_changed: Option<f64>, now: f64) -> (String, String) {
    let level = format!("{}%", p.level.round() as i32);
    let left = rate.and_then(|w| power::time_left(p, w)).filter(|s| *s >= 60.0).map(|s| hm((s / 60.0).floor() * 60.0));
    let watts = p.watts.map(|w| format::watts(w as f64));
    let out = !p.plugged();
    let (title, doing) = match p.status {
        BatStatus::Discharging => (left.map(|l| format!("{l} left")), watts.map(|w| format!("using {w} W"))),
        BatStatus::Charging => (left.map(|l| format!("Full in {l}")), watts.map(|w| format!("{w} W into the battery"))),
        BatStatus::Full => (Some("Full".into()), None),
        BatStatus::Held => (None, Some("not charging".into())),
        BatStatus::Unknown => (None, None),
    };
    let since = plug_changed.map(|t| format!("{} {}", if out { "unplugged" } else { "plugged in" }, at(t, now)));
    let since = since.or_else(|| Some(if out { "on battery" } else { "on the charger" }.into()));
    let parts = [title.is_some().then(|| level.clone()), doing, since];
    (title.unwrap_or(level), parts.into_iter().flatten().collect::<Vec<_>>().join(", "))
}

/// One share of the draw.
pub(super) struct Share {
    pub name: &'static str,
    pub note: String,
    pub watts: f64,
    pub color: Hsla,
}

/// The measured parts of a whole: of the machine's draw on battery, else (on the charger, or
/// when the two meters contradict each other) of the chip alone. (total W, whole machine?, parts)
pub(super) fn shares(draw: Option<f64>, r: &Rapl, cpu: f64, t: &Theme) -> (f64, bool, Vec<Share>) {
    let chip = r.package as f64;
    let draw = draw.filter(|d| *d >= chip);
    let rest = (chip - r.cores as f64 - r.gpu as f64).max(0.0);
    let share = |name, note: &str, watts, color| Share { name, note: note.into(), watts, color };
    let mut v = Vec::new();
    if let Some(d) = draw {
        v.push(share("Outside the chip", ", screen, Wi-Fi, memory, SSD", d - chip, t.prism[0]));
    }
    v.push(share("Cores", &format!(", {cpu:.0}% busy"), r.cores as f64, t.prism[1]));
    v.push(share("Graphics", ", inside the chip", r.gpu as f64, t.prism[2]));
    v.push(share("The rest of the chip", "", rest, t.prism[3]));
    (draw.unwrap_or(chip), draw.is_some(), v)
}

// ── pieces ────────────────────────────────────────────────────────────────

fn heading(text: &str, cx: &Context<AmApp>) -> Div {
    sans(text.to_string(), 18., cx).line_height(px(23.4)).font_weight(FontWeight::MEDIUM).text_color(theme(cx).strong)
}

fn small(text: impl Into<gpui::SharedString>, cx: &Context<AmApp>) -> Div {
    sans(text, 13., cx).line_height(px(19.)).text_color(theme(cx).subtle)
}

fn num(text: impl Into<gpui::SharedString>, cx: &Context<AmApp>) -> Div {
    mono(text, 12., cx).line_height(px(16.)).text_color(theme(cx).fg)
}

/// A number at the right end of a column `w` wide.
fn right(text: impl Into<gpui::SharedString>, w: f32, cx: &Context<AmApp>) -> Div {
    num(text, cx).w(px(w)).flex_none().flex().justify_end()
}

fn top(title: String, sentence: String, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div()
        .h(px(super::top::HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .pl(px(20.))
        .pr(px(16.))
        .child(
            kit::icon_button("battery-back", "icons/chevron_left.svg", 18., false, cx)
                .ml(px(-8.))
                .tooltip(|_, cx| kit::tooltip("Back to processes", cx))
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))),
        )
        .child(div().flex_none().whitespace_nowrap().text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(title))
        .child(div().flex_1().min_w_0().pt(px(6.)).child(kit::clipped(sentence, t.subtle).text_size(px(13.)).line_height(px(19.))))
}

struct Tile {
    grow: f32,
    value: String,
    name: &'static str,
    note: String,
    /// The white line under it, 0..1.
    line: Option<f64>,
}

fn tiles(info: &BatteryInfo, level: f32, draw: Option<f64>, rapl: Option<&Rapl>, app: &AmApp, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let narrow = app.widths.narrow;
    let mut v = Vec::new();
    let level = level as f64 / 100.0;
    let now = info.energy.map_or_else(|| format!("{:.0}%", level * 100.0), |e| format!("{e:.1} Wh"));
    v.push(Tile { grow: 1.3, value: now, name: "in it now", note: info.full.map(|f| format!("of {f:.1} when full")).unwrap_or_default(), line: Some(level) });
    if let (Some(h), Some(d)) = (info.health(), info.design) {
        v.push(Tile { grow: 1.2, value: format!("{h:.0}%"), name: "health", note: format!("{d:.1} Wh when it was new"), line: Some(h as f64 / 100.0) });
    }
    if let Some(c) = info.cycles {
        v.push(Tile { grow: 1.0, value: c.to_string(), name: if c == 1 { "cycle" } else { "cycles" }, note: String::new(), line: None });
    }
    if let Some(x) = info.volts {
        v.push(Tile { grow: 1.0, value: format!("{x:.2} V"), name: "voltage", note: String::new(), line: None });
    }
    if let Some(r) = rapl {
        let chip = r.package as f64;
        let of = draw.filter(|d| *d >= chip && *d > 0.0);
        let note = of.map_or_else(|| "all that is measured now".into(), |d| format!("of {} W in all", format::watts(d)));
        v.push(Tile { grow: 1.2, value: format!("{} W", format::watts(chip)), name: "the chip", note, line: of.map(|d| chip / d) });
    }
    div().flex().flex_none().border_t_1().border_b_1().border_color(t.line).children(v.into_iter().enumerate().map(|(i, c)| {
        let (value, unit) = (
            div().text_size(px(if narrow { 20. } else { 24. })).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(c.value),
            div().text_size(px(13.)).text_color(t.fg_muted).child(c.name),
        );
        let cell = div()
            .pt(px(10.))
            .pb(px(14.))
            .pl(px(if narrow { 14. } else { 20. }))
            .pr(px(if narrow { 10. } else { 16. }))
            .whitespace_nowrap()
            .map(|d| {
                if narrow {
                    d.child(value.line_height(px(24.))).child(unit.line_height(px(18.)))
                } else {
                    // on one baseline
                    d.child(div().h(px(30.)).line_height(px(30.)).flex().gap(px(7.)).child(value.pt(px(1.))).child(unit.pt(px(4.))))
                }
            })
            .child(div().h(px(19.)).child(kit::clipped(c.note, t.subtle).text_size(px(13.)).line_height(px(19.))))
            .children(c.line.map(|f| div().mt(px(9.)).flex().child(kit::bar(f as f32, 2., t.strong, cx))));
        // the padding is inside: on the cell itself it would count into the shares
        kit::grow(div(), c.grow).min_w_0().overflow_hidden().when(i > 0, |d| d.border_l_1().border_color(t.line)).child(cell)
    }))
}

/// A cell of the periods table: the value and a quiet second one.
pub(super) type Cell = (String, String);

pub(super) const PERIOD_ROWS: [&str; 9] = ["On battery, awake", "Screen on", "Screen off", "Asleep", "Used", LASTS, "On the charger", "Charged", "Not measured"];
/// An estimate: without one for any period its row is left out.
pub(super) const LASTS: &str = "A full pack lasts";

pub(super) fn period(u: &Usage, full: Option<f64>) -> [Cell; 9] {
    let one = |a: String| (a, String::new());
    // the pack in % per hour awake; from the level where the energy is unknown
    let pace = match (u.awake_w(), full) {
        (Some(w), Some(f)) => Some(w / f * 100.0),
        _ if u.awake_batt() >= 300.0 && u.spent_pct > u.sleep_pct => Some((u.spent_pct - u.sleep_pct) / (u.awake_batt() / 3600.0)),
        _ => None,
    };
    let used = full.map_or(u.spent_pct, |f| u.spent_wh / f * 100.0);
    let share = if used > 100.0 { format!("{:.1} packs", used / 100.0) } else { format!("{used:.0}%") };
    let awake = hm(u.awake_batt());
    let rate = if awake == NONE { String::new() } else { u.awake_w().map(|w| format!("{} W", format::watts(w))).unwrap_or_default() };
    [
        (awake, rate),
        one(hm(u.screen_on)),
        one(hm(u.screen_off)),
        (hm(u.asleep), if u.asleep_batt >= 60.0 { drain(u.sleep_wh, u.sleep_pct, full) } else { String::new() }),
        if u.spent_wh >= 0.05 {
            (wh(u.spent_wh), share)
        } else if full.is_none() && used >= 0.5 {
            one(share)
        } else {
            one(NONE.into())
        },
        pace.and_then(|p| Some((hm(power::pack_lasts(p)?), format!("{p:.1}%/h")))).unwrap_or_else(|| one(NONE.into())),
        one(hm(u.on_charger)),
        (
            wh(u.charged_wh),
            match u.charge_sessions {
                _ if u.charged_wh < 0.05 => String::new(),
                0 => String::new(),
                1 => "once".into(),
                n => format!("{n} times"),
            },
        ),
        one(hm(u.no_data)),
    ]
}

/// "How long does it last?"
fn lasts(r: &Report, full: Option<f64>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    // (title, share of the width, cells)
    let mut cols: Vec<(String, f32, [Cell; 9])> = Vec::new();
    let when = |x: f64| if x >= r.days.first().map_or(0.0, |d| d.from) { clock(x) } else { format::clock(x, ClockFmt::DayHm) };
    if let Some((at, u)) = &r.since_full {
        cols.push((format!("Since full, {}", when(*at)), 1.25, period(u, full)));
    } else if let Some((s, u)) = &r.since_unplug
        && s.end.is_none()
        && !s.from_data_start
    {
        // never full on record (a charge limit): from the last time it left the charger
        cols.push((format!("Unplugged, {}", when(s.start)), 1.25, period(u, full)));
    }
    if let Some(d) = r.days.first() {
        cols.push(("Today".into(), 1.15, period(&d.usage, full)));
    }
    cols.push(("Last 7 days".into(), 1.25, period(&r.week, full)));

    let row = |name: String| {
        div()
            .h(px(27.))
            .flex()
            .items_center()
            .gap(px(12.))
            .whitespace_nowrap()
            .child(kit::grow(div(), 1.1).min_w_0().text_size(px(13.)).text_color(t.fg_muted).child(name))
    };
    div()
        .child(heading("How long does it last?", cx).mb(px(6.)))
        .child(row(String::new()).children(
            cols.iter().map(|(n, g, _)| kit::grow(div(), *g).min_w_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(n.clone())),
        ))
        .children(PERIOD_ROWS.iter().enumerate().filter(|(i, name)| **name != LASTS || cols.iter().any(|c| c.2[*i].0 != NONE)).map(|(i, name)| {
            row(name.to_string()).border_t_1().border_color(t.line).children(cols.iter().map(|(_, g, c)| {
                let (a, b) = c[i].clone();
                kit::grow(div(), *g).min_w_0().flex().gap(px(8.)).child(num(a, cx)).child(num(b, cx).text_color(t.subtle))
            }))
        }))
}

/// "Where does it go?"
fn goes(draw: Option<f64>, r: &Rapl, cpu: f64, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let (total, whole, parts) = shares(draw, r, cpu, &t);
    let note = if whole { format!("{} W, over the last five seconds", format::watts(total)) } else { format!("{} W for the chip, the rest is not measured now", format::watts(total)) };
    let shown: Vec<&Share> = parts.iter().filter(|p| p.watts >= 0.05).collect();
    let n = shown.len();
    let split = div().h(px(6.)).flex().gap(px(3.)).children(shown.into_iter().enumerate().map(|(i, p)| {
        kit::grow(div(), p.watts as f32)
            .min_w(px(4.))
            .h_full()
            .bg(p.color)
            .rounded(strict::share_inner())
            .when(i == 0, |d| d.rounded_l(strict::share_end()))
            .when(i + 1 == n, |d| d.rounded_r(strict::share_end()))
    }));
    div().child(heading("Where does it go?", cx)).child(small(note, cx).mb(px(16.))).child(split).child(
        div().mt(px(8.)).children(parts.iter().enumerate().map(|(i, p)| {
            div()
                .min_h(px(40.))
                .flex()
                .items_center()
                .gap(px(14.))
                .when(i > 0, |d| d.border_t_1().border_color(t.line))
                .child(div().size(px(8.)).flex_none().rounded(px(4.)).bg(p.color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .child(div().flex_none().whitespace_nowrap().child(p.name))
                        .child(kit::clipped(p.note.clone(), t.subtle)),
                )
                .child(right(if total > 0.0 { format!("{:.0}%", p.watts / total * 100.0) } else { NONE.into() }, 44., cx).text_color(t.subtle))
                .child(right(format!("{} W", format::watts(p.watts)), 56., cx))
        })),
    )
}

/// The 24 hours of a day: 3 px of what the machine did, 1 px under it on the charger.
pub(super) fn hours(d: &Day, t: &Theme) -> impl IntoElement + use<> {
    let len = (d.to - d.from).max(1.0);
    let at = move |x: f64, from: f64| ((x - from) / len).clamp(0.0, 1.0) as f32;
    // the brief ones last, so that a minute awake still shows in a night
    let rank = |k: Doing| if k == Doing::Asleep { 0 } else { 1 };
    let mut marks: Vec<(u8, f32, f32, f32, f32, Hsla)> = d
        .segs
        .iter()
        .map(|s| {
            let color = match s.doing {
                Doing::ScreenOn => t.strong,
                Doing::ScreenOff | Doing::Awake => t.subtle,
                Doing::Asleep => t.line_2,
            };
            (rank(s.doing), at(s.t0, d.from), at(s.t1, d.from), 5., 3., color)
        })
        .chain(d.charger.iter().map(|c| (1, at(c.0, d.from), at(c.1, d.from), 11., 1., t.fg_muted)))
        .collect();
    marks.sort_by_key(|m| m.0);
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            // whole pixels of the screen, so that neighbours meet without a seam
            let scale = window.scale_factor();
            let snap = |f: f32| px((f32::from(b.size.width) * f * scale).round() / scale);
            for (_, x0, x1, y, h, color) in &marks {
                let (a, e) = (snap(*x0), snap(*x1));
                let w = (e - a).max(px(1.));
                window.paint_quad(fill(gpui::Bounds { origin: b.origin + point(a, px(*y)), size: size(w, px(*h)) }, *color));
            }
        },
    )
    .size_full()
}

/// "Day by day"
fn days(r: &Report, full: Option<f64>, narrow: bool, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    // without an internal panel there is only "awake"
    let panel = r.week.screen_unknown <= r.week.screen_on + r.week.screen_off;
    // (name, width, stays in a narrow window)
    let cols: Vec<(usize, &str, f32)> = [
        (if panel { "Screen on" } else { "Awake" }, 70., true),
        ("Off", 54., false),
        ("Asleep", 62., true),
        ("On battery", 74., false),
        ("Used", 66., true),
        ("In sleep", 60., false),
        ("Charged", 88., true),
    ]
    .into_iter()
    .enumerate()
    .filter(|(i, c)| (!narrow || c.2) && (panel || *i != 1))
    .map(|(i, c)| (i, c.0, c.1))
    .collect();
    let row = |name: Div| div().flex().items_center().gap(px(12.)).whitespace_nowrap().child(name.w(px(96.)).flex_none());
    let axis = [0, 6, 12, 18, 24].map(|h| {
        div().absolute().top_0().left(relative(h as f32 / 24.)).child(
            mono(format!("{h:02}"), 11., cx).line_height(px(16.)).text_color(t.subtle).w(px(30.)).ml(px(-15.)).flex().justify_center(),
        )
    });
    let head = row(heading("Day by day", cx))
        .h(px(24.))
        .child(div().relative().flex_1().min_w_0().h(px(16.)).mr(px(10.)).children(axis))
        .children(cols.iter().map(|(_, n, w)| small(n.to_string(), cx).w(px(*w)).flex_none().flex().justify_end()));
    let lines = r.days.iter().enumerate().map(|(k, d)| {
        let u = &d.usage;
        let cell = |i: usize| match i {
            0 => hm_short(if panel { u.screen_on } else { u.screen_on + u.screen_unknown }),
            1 => hm_short(u.screen_off),
            2 => hm_short(u.asleep),
            3 => hm_short(u.on_battery),
            4 if full.is_none() && u.spent_pct >= 0.5 => format!("{:.0}%", u.spent_pct),
            4 => wh(u.spent_wh),
            5 if u.asleep_batt >= 60.0 => drain(u.sleep_wh, u.sleep_pct, full),
            6 if u.charged_wh >= 0.05 && u.charge_sessions > 1 => format!("{}, {}", wh(u.charged_wh), u.charge_sessions),
            6 => wh(u.charged_wh),
            _ => NONE.into(),
        };
        let name = if k == 0 { "Today" } else { weekday(d.from) };
        row(div().text_size(px(13.)).text_color(t.fg).child(name))
            .h(px(30.))
            .border_t_1()
            .border_color(t.line)
            .child(div().flex_1().min_w_0().h(px(16.)).mr(px(10.)).child(hours(d, &t)))
            .children(cols.iter().map(|(i, _, w)| right(cell(*i), *w, cx)))
    });
    let mark = |color: Hsla, h: f32| div().w(px(22.)).h(px(h)).flex_none().bg(color);
    let mut legend = vec![(mark(t.strong, 3.), "Screen on"), (mark(t.subtle, 3.), "Awake, screen off")];
    if !panel {
        legend = vec![(mark(t.subtle, 3.), "Awake")];
    }
    legend.extend([(mark(t.line_2, 3.), "Asleep"), (mark(t.fg_muted, 1.), "On the charger")]);
    div().child(head).children(lines).child(
        div()
            .mt(px(10.))
            .flex()
            .flex_wrap()
            .gap_x(px(22.))
            .children(legend.into_iter().map(|(m, n)| div().h(px(20.)).flex().items_center().gap(px(8.)).child(m).child(small(n, cx))))
            .child(div().h(px(20.)).flex().items_center().child(small("Empty: nothing was measured", cx))),
    )
}

/// A line of the two lists: the day, from–to, what is known about it, what it cost.
fn session(day: String, from: f64, to: Option<f64>, detail: String, cost: String, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    div()
        .h(px(30.))
        .flex()
        .items_center()
        .gap(px(12.))
        .border_t_1()
        .border_color(t.line)
        .child(sans(day, 13., cx).w(px(84.)).flex_none())
        .child(num(format!("{}–{}", clock(from), to.map_or("now".into(), clock)), cx).text_color(t.fg).w(px(96.)).flex_none())
        .child(div().flex_1().min_w_0().child(kit::clipped(detail, t.subtle).text_size(px(13.)).line_height(px(19.))))
        .child(right(cost, 62., cx).text_color(t.strong))
}

/// How many nights and stretches are listed.
const LISTED: usize = 4;

fn nights(r: &Report, full: Option<f64>, cx: &Context<AmApp>) -> Vec<Div> {
    let line = |s: &power::Sleep| {
        let mut detail = hm(s.asleep);
        if s.plugged {
            detail += ", on the charger";
        } else if !s.on_battery {
            detail += ", charged meanwhile";
        } else if let Some(w) = s.avg_w().filter(|w| *w >= 0.05) {
            detail += &format!(", {} W", format::watts(w));
        }
        let cost = if s.on_battery { drain(s.wh, s.pct, full) } else { NONE.into() };
        session(night_name(s.t0, s.t1, r.now), s.t0, Some(s.t1), detail, cost, cx)
    };
    r.sleeps.iter().take(LISTED).map(line).collect()
}

fn runs(r: &Report, cx: &Context<AmApp>) -> Vec<Div> {
    let line = |s: &power::Stretch| {
        let mut detail = format!("{:.0}% to {:.0}%", s.from_level, s.to_level);
        if s.asleep >= 60.0 {
            detail += &format!(", asleep {}", hm(s.asleep));
        } else if let Some(w) = s.awake_w() {
            detail += &format!(", {} W", format::watts(w));
        }
        if s.no_data >= 60.0 {
            detail += &format!(", {} not measured", hm(s.no_data));
        }
        let cost = if s.wh >= 0.05 { wh(s.wh) } else { format!("{:.0}%", s.drop()) };
        session(day_name(s.t0, r.now), s.t0, (!s.open).then_some(s.t1), detail, cost, cx)
    };
    r.discharges.iter().take(LISTED).map(line).collect()
}

pub fn view(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let r = report(app, m.now);
    let Some(snap) = m.snap.clone() else { return div().into_any_element() };
    let info = snap.battery.clone().unwrap_or_default();
    let p = snap.power.clone().unwrap_or_default();
    let full = info.full.map(f64::from).filter(|f| *f > 0.0).or(r.full);
    // now, wherever the time cursor stands: the last five minutes for the time left (as
    // the loads count it), five seconds for the
    // shares (RAPL's own average)
    let avg = |s: f64| app.hist.read().ok()?.avg_draw(p.t, s);
    let (steady, draw) = if p.discharging() { (avg(300.0).or(p.watts), avg(5.0).or(p.watts)) } else { (p.watts, None) };
    let draw = draw.map(f64::from);

    // the last sample on record can be older than the plug
    let changed = r.plug_changed.filter(|_| app.hist.read().is_ok_and(|h| h.power().iter().rev().find(|f| f.t <= m.now).is_some_and(|f| f.plugged() == p.plugged())));
    let (title, sentence) = headline(&p, steady, changed, m.now);

    let (mid, narrow) = (app.widths.mid, app.widths.narrow);
    let tiles = tiles(&info, p.level, draw, snap.rapl.as_ref(), app, cx);
    // two columns, or one under the other
    let pair = |a: Option<Div>, b: Option<Div>, share: (f32, f32)| {
        let both = a.is_some() && b.is_some();
        let cell = |d: Div, g: f32| if mid { div().child(d) } else { kit::grow(div(), g).min_w_0().child(d) };
        div().flex().when(mid, |d| d.flex_col()).border_color(t.line).children(a.map(|d| cell(d, share.0))).children(b.map(|d| {
            let d = if both && !mid { d.pl(px(24.)) } else { d };
            cell(d, share.1).border_color(t.line).when(both, |c| if mid { c.border_t_1() } else { c.border_l_1() })
        }))
    };
    let part = |pt: f32, pb: f32| div().pt(px(pt)).pb(px(pb)).pl(px(20.)).pr(px(20.));
    let first = |d: Div| if mid { d } else { d.pr(px(28.)) };

    let use_ = pair(
        Some(first(part(16., 18.)).child(lasts(&r, full, cx))),
        snap.rapl.as_ref().map(|x| part(16., 18.).child(goes(draw, x, snap.frame.cpu as f64, cx))),
        (5., 4.),
    );
    let list = |name: &str, rows: Vec<Div>, cx: &Context<AmApp>| (!rows.is_empty()).then(|| part(14., 16.).child(heading(name, cx).mb(px(4.))).children(rows));
    let nights = list("Asleep", nights(&r, full, cx), cx).map(first);
    let runs = list("From the charger to the charger", runs(&r, cx), cx);
    let any = nights.is_some() || runs.is_some();

    let foot = match r.week.data_from {
        Some(d) => format!("Counted from {}, {}. Hours without a sample are left out, never counted as idle.", format::day_date(d), clock(d)),
        None => "Nothing is recorded yet. The numbers fill in while this window or the recorder runs.".into(),
    };
    let strong = t.strong;
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(top(title, sentence, cx))
        .child(tiles)
        .child(
            div()
                .id("battery-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&app.battery_scroll)
                .child(use_.border_b_1())
                .child(part(16., 12.).child(days(&r, full, narrow, cx)))
                .when(any, |d| d.child(pair(nights, runs, (1., 1.)).border_t_1())),
        )
        .child(
            div()
                .h(px(36.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(18.))
                .pl(px(24.))
                .pr(px(20.))
                .border_t_1()
                .border_color(t.line)
                .text_size(px(13.))
                .child(div().flex_1().min_w_0().child(kit::clipped(foot, t.subtle)))
                .child(
                    div()
                        .id("battery-close")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .whitespace_nowrap()
                        .text_color(t.subtle)
                        .hover(move |s| s.text_color(strong))
                        .cursor_pointer()
                        .child(kit::keycap("B", cx))
                        .child("Back to processes")
                        .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeName;

    #[test]
    fn times() {
        assert_eq!((hm(20.0), hm(240.0), hm(4080.0), hm(94.0 * 3600.0 + 34.0 * 60.0)), ("—".into(), "4 min".into(), "1 h 08 min".into(), "94 h 34 min".into()));
        assert_eq!((hm_short(0.0), hm_short(1800.0), hm_short(3599.0 * 6.2)), ("—".into(), "0 h 30".into(), "6 h 12".into()));
        assert_eq!((wh(0.04), wh(30.84)), ("—".into(), "30.8 Wh".into()));
    }

    #[test]
    fn names_of_days() {
        let now = format::local_midnight(1_797_510_801.0) + 15.0 * 3600.0;
        let h = |x: f64| now - 15.0 * 3600.0 + x * 3600.0;
        assert_eq!(day_name(h(1.0), now), "Today");
        assert_eq!(day_name(h(-1.0), now), weekday(h(-1.0)));
        assert_eq!(day_name(h(-200.0), now), format::start(h(-200.0), now));
        assert_eq!(night_name(h(1.2), h(9.4), now), "Last night");
        assert_eq!(night_name(h(-2.0), h(9.4), now), "Last night");
        assert_eq!(night_name(h(1.2), h(1.5), now), "Today");
        assert_eq!(night_name(h(-6.0), h(-4.0), now), weekday(h(-6.0)));
        // the oldest listed day must not carry the name of today's weekday
        assert_ne!(day_name(h(-160.0), now), weekday(now));
    }

    #[test]
    fn headlines() {
        let now = format::local_midnight(1_797_510_801.0) + 15.0 * 3600.0;
        let mut p = PowerFrame { level: 86.0, status: BatStatus::Discharging, watts: Some(6.2), energy: Some(35.2), full: Some(40.9), ac: Some(false), ..Default::default() };
        let out = now - 3660.0;
        assert_eq!(headline(&p, Some(6.2), Some(out), now), ("5 h 40 min left".into(), format!("86%, using 6.2 W, unplugged at {}", clock(out))));
        assert_eq!(headline(&p, None, None, now), ("86%".into(), "using 6.2 W, on battery".into()));
        (p.status, p.ac, p.watts) = (BatStatus::Charging, Some(true), Some(20.0));
        assert_eq!(headline(&p, Some(20.0), None, now), ("Full in 17 min".into(), "86%, 20 W into the battery, on the charger".into()));
        p.status = BatStatus::Held;
        assert_eq!(headline(&p, None, None, now), ("86%".into(), "not charging, on the charger".into()));
        p.status = BatStatus::Full;
        assert_eq!(headline(&p, None, None, now), ("Full".into(), "86%, on the charger".into()));
    }

    #[test]
    fn shares_add_up_to_what_is_measured() {
        let t = Theme::get(ThemeName::Lumen);
        let r = Rapl { t_ms: 0, package: 2.6, cores: 1.4, gpu: 0.7, psys: None };
        let (total, whole, v) = shares(Some(6.2), &r, 12.0, &t);
        assert!(whole && (total - 6.2).abs() < 1e-6 && (v.iter().map(|s| s.watts).sum::<f64>() - total).abs() < 1e-6);
        assert_eq!(v.iter().map(|s| format::watts(s.watts)).collect::<Vec<_>>(), ["3.6", "1.4", "0.7", "0.5"]);
        // on the charger, and when the battery reads less than the chip: the chip alone
        for draw in [None, Some(2.0)] {
            let (total, whole, v) = shares(draw, &r, 12.0, &t);
            assert!(!whole && (total - 2.6).abs() < 1e-6);
            assert_eq!(v.len(), 3);
        }
    }

    #[test]
    fn a_period_says_only_what_was_measured() {
        let u = Usage { on_battery: 4320.0, screen_on: 4080.0, screen_off: 240.0, spent_wh: 5.72, spent_pct: 14.0, covered: 4320.0, ..Default::default() };
        let c = period(&u, Some(40.9)).map(|(a, b)| format!("{a} {b}").trim().to_string());
        assert_eq!(c, ["1 h 12 min 4.8 W", "1 h 08 min", "4 min", "—", "5.7 Wh 14%", "8 h 35 min 11.7%/h", "—", "—", "—"]);
        assert!(period(&Usage::default(), Some(40.9)).iter().all(|(a, b)| a == "—" && b.is_empty()));
        // hours on battery and a gauge that hardly moved: no draw, no 3 502 hours
        let still = Usage { spent_wh: 0.02, spent_pct: 0.1, ..u.clone() };
        let c = period(&still, Some(40.9));
        assert_eq!((c[0].1.as_str(), &c[5]), ("", &("—".to_string(), String::new())));
        // the same from the level alone, where no energy is known
        let slow = Usage { on_battery: 36000.0, spent_wh: 0.0, spent_pct: 1.0, ..u };
        assert_eq!(period(&slow, None)[5].0, "—");
        assert_eq!((power::pack_lasts(0.0), power::pack_lasts(0.5), power::pack_lasts(1.0)), (None, None, Some(360_000.0)));
        assert_eq!((drain(0.01, 0.0, Some(40.9)), drain(0.86, 2.0, Some(40.9))), ("0%".into(), "−2.1%".into()));
    }
}
