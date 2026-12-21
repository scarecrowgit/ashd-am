//! History charts: event lane, cpu / memory / gpu / network / disk over the range with
//! the selected process overlaid in the accent colour, time ticks, the cursor, and the
//! scrubber. Hover previews a moment, click pins it. On a machine with a battery two more
//! rows: the charge level and the power (draw from the battery, or the charge rate), with
//! time on the charger tinted and holes in the samples (suspend, nothing recording) bridged
//! by a dashed line instead of an invented draw.

use gpui::{AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Window, canvas, div, prelude::*, px, relative};

use super::kit::mono;
use super::paint::{self, Plot};
use super::{AmApp, Moment};
use crate::format;
use crate::history::ProcSeries;
use crate::model::{BatStatus, EventKind};
use crate::power::{self, PowerSeries};
use crate::theme::{alpha, theme};

const LABEL_W: f32 = 132.;
const ROW_H: f32 = 42.;

struct Chart {
    title: &'static str,
    sub: String,
    total: Vec<f32>,
    max: f32,
    proc_: Option<Vec<f32>>,
    now: String,
    proc_now: String,
}

fn fmt_v(v: f32, unit: &str) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    match unit {
        "%" => {
            if v < 10.0 {
                format!("{v:.1}%")
            } else {
                format!("{}%", v.round() as i32)
            }
        }
        "G" => format::gib(v as f64),
        _ => format!("{} MB/s", format::rate(v as f64)),
    }
}

fn at(vals: &[f32], i: usize) -> f32 {
    vals.get(i).copied().unwrap_or(f32::NAN)
}

pub fn render(app: &mut AmApp, m: &Moment, _window: &mut Window, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let n = m.win.n;
    let idx = m.idx;
    let frac = m.frac();
    let s = &m.series;
    let ncpu = m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32;
    let sel = m.sel_row().cloned();
    let ps: Option<ProcSeries> = sel.as_ref().and_then(|r| {
        let key = if r.kind == crate::model::Kind::Thread { m.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.key).unwrap_or(0) } else { r.key };
        app.proc_series(&m.win, &[key]).get(&key).cloned()
    });
    let sel_name = sel.as_ref().map(|r| r.name.to_string()).unwrap_or_default();
    let ifaces = m.snap.as_ref().map(|s| s.ifaces.clone()).unwrap_or_default();
    let ifname = if ifaces.is_empty() { String::new() } else { ifaces[app.iface % ifaces.len()].name.clone() };
    let net_down: Vec<f32> = s.net_of(&ifname).map(|(d, _)| d.to_vec()).unwrap_or_else(|| vec![f32::NAN; n]);
    let f = &m.frame;
    let live = m.live;
    let pick = |series: &[f32], frame_v: f32| if live { frame_v } else { Some(at(series, idx)).filter(|v| v.is_finite()).unwrap_or(frame_v) };

    let mut charts = vec![
        Chart {
            title: "cpu",
            sub: "system %".into(),
            total: s.cpu.clone(),
            max: 100.0,
            proc_: ps.as_ref().map(|p| p.cpu.iter().map(|v| v / ncpu).collect()),
            now: fmt_v(pick(&s.cpu, f.cpu), "%"),
            proc_now: String::new(),
        },
        Chart {
            title: "memory",
            sub: format!("of {}", format::gib(f.mtot.max(1.0) as f64)),
            total: s.mem.clone(),
            max: f.mtot.max(paint::max_of(&s.mem, 1.0)),
            proc_: ps.as_ref().map(|p| p.mem.clone()),
            now: fmt_v(pick(&s.mem, f.mem), "G"),
            proc_now: String::new(),
        },
        Chart {
            title: "gpu",
            sub: "util %".into(),
            total: s.gpu.clone(),
            max: 100.0,
            proc_: ps.as_ref().map(|p| p.gpu.clone()),
            now: fmt_v(pick(&s.gpu, f.gpu.as_ref().map(|g| g.util).unwrap_or(f32::NAN)), "%"),
            proc_now: String::new(),
        },
        Chart {
            title: "network",
            sub: format!("{ifname} ↓"),
            max: paint::max_of(&net_down, 0.01) * 1.15,
            proc_: None,
            now: fmt_v(pick(&net_down, f.net_of(&ifname).map(|p| p.down).unwrap_or(f32::NAN)), "MB/s"),
            total: net_down.clone(),
            proc_now: String::new(),
        },
        Chart {
            title: "disk",
            sub: "read + write".into(),
            max: paint::max_of(&s.disk, 0.01) * 1.15,
            proc_: ps.as_ref().map(|p| p.disk.clone()),
            now: fmt_v(pick(&s.disk, f.dr + f.dw), "MB/s"),
            total: s.disk.clone(),
            proc_now: String::new(),
        },
    ];
    let units = ["%", "G", "%", "MB/s", "MB/s"];
    for (c, unit) in charts.iter_mut().zip(units) {
        let has = c.proc_.as_ref().is_some_and(|p| p.iter().any(|v| v.is_finite() && *v > 0.02));
        if !has {
            c.proc_ = None;
        }
        c.proc_now = match &c.proc_ {
            Some(p) => {
                let v = if live {
                    sel.as_ref()
                        .map(|r| match c.title {
                            "cpu" => r.cpu / ncpu,
                            "memory" => r.rss_kb as f32 / 1_048_576.0,
                            "gpu" => r.gpu,
                            "disk" => r.io_rate,
                            _ => f32::NAN,
                        })
                        .unwrap_or(f32::NAN)
                } else {
                    at(p, idx)
                };
                format!("{sel_name} {}", fmt_v(v, unit))
            }
            None => format!("{sel_name} —"),
        };
    }

    // ── labels column + chart column ──
    let mut labels = div().w(px(LABEL_W)).flex_none().flex().flex_col();
    let mut plots = div().id("plots").flex_1().min_w_0().flex().flex_col().relative().cursor_crosshair();
    for c in charts {
        labels = labels.child(
            div()
                .h(px(ROW_H + 1.))
                .border_t_1()
                .border_color(t.line)
                .pr(px(12.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_end()
                        .child(div().font_family(t.font_sans.clone()).font_weight(FontWeight::MEDIUM).text_size(px(12.)).child(c.title))
                        .child(mono(c.now.clone(), 12., cx).font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(6.))
                        .child(mono(c.sub.clone(), 9.5, cx).text_color(t.fg_muted).flex_none())
                        .child(mono(c.proc_now.clone(), 9.5, cx).text_color(t.accent).overflow_hidden().text_ellipsis()),
                ),
        );
        let (total, mx, pr) = (c.total, c.max, c.proc_);
        let (line, area, ctx, accent, fg) = (t.line, t.area, t.ctx, t.accent, t.fg);
        let label_y =
            pr.as_ref().and_then(|p| p.iter().rev().find(|v| v.is_finite()).copied()).map(|v| (4.0 + 34.0 - (v / mx).clamp(0.0, 1.0) * 34.0 - 4.0).max(9.0));
        plots = plots.child(
            div()
                .h(px(ROW_H + 1.))
                .border_t_1()
                .border_color(t.line)
                .relative()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |b, _, window, _| {
                            let plot = Plot { top: 4.0, height: 34.0 };
                            paint::hline(window, &b, 38.0, line, false);
                            paint::hline(window, &b, 21.0, alpha(line, 0.6), true);
                            paint::area(window, &b, &total, mx, plot, area);
                            paint::line(window, &b, &total, mx, plot, ctx, 1.5);
                            if let Some(p) = &pr {
                                paint::line(window, &b, p, mx, plot, accent, 1.8);
                            }
                            paint::vline(window, &b, frac, alpha(fg, 0.8));
                        },
                    )
                    .size_full(),
                )
                .when_some(label_y, |d, y| {
                    d.child(div().absolute().right(px(4.)).top(px(y - 9.0)).child(mono(sel_name.clone(), 9.5, cx).text_color(t.accent)))
                }),
        );
    }
    if app.s.boxes.bat
        && let Some(ps) = m.pseries.clone()
    {
        let (l, p) = battery_rows(m, &ps, cx);
        labels = labels.children(l);
        plots = plots.children(p);
    }
    let probe = app.chart_probe.clone();
    let mouse = app.s.display.mouse;
    plots = plots.child(paint::bounds_probe(probe.clone())).when(mouse, |d| {
        let p1 = probe.clone();
        let p2 = probe.clone();
        d.on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _, cx| {
            if let Some(f) = paint::frac_x(&p1, ev.position.x) {
                let w = app.window_now();
                let i = (f * (w.n - 1) as f32).round() as usize;
                let t = w.t_of(i);
                if app.hover != Some(t) {
                    app.hover = Some(t);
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
                    let w = app.window_now();
                    let i = (f * (w.n - 1) as f32).round() as usize;
                    app.cursor = if i >= w.n - 1 { None } else { Some(w.t_of(i)) };
                    app.hover = None;
                    cx.notify();
                }
            }),
        )
    });
    if let Some(b) = probe.get() {
        app.chart_w.set(f32::from(b.size.width));
    }
    let width = app.chart_w.get().max(100.0);

    // ── event lane ──
    let events = app
        .hist
        .read()
        .map(|h| {
            let mut ev = h.events_in(&m.win);
            if m.pseries.is_some() {
                // plug / unplug, 20 % / 10 %, each suspend with its drain, from the samples;
                // the generic resume mark gives way to the "slept …" one
                let derived = power::events(h.power(), m.win.start(), m.win.end + 1.0);
                ev.retain(|e| !(e.text == "resume from suspend" && derived.iter().any(|d| d.text.starts_with("slept") && (d.t - e.t).abs() < 60.0)));
                ev.extend(derived);
            }
            ev
        })
        .unwrap_or_default();
    let near = (n as f32 / 60.0).max(1.0);
    // three lanes of labels; what does not fit becomes a tick under them
    let mut lane_end = [-1e9f32; 3];
    let mut placed: Vec<(f32, usize, bool, String, gpui::Hsla, gpui::Hsla, f64)> = Vec::new();
    let mut evs: Vec<_> = events.iter().filter_map(|e| m.win.index(e.t).map(|i| (i, e))).collect();
    evs.sort_by_key(|(i, _)| *i);
    for (i, e) in evs {
        let fx = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };
        let x = fx * width;
        let flip = x > width - 190.0;
        let wpx = e.text.chars().count() as f32 * 6.2 + 18.0;
        let x0 = if flip { x - wpx } else { x };
        let lane = lane_end.iter().position(|end| x0 > end + 6.0);
        let (lane, text) = match lane {
            Some(l) => {
                lane_end[l] = x0 + wpx;
                (l, e.text.clone())
            }
            None => (2, String::new()),
        };
        let c = match e.kind {
            EventKind::Err => t.err,
            EventKind::Warn => t.warn,
            EventKind::Info => t.info,
            EventKind::Run => t.fg_muted,
        };
        let tc = if (i as f32 - idx as f32).abs() <= near { t.fg } else { t.fg_muted };
        placed.push((fx, lane, flip, text, c, tc, e.t));
    }
    let lane = div().relative().h(px(38.)).ml(px(LABEL_W)).children(placed.into_iter().enumerate().map(|(k, (fx, lane, flip, text, c, tc, et))| {
        if text.is_empty() {
            // no room for a label: a tick above the lanes, not a marker over other labels
            return div()
                .id(("event", k))
                .absolute()
                .top(px(-6.))
                .h(px(3.))
                .w(px(2.))
                .left(relative(fx))
                .bg(c)
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.cursor = Some(et);
                    app.hover = None;
                    cx.notify();
                }));
        }
        let mut b = div()
            .id(("event", k))
            .absolute()
            .top(px(lane as f32 * 13.0))
            .h(px(13.))
            .flex()
            .items_center()
            .gap(px(5.))
            .whitespace_nowrap()
            .font_family(t.font_mono.clone())
            .text_size(px(10.))
            .text_color(tc)
            .cursor_pointer();
        b = if flip {
            b.right(relative(1.0 - fx)).pr(px(6.)).border_r_1().border_color(c).child(text).child(div().size(px(5.)).bg(c))
        } else {
            b.left(relative(fx)).pl(px(6.)).border_l_1().border_color(c).child(div().size(px(5.)).bg(c)).child(text)
        };
        b.on_click(cx.listener(move |app, _, _, cx| {
            app.cursor = Some(et);
            app.hover = None;
            cx.notify();
        }))
    }));

    // ── ticks + cursor label ──
    let fmt = app.s.range.clock();
    let mut ticks = div().relative().h(px(18.)).ml(px(LABEL_W)).border_t_1().border_color(t.line);
    for j in 0..7 {
        let i = (j as f32 * (n - 1) as f32 / 6.0).round() as usize;
        let text = format::clock(m.win.t_of(i), fmt);
        let w = text.chars().count() as f32 * 5.8;
        let x = i as f32 / (n - 1).max(1) as f32 * width;
        let left = match j {
            0 => x,
            6 => x - w,
            _ => x - w / 2.0,
        };
        ticks = ticks.child(div().absolute().top(px(3.)).left(px(left)).child(mono(text, 9.5, cx).text_color(t.fg_muted)));
    }
    let cur_text = format::clock(m.t, fmt);
    let cw = cur_text.chars().count() as f32 * 6.0 + 12.0;
    let cl = (frac * width - cw / 2.0).clamp(0.0, (width - cw).max(0.0));
    ticks = ticks.child(
        div()
            .absolute()
            .top(px(-1.))
            .left(px(cl))
            .px(px(6.))
            .py(px(2.))
            .bg(t.fg)
            .text_color(t.bg)
            .child(mono(cur_text, 10., cx).font_weight(FontWeight::MEDIUM)),
    );

    // ── scrubber ──
    let sp = app.slider_probe.clone();
    let (sp1, sp2) = (sp.clone(), sp.clone());
    let scrub = move |app: &mut AmApp, x: gpui::Pixels, probe: &super::Probe| {
        if let Some(f) = paint::frac_x(probe, x) {
            let w = app.window_now();
            let i = (f * (w.n - 1) as f32).round() as usize;
            app.cursor = if i >= w.n - 1 { None } else { Some(w.t_of(i)) };
            app.hover = None;
        }
    };
    let (accent, line) = (t.accent, t.line);
    let slider = div()
        .id("scrubber")
        .h(px(20.))
        .ml(px(LABEL_W))
        .relative()
        .cursor_pointer()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let mid = f32::from(b.size.height) / 2.0;
                    paint::hline(window, &b, mid, line, false);
                    let x = b.origin.x + b.size.width * frac;
                    window.paint_quad(gpui::fill(
                        gpui::Bounds { origin: gpui::point(x - px(5.), b.origin.y + px(mid - 5.0)), size: gpui::size(px(10.), px(10.)) },
                        accent,
                    ));
                },
            )
            .size_full(),
        )
        .child(paint::bounds_probe(sp))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                scrub(app, ev.position.x, &sp1);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                scrub(app, ev.position.x, &sp2);
                cx.notify();
            }
        }));

    div()
        .relative()
        .pt(px(8.))
        .px(px(16.))
        .flex_none()
        .flex()
        .flex_col()
        .child(lane)
        .child(div().flex().child(labels).child(plots))
        .child(ticks)
        .child(slider)
        .into_any_element()
}

/// The battery's two rows: (label cells, plot cells).
fn battery_rows(m: &Moment, ps: &PowerSeries, cx: &mut Context<AmApp>) -> (Vec<gpui::Div>, Vec<gpui::Div>) {
    let t = theme(cx).clone();
    let (n, idx, frac, live) = (m.win.n, m.idx, m.frac(), m.live);
    let p = m.power.clone();
    let lvl_now = if live { p.as_ref().map(|p| p.level).unwrap_or(f32::NAN) } else { Some(at(&ps.level, idx)).filter(|v| v.is_finite()).or(p.as_ref().map(|p| p.level)).unwrap_or(f32::NAN) };
    let (draw_now, charge_now) = if live {
        (p.as_ref().and_then(|p| p.draw()).unwrap_or(f32::NAN), p.as_ref().and_then(|p| p.charge_rate()).unwrap_or(f32::NAN))
    } else {
        (at(&ps.draw, idx), at(&ps.charge, idx))
    };
    let state = if p.is_none() && m.pgap.is_some_and(|g| g.asleep) { Some("asleep") } else { None }.or(p.as_ref().map(|p| match p.status {
        BatStatus::Discharging => "on battery",
        BatStatus::Charging => "charging",
        _ if p.plugged() => "on charger",
        _ => "",
    }));
    let (w_now, w_what) = if draw_now.is_finite() {
        (format!("{} W", format::watts(draw_now as f64)), "draw")
    } else if charge_now.is_finite() {
        (format!("{} W", format::watts(charge_now as f64)), "charge in")
    } else {
        ("—".to_string(), "")
    };
    let cell = |title: &'static str, now: String, sub: String, right: String, right_c: gpui::Hsla| {
        div()
            .h(px(ROW_H + 1.))
            .border_t_1()
            .border_color(t.line)
            .pr(px(12.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_end()
                    .child(div().font_family(t.font_sans.clone()).font_weight(FontWeight::MEDIUM).text_size(px(12.)).child(title))
                    .child(mono(now, 12., cx).font_weight(FontWeight::MEDIUM)),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(6.))
                    .child(mono(sub, 9.5, cx).text_color(t.fg_muted).flex_none())
                    .child(mono(right, 9.5, cx).text_color(right_c).overflow_hidden().text_ellipsis()),
            )
    };
    let labels = vec![
        cell("battery", if lvl_now.is_finite() { format!("{}%", lvl_now.round() as i32) } else { "—".into() }, "level".into(), state.unwrap_or("").into(), t.fg_muted),
        cell("power", w_now, "draw · charge".into(), w_what.into(), if w_what == "draw" { t.fg_muted } else { t.ok }),
    ];

    // where a time sits on the chart (buckets are drawn at their end time)
    let t0 = m.win.t_of(0);
    let step = m.win.step;
    let fx = move |tt: f64| (((tt - t0) / step) / (n - 1).max(1) as f64) as f32;
    let plugged = ps.plugged.clone();
    let band = move |window: &mut gpui::Window, b: &gpui::Bounds<gpui::Pixels>, c: gpui::Hsla| {
        let w = f32::from(b.size.width);
        let cw = w / (n - 1).max(1) as f32;
        for (i, on) in plugged.iter().enumerate() {
            if *on {
                let x = (i as f32 / (n - 1).max(1) as f32 * w - cw / 2.0).max(0.0);
                window.paint_quad(gpui::fill(gpui::Bounds { origin: gpui::point(b.origin.x + px(x), b.origin.y), size: gpui::size(px(cw.min(w - x)), b.size.height) }, c));
            }
        }
    };
    // the level while on the charger, drawn over the battery line in the "ok" colour
    let on_charger: Vec<f32> =
        (0..n).map(|i| if ps.plugged[i] || ps.plugged.get(i + 1).copied().unwrap_or(false) { ps.level[i] } else { f32::NAN }).collect();
    let (line, area, ctx, fg, ok) = (t.line, t.area, t.ctx, t.fg, t.ok);
    let tint = alpha(ok, 0.10);
    let plot = Plot { top: 4.0, height: 34.0 };
    let (level, gaps, band1, band2) = (ps.level.clone(), ps.gaps.clone(), band.clone(), band);
    let level_row = div().h(px(ROW_H + 1.)).border_t_1().border_color(t.line).relative().child(
        canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                band1(window, &b, tint);
                paint::hline(window, &b, 38.0, line, false);
                paint::hline(window, &b, 21.0, alpha(line, 0.6), true);
                paint::area(window, &b, &level, 100.0, plot, area);
                paint::line(window, &b, &level, 100.0, plot, ctx, 1.5);
                paint::line(window, &b, &on_charger, 100.0, plot, ok, 1.8);
                for g in &gaps {
                    // the level drop across a hole stays visible, dashed
                    let y = |l: f32| plot.top + plot.height - (l / 100.0).clamp(0.0, 1.0) * plot.height;
                    paint::dashed(window, &b, (fx(g.t0), y(g.l0)), (fx(g.t1), y(g.l1)), ctx);
                }
                paint::vline(window, &b, frac, alpha(fg, 0.8));
            },
        )
        .size_full(),
    );
    let (draw, charge, gaps) = (ps.draw.clone(), ps.charge.clone(), ps.gaps.clone());
    let mx = paint::max_of(&draw, 1.0).max(paint::max_of(&charge, 1.0)) * 1.15;
    let mut sleep_labels: Vec<(f32, String)> = Vec::new();
    for g in &ps.gaps {
        let (a, b) = (fx(g.t0).max(0.0), fx(g.t1).min(1.0));
        if b - a > 0.08 {
            let text = match (g.asleep, g.sleep_w) {
                (true, Some(w)) => format!("asleep · {} W", format::watts(w)),
                (true, None) => "asleep".to_string(),
                _ => "no data".to_string(),
            };
            sleep_labels.push(((a + b) / 2.0, text));
        }
    }
    let power_row = div()
        .h(px(ROW_H + 1.))
        .border_t_1()
        .border_color(t.line)
        .relative()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    band2(window, &b, tint);
                    paint::hline(window, &b, 38.0, line, false);
                    paint::hline(window, &b, 21.0, alpha(line, 0.6), true);
                    paint::area(window, &b, &draw, mx, plot, area);
                    paint::line(window, &b, &draw, mx, plot, ctx, 1.5);
                    paint::line(window, &b, &charge, mx, plot, ok, 1.5);
                    for g in &gaps {
                        // across a suspend: the measured average drain, flat and dashed
                        if let Some(w) = g.sleep_w {
                            let y = plot.top + plot.height - ((w as f32) / mx).clamp(0.0, 1.0) * plot.height;
                            paint::dashed(window, &b, (fx(g.t0), y), (fx(g.t1), y), ctx);
                        }
                    }
                    paint::vline(window, &b, frac, alpha(fg, 0.8));
                },
            )
            .size_full(),
        )
        .children(sleep_labels.into_iter().map(|(f, text)| {
            div().absolute().top(px(6.)).left(relative(f)).child(mono(text, 9.5, cx).text_color(t.fg_muted).ml(px(-30.)))
        }));
    (labels, vec![level_row, power_row])
}
