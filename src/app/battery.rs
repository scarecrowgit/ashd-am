//! The battery view (`B`, or a click on the battery meter): usage per period (today,
//! yesterday, the last 7 days, since unplugged, since the last full charge) — screen time,
//! time awake with the screen off, asleep, on battery, on the charger, what was spent and
//! what went back in — then each suspend with its drain, the last discharges, where the draw
//! goes (RAPL) and the pack's health. Only measured numbers; what is unknown is left out, and
//! time without samples is shown as "no data", never as zero use.

use std::sync::Arc;

use gpui::{Context, Div, FontWeight, div, prelude::*, px, relative};

use super::kit::{self, label, mono, sans};
use super::{AmApp, Moment};
use crate::format;
use crate::power::{self, Report, Usage};
use crate::theme::theme;

/// The report, recomputed when new samples arrive (at most every 10 s of them).
fn report(app: &mut AmApp, now: f64) -> Arc<Report> {
    let Ok(h) = app.hist.read() else { return Arc::default() };
    let frames = h.power();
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

/// "53% of the pack", or "2.8 packs" past one.
fn pack_share(pct: f64) -> String {
    if pct <= 100.0 { format!("{pct:.0}% of the pack") } else { format!("{:.1} packs", pct / 100.0) }
}

fn dur_or_dash(s: f64) -> String {
    if s >= 30.0 { format::dur(s) } else { "—".into() }
}

/// One key / value line; `value` empty → the line is left out.
fn kv(k: &str, v: String, note: String, cx: &Context<AmApp>) -> Option<Div> {
    let t = theme(cx);
    (!v.is_empty()).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(18.))
            .child(sans(k.to_string(), 11.5, cx).text_color(t.fg_muted).w(px(84.)).flex_none())
            .child(mono(v, 11.5, cx).flex_none())
            .child(mono(note, 10.5, cx).text_color(t.fg_muted).overflow_hidden().text_ellipsis())
    })
}

/// The lines of one period (the "since unplugged" / "since full" columns).
fn period(title: String, sub: String, u: &Usage, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let pct_h = u.pct_per_hour();
    let mut col = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().flex().items_end().gap(px(8.)).mb(px(4.)).child(label(&title, cx)).child(mono(sub, 10., cx).text_color(t.fg_muted)));
    let rows = [
        kv("on battery", dur_or_dash(u.on_battery), String::new(), cx),
        kv("screen on", dur_or_dash(u.screen_on), u.screen_on_w().map(|w| format!("{} W avg on battery", format::watts(w))).unwrap_or_default(), cx),
        kv("screen off", if u.screen_off >= 30.0 { format::dur(u.screen_off) } else { String::new() }, "awake".into(), cx),
        kv(
            "asleep",
            if u.asleep >= 30.0 { format::dur(u.asleep) } else { String::new() },
            if u.asleep_batt >= 60.0 {
                format!("−{:.1}% {:.1} Wh{}", u.sleep_pct, u.sleep_wh, u.sleep_w().map(|w| format!(" {} W", format::watts(w))).unwrap_or_default())
            } else {
                String::new()
            },
            cx,
        ),
        kv(
            "used",
            if u.spent_wh > 0.05 { format!("{:.1} Wh", u.spent_wh) } else { String::new() },
            pack_share(u.spent_pct),
            cx,
        ),
        kv(
            "pace",
            pct_h.map(|p| format!("{p:.1} %/h")).unwrap_or_default(),
            pct_h.map(|p| format!("a full pack: ~{}", format::dur(100.0 / p * 3600.0))).unwrap_or_default(),
            cx,
        ),
        kv("on charger", if u.on_charger >= 30.0 { format::dur(u.on_charger) } else { String::new() }, String::new(), cx),
        kv(
            "charged",
            if u.charged_wh > 0.05 { format!("{:.1} Wh", u.charged_wh) } else { String::new() },
            if u.charged_pct <= 100.0 { format!("+{:.0}% of the pack", u.charged_pct) } else { format!("{:.1} packs", u.charged_pct / 100.0) },
            cx,
        ),
        kv("no data", if u.no_data >= 60.0 { format::dur(u.no_data) } else { String::new() }, "nothing was recording".into(), cx),
    ];
    col = col.children(rows.into_iter().flatten());
    col
}

/// The per-day table: one row per day with a composition bar of its 24 hours.
fn days(r: &Report, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let cols: [(&str, f32); 9] =
        [("day", 70.), ("", 0.), ("screen on", 74.), ("off", 58.), ("asleep", 62.), ("battery", 66.), ("used", 92.), ("sleep drain", 100.), ("charged · plug-ins", 124.)];
    let head = div().flex().items_center().gap(px(10.)).h(px(18.)).children(cols.iter().map(|(n, w)| {
        let d = mono(n.to_string(), 9.5, cx).text_color(t.fg_muted);
        if *w == 0.0 { d.flex_1().min_w(px(80.)) } else { d.w(px(*w)).flex_none().flex().justify_end() }
    }));
    let mut table = div().flex().flex_col().gap(px(3.)).child(head);
    for (k, u) in r.days.iter().enumerate() {
        let name = match k {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            _ => format::weekday_day(u.from),
        };
        let span = (u.to - u.from).max(1.0);
        let parts = [
            (u.screen_on / span, t.fg),
            (u.screen_off / span, t.fg_muted),
            (u.screen_unknown / span, t.fg_muted),
            (u.asleep / span, t.dim),
        ];
        // charger time as a thin line under the bar
        let chg = (u.on_charger / span) as f32;
        let bar = div()
            .flex_1()
            .min_w(px(80.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(kit::stacked(&parts.map(|(f, c)| (f as f32, c)), 7., cx))
            .child(div().h(px(2.)).w(relative(chg.clamp(0.0, 1.0))).bg(t.ok));
        let cell = |v: String, w: f32| mono(v, 11., cx).w(px(w)).flex_none().flex().justify_end();
        let has = u.any();
        let dash = |s: String| if has { s } else { String::new() };
        table = table.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(20.))
                .child(mono(name, 11., cx).w(px(70.)).flex_none().text_color(if has { t.fg } else { t.fg_muted }))
                .child(bar)
                .child(cell(dash(dur_or_dash(u.screen_on)), 74.))
                .child(cell(dash(dur_or_dash(u.screen_off)), 58.))
                .child(cell(dash(dur_or_dash(u.asleep)), 62.))
                .child(cell(dash(dur_or_dash(u.on_battery)), 66.))
                .child(cell(if u.spent_wh > 0.05 { format!("{:.1} Wh {:.0}%", u.spent_wh, u.spent_pct) } else { dash("—".into()) }, 92.))
                .child(cell(
                    match u.sleep_w() {
                        Some(w) => format!("{:.1}% · {} W", u.sleep_pct, format::watts(w)),
                        None if u.asleep_batt >= 60.0 => format!("{:.1}%", u.sleep_pct),
                        None => dash("—".into()),
                    },
                    100.,
                ))
                .child(cell(
                    if u.charged_wh > 0.05 || u.charge_sessions > 0 {
                        format!("{:.1} Wh · {}", u.charged_wh, u.charge_sessions)
                    } else {
                        dash("—".into())
                    },
                    124.,
                )),
        );
    }
    let legend = div()
        .flex()
        .gap(px(12.))
        .mt(px(4.))
        .font_family(t.font_mono.clone())
        .text_size(px(9.5))
        .text_color(t.fg_muted)
        .children([("screen on", t.fg), ("awake, screen off", t.fg_muted), ("asleep", t.dim), ("on charger", t.ok), ("no data", t.line)].map(|(n, c)| {
            div().flex().items_center().gap(px(4.)).child(kit::swatch(c, 7.)).child(n)
        }));
    table.child(legend)
}

pub fn view(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let r = report(app, m.now);
    let info = m.snap.as_ref().and_then(|s| s.battery.clone()).unwrap_or_default();
    let live = m.snap.as_ref().and_then(|s| s.power.clone());
    let rapl = m.snap.as_ref().and_then(|s| s.rapl);

    // ── now and the pack ──
    let tile = |k: &str, v: String, sub: String| {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_w(px(110.))
            .child(label(k, cx))
            .child(mono(v, 15., cx).font_weight(FontWeight::MEDIUM))
            .child(mono(sub, 10., cx).text_color(t.fg_muted))
    };
    let mut tiles = div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(10.));
    if let Some(p) = &live {
        let w = match (p.draw(), p.charge_rate()) {
            (Some(w), _) => format!("{} W draw", format::watts(w as f64)),
            (_, Some(w)) => format!("{} W into battery", format::watts(w as f64)),
            _ => String::new(),
        };
        tiles = tiles.child(tile("now", format!("{}%", p.level.round() as i32), [super::meters::state_word(p).to_string(), w].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")));
    }
    if let Some(hp) = info.health() {
        tiles = tiles.child(tile(
            "health",
            format!("{}%", hp.round() as i32),
            format!("holds {:.1} of {:.1} Wh when new", info.full.unwrap_or(0.0), info.design.unwrap_or(0.0)),
        ));
    } else if let Some(f) = info.full {
        tiles = tiles.child(tile("capacity", format!("{f:.1} Wh"), "when full".into()));
    }
    if let Some(c) = info.cycles {
        tiles = tiles.child(tile("cycles", c.to_string(), "charge cycles".into()));
    }
    if let Some(v) = info.volts {
        tiles = tiles.child(tile("voltage", format!("{v:.2} V"), String::new()));
    }
    if let Some(e) = info.energy {
        tiles = tiles.child(tile("energy", format!("{e:.1} Wh"), "in the pack now".into()));
    }

    // ── periods ──
    let mut periods = div().flex().gap(px(28.));
    if let Some((s, u)) = &r.since_unplug {
        let (title, sub) = match s.end {
            None => ("since unplugged", format!("{} ago", format::dur(r.now - s.start))),
            Some(e) => ("last time on battery", format!("{} → {}", format::clock(s.start, format::ClockFmt::DayHm), format::clock(e, format::ClockFmt::DayHm))),
        };
        let sub = if s.from_data_start { format!("{sub} · since the data begins") } else { sub };
        periods = periods.child(period(title.into(), sub, u, cx));
    }
    if let Some((tf, u)) = &r.since_full {
        periods = periods.child(period("since last full".into(), format!("{} · {} ago", format::clock(*tf, format::ClockFmt::DayHm), format::dur(r.now - tf)), u, cx));
    }
    periods = periods.child(period("last 7 days".into(), String::new(), &r.week, cx));

    // ── suspends, discharges ──
    let day_hm = |x: f64| format::clock(x, format::ClockFmt::DayHm);
    let hm = |x: f64| format::clock(x, format::ClockFmt::Hm);
    let sleeps: Vec<Div> = r
        .sleeps
        .iter()
        .take(6)
        .map(|s| {
            let drain = if s.on_battery {
                format!("−{:.1}% · {:.2} Wh{}", s.pct, s.wh, s.avg_w().map(|w| format!(" · {} W", format::watts(w))).unwrap_or_default())
            } else {
                "on the charger".into()
            };
            div()
                .flex()
                .gap(px(10.))
                .h(px(18.))
                .child(mono(format!("{} → {}", day_hm(s.t0), hm(s.t1)), 11., cx).w(px(130.)).flex_none())
                .child(mono(format::dur(s.asleep), 11., cx).w(px(64.)).flex_none().flex().justify_end())
                .child(mono(drain, 11., cx).text_color(t.fg_muted))
        })
        .collect();
    let stretches: Vec<Div> = r
        .discharges
        .iter()
        .take(4)
        .map(|s| {
            let mut note = format!("{:.1} Wh", s.wh);
            if s.asleep >= 60.0 {
                note.push_str(&format!(" · asleep {}", format::dur(s.asleep)));
            }
            if let Some(w) = s.awake_w() {
                note.push_str(&format!(" · {} W awake", format::watts(w)));
            }
            if s.no_data >= 60.0 {
                note.push_str(&format!(" · {} no data", format::dur(s.no_data)));
            }
            div()
                .flex()
                .gap(px(10.))
                .h(px(18.))
                .child(mono(format!("{} → {}", day_hm(s.t0), hm(s.t1)), 11., cx).w(px(130.)).flex_none())
                .child(mono(format!("{}% → {}%", s.from_level.round() as i32, s.to_level.round() as i32), 11., cx).w(px(84.)).flex_none())
                .child(mono(format::dur(s.t1 - s.t0), 11., cx).w(px(64.)).flex_none().flex().justify_end())
                .child(mono(note, 11., cx).text_color(t.fg_muted))
        })
        .collect();

    // ── where the draw goes (RAPL; only measured parts of one total) ──
    let mut rapl_rows: Vec<Div> = Vec::new();
    if let (Some(rp), Some(p)) = (rapl, &live) {
        let rest_chip = (rp.package - rp.cores - rp.gpu).max(0.0);
        let row = |k: &str, w: f32, note: &str| kv(k, format!("{} W", format::watts(w as f64)), note.to_string(), cx);
        rapl_rows.extend(row("CPU package", rp.package, "cores + iGPU + rest of the chip"));
        rapl_rows.extend(row("  cores", rp.cores, ""));
        rapl_rows.extend(row("  iGPU", rp.gpu, ""));
        rapl_rows.extend(row("  rest of chip", rest_chip, ""));
        match p.draw() {
            Some(d) => rapl_rows.extend(row("outside the chip", (d - rp.package).max(0.0), "screen, Wi-Fi, memory, SSD … = battery draw − package")),
            None => rapl_rows.extend(kv("whole machine", "unknown".into(), "on the charger only the CPU package is measured".into(), cx)),
        }
    }

    let section = |name: &str, note: String| {
        div()
            .flex()
            .items_end()
            .gap(px(10.))
            .mt(px(14.))
            .mb(px(6.))
            .pt(px(10.))
            .border_t_1()
            .border_color(t.line)
            .child(label(name, cx))
            .child(mono(note, 10., cx).text_color(t.fg_muted))
    };
    let from = r.data_from.map(|d| format!("data from {} {}", format::day_date(d), format::clock(d, format::ClockFmt::Hm))).unwrap_or_else(|| "no data yet".into());
    let mut body = div()
        .id("battery-body")
        .flex()
        .flex_col()
        .px(px(16.))
        .py(px(12.))
        .max_h(px(860.))
        .overflow_y_scroll()
        .child(tiles)
        .child(section("usage", from.clone()))
        .child(periods)
        .child(section("by day", "the bar is the day's 24 h".into()))
        .child(days(&r, cx));
    if !rapl_rows.is_empty() {
        let of = live.as_ref().and_then(|p| p.draw()).map(|d| format!("of {} W from the battery", format::watts(d as f64))).unwrap_or_default();
        body = body.child(section("where it goes", format!("RAPL, 5 s average {of}"))).children(rapl_rows);
    }
    if !sleeps.is_empty() {
        body = body.child(section("suspends", "drain while asleep, from the level and energy across each gap".into())).children(sleeps);
    }
    if !stretches.is_empty() {
        body = body.child(section("discharges", "unplug to plug-in, at least 10 %".into())).children(stretches);
    }
    body = body.child(
        sans(
            format!(
                "Times without samples are \"no data\", not idle. {from}. To keep counting while this window is closed, run `ashd-am --record-power` as a user service."
            ),
            10.5,
            cx,
        )
        .whitespace_normal()
        .text_color(t.fg_muted)
        .mt(px(14.)),
    );
    super::overlays::dialog("Battery", "B / Esc close", 1040., cx).child(body)
}
