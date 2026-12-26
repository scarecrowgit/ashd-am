//! The battery view (key b) in the classic design. It is younger than the design: the words and
//! numbers are those of `super::super::battery`, the boxes, meters and tables the old ones.

use gpui::{AnyElement, Context, Div, FontWeight, Hsla, div, prelude::*, px};

use super::super::battery::{self as shared, Cell, LASTS, NONE, PERIOD_ROWS};
use super::super::{AmApp, Moment};
use super::kit::{self, bar, keycap, label, mono, stacked, swatch};
use super::top;
use crate::format::{self, ClockFmt};
use crate::keymap::Action;
use crate::power::{self, Report};
use crate::theme::theme;

const LISTED: usize = 4;

/// A box with its name and lines, as wide as `g` of the row.
fn boxed(name: &str, g: f32, cx: &Context<AmApp>) -> Div {
    kit::grow(kit::panel_box(cx), g).child(label(name, cx).text_color(theme(cx).fg))
}

fn text(s: impl Into<gpui::SharedString>, color: Hsla, cx: &Context<AmApp>) -> Div {
    mono(s, 10.5, cx).text_color(color)
}

/// A number at the right end of a column.
fn right(s: String, w: f32, color: Hsla, cx: &Context<AmApp>) -> Div {
    text(s, color, cx).w(px(w)).flex_none().flex().justify_end()
}

/// A line of a table.
fn line(cx: &Context<AmApp>) -> Div {
    div().h(px(22.)).flex().flex_none().items_center().gap(px(10.)).border_t_1().border_color(theme(cx).line)
}

fn lasts(r: &Report, full: Option<f64>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let when = |x: f64| if x >= r.days.first().map_or(0.0, |d| d.from) { shared::clock(x) } else { format::clock(x, ClockFmt::DayHm) };
    let mut cols: Vec<(String, [Cell; 9])> = Vec::new();
    if let Some((at, u)) = &r.since_full {
        cols.push((format!("since full · {}", when(*at)), shared::period(u, full)));
    } else if let Some((s, u)) = r.since_unplug.as_ref().filter(|(s, _)| s.end.is_none() && !s.from_data_start) {
        cols.push((format!("unplugged · {}", when(s.start)), shared::period(u, full)));
    }
    if let Some(d) = r.days.first() {
        cols.push(("today".into(), shared::period(&d.usage, full)));
    }
    cols.push(("7 days".into(), shared::period(&r.week, full)));
    let row = |name: String| line(cx).child(text(name, t.fg_muted, cx).w(px(128.)).flex_none());
    let shown = |i: usize, name: &str| name != LASTS || cols.iter().any(|c| c.1[i].0 != NONE);
    boxed("how long does it last", 1.5, cx).child(
        div()
            .child(row(String::new()).border_color(gpui::transparent_black()).children(cols.iter().map(|c| kit::grow(div(), 1.).min_w_0().child(label(&c.0, cx)))))
            .children(PERIOD_ROWS.iter().enumerate().filter(|(i, n)| shown(*i, n)).map(|(i, name)| {
                row(name.to_lowercase()).children(cols.iter().map(|c| {
                    let (a, b) = c.1[i].clone();
                    kit::grow(div(), 1.).min_w_0().flex().gap(px(8.)).child(text(a, t.fg, cx)).child(text(b, t.fg_muted, cx))
                }))
            })),
    )
}

/// Where the draw goes, as far as the chip's own meter tells.
fn goes(m: &Moment, draw: Option<f64>, cx: &Context<AmApp>) -> Option<Div> {
    let t = theme(cx).clone();
    let snap = m.snap.as_ref()?;
    let (total, whole, parts) = shared::shares(draw, snap.rapl.as_ref()?, snap.frame.cpu as f64, &t);
    let greys = [t.fg, t.fg_muted, t.ctx, t.dim];
    let frac = |w: f64| if total > 0.0 { (w / total) as f32 } else { 0.0 };
    let bars: Vec<(f32, Hsla)> = parts.iter().zip(greys).map(|(p, c)| (frac(p.watts), c)).collect();
    Some(
        boxed("where does it go", 1., cx)
            .child(text(format!("{} W {}", format::watts(total), if whole { "in all, over 5 s" } else { "for the chip, the rest is not measured" }), t.fg_muted, cx))
            .child(div().flex().child(stacked(&bars, 8., cx)))
            .child(div().children(parts.into_iter().zip(greys).map(|(p, c)| {
                line(cx)
                    .child(swatch(c, 6.))
                    .child(div().flex_1().min_w_0().overflow_hidden().flex().child(text(p.name.to_lowercase(), t.fg, cx)).child(text(p.note, t.fg_muted, cx)))
                    .child(right(format!("{:.0}%", frac(p.watts) * 100.0), 40., t.fg_muted, cx))
                    .child(right(format!("{} W", format::watts(p.watts)), 56., t.fg, cx))
            }))),
    )
}

fn days(r: &Report, full: Option<f64>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    // without an internal panel there is only "awake"
    let panel = r.week.screen_unknown <= r.week.screen_on + r.week.screen_off;
    let heads = [if panel { "screen on" } else { "awake" }, "asleep", "on battery", "used", "in sleep", "charged"];
    let row = |name: Div| line(cx).child(name.w(px(76.)).flex_none());
    let hours = [0, 6, 12, 18].map(|h| kit::grow(div(), 1.).child(label(&format!("{h:02}"), cx)));
    let mark = |c: Hsla, name: &str| div().flex().items_center().gap(px(5.)).child(swatch(c, 6.)).child(text(name.to_string(), t.fg_muted, cx));
    kit::panel_box(cx)
        .child(
            div().flex().gap(px(14.)).child(label("day by day", cx).text_color(t.fg)).child(kit::spacer()).children([
                mark(t.strong, if panel { "screen on" } else { "awake" }),
                mark(t.subtle, "awake, screen off"),
                mark(t.line_2, "asleep"),
                mark(t.fg_muted, "thin: on the charger"),
            ]),
        )
        .child(
            div()
                .child(row(div()).border_color(gpui::transparent_black()).child(div().flex_1().min_w_0().flex().children(hours)).children(heads.map(|h| div().w(px(84.)).flex_none().flex().justify_end().child(label(h, cx)))))
                .children(r.days.iter().enumerate().map(|(k, d)| {
                    let u = &d.usage;
                    let used = if full.is_none() && u.spent_pct >= 0.5 { format!("{:.0}%", u.spent_pct) } else { shared::wh(u.spent_wh) };
                    let cells = [
                        shared::hm_short(if panel { u.screen_on } else { u.screen_on + u.screen_unknown }),
                        shared::hm_short(u.asleep),
                        shared::hm_short(u.on_battery),
                        used,
                        if u.asleep_batt >= 60.0 { shared::drain(u.sleep_wh, u.sleep_pct, full) } else { NONE.into() },
                        shared::wh(u.charged_wh),
                    ];
                    let name = if k == 0 { "today" } else { shared::weekday(d.from) };
                    row(div().child(text(name.to_lowercase(), t.fg, cx)))
                        .child(div().flex_1().min_w_0().h(px(16.)).child(shared::hours(d, &t)))
                        .children(cells.into_iter().map(|c| right(c, 84., t.fg, cx)))
                })),
        )
}

/// A list of stretches: the day, from–to, what is known, what it cost.
fn list(name: &str, rows: Vec<[String; 4]>, cx: &Context<AmApp>) -> Option<Div> {
    let t = theme(cx).clone();
    (!rows.is_empty()).then(|| {
        boxed(name, 1., cx).child(div().children(rows.into_iter().map(|[day, span, what, cost]| {
            line(cx)
                .child(text(day.to_lowercase(), t.fg, cx).w(px(76.)).flex_none())
                .child(text(span, t.fg, cx).w(px(92.)).flex_none())
                .child(text(what, t.fg_muted, cx).flex_1().min_w_0().overflow_hidden())
                .child(right(cost, 64., t.fg, cx))
        })))
    })
}

fn span(from: f64, to: Option<f64>) -> String {
    format!("{}–{}", shared::clock(from), to.map_or("now".into(), shared::clock))
}

fn nights(r: &Report, full: Option<f64>) -> Vec<[String; 4]> {
    let row = |s: &power::Sleep| {
        let how = if s.plugged {
            " · on the charger".to_string()
        } else if !s.on_battery {
            " · charged meanwhile".into()
        } else {
            s.avg_w().filter(|w| *w >= 0.05).map(|w| format!(" · {} W", format::watts(w))).unwrap_or_default()
        };
        let cost = if s.on_battery { shared::drain(s.wh, s.pct, full) } else { NONE.into() };
        [shared::night_name(s.t0, s.t1, r.now), span(s.t0, Some(s.t1)), shared::hm(s.asleep) + &how, cost]
    };
    r.sleeps.iter().take(LISTED).map(row).collect()
}

fn runs(r: &Report) -> Vec<[String; 4]> {
    let row = |s: &power::Stretch| {
        let mut what = format!("{:.0}% to {:.0}%", s.from_level, s.to_level);
        if let Some(w) = s.awake_w() {
            what += &format!(" · {} W", format::watts(w));
        }
        if s.no_data >= 60.0 {
            what += &format!(" · {} not measured", shared::hm(s.no_data));
        }
        let cost = if s.wh >= 0.05 { shared::wh(s.wh) } else { format!("{:.0}%", s.drop()) };
        [shared::day_name(s.t0, r.now), span(s.t0, (!s.open).then_some(s.t1)), what, cost]
    };
    r.discharges.iter().take(LISTED).map(row).collect()
}

pub fn view(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let r = shared::report(app, m.now);
    let Some(snap) = m.snap.clone() else { return div().into_any_element() };
    let info = snap.battery.clone().unwrap_or_default();
    let p = snap.power.clone().unwrap_or_default();
    let full = info.full.map(f64::from).filter(|f| *f > 0.0).or(r.full);
    let avg = |s: f64| app.hist.read().ok()?.avg_draw(p.t, s);
    let (steady, draw) = if p.discharging() { (avg(300.0).or(p.watts), avg(5.0).or(p.watts)) } else { (p.watts, None) };
    // the last sample on record can be older than the plug
    let known = app.hist.read().is_ok_and(|h| h.power().iter().rev().find(|f| f.t <= m.now).is_some_and(|f| f.plugged() == p.plugged()));
    let (title, sentence) = shared::headline(&p, steady, r.plug_changed.filter(|_| known), m.now);

    let fact = |k: &'static str, v: Option<String>, note: Option<String>, meter: Option<f32>| {
        v.map(|v| {
            boxed(k, 1., cx)
                .child(div().flex().items_end().gap(px(8.)).child(mono(v, 22., cx).font_weight(FontWeight::MEDIUM)).children(note.map(|n| text(n, t.fg_muted, cx).pb(px(3.)))))
                .children(meter.map(|f| div().flex().child(bar(f, 5., t.fg, cx))))
        })
    };
    let facts = [
        fact("charge", Some(format!("{}%", p.level.round() as i32)), info.energy.zip(info.full).map(|(e, f)| format!("{e:.1} / {f:.1} Wh")), Some(p.level / 100.0)),
        fact("health", info.health().map(|h| format!("{}%", h.round() as i32)), info.design.map(|d| format!("{d:.1} Wh when it was new")), info.health().map(|h| h / 100.0)),
        fact("cycles", info.cycles.map(|c| c.to_string()), None, None),
        fact("voltage", info.volts.map(|v| format!("{v:.2} V")), None, None),
    ];
    let lists = [list("asleep", nights(&r, full), cx), list("from the charger to the charger", runs(&r), cx)];
    let foot = match r.week.data_from {
        Some(d) => format!("counted from {}, {} · hours without a sample are left out, never counted as idle", format::day_date(d), shared::clock(d)),
        None => "nothing is recorded yet · the numbers fill in while this window or the recorder runs".into(),
    };
    let row = || div().flex().flex_none().gap(px(8.));
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(top::title_bar(m, cx))
        .child(
            div()
                .h(px(48.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .border_b_1()
                .border_color(t.line)
                .child(top::icon_button("battery-back", "icons-ash/chevron_left.svg", cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))))
                .child(mono(title, 14., cx).font_weight(FontWeight::MEDIUM))
                .child(text(sentence, t.fg_muted, cx)),
        )
        .child(
            div()
                .id("battery-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&app.battery_scroll)
                .px(px(14.))
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(row().children(facts.into_iter().flatten()))
                .child(row().child(lasts(&r, full, cx)).children(goes(m, draw.map(f64::from), cx)))
                .child(days(&r, full, cx).flex_none())
                .child(row().children(lists.into_iter().flatten())),
        )
        .child(
            div()
                .h(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .border_t_1()
                .border_color(t.line)
                .child(text(foot, t.fg_muted, cx).flex_1().min_w_0().overflow_hidden())
                .child(keycap("b", cx))
                .child(text("back to the processes", t.fg_muted, cx)),
        )
        .into_any_element()
}
