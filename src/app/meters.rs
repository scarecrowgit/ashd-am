//! The meter boxes: cpu (per core), mem (+swap, disks), net (per interface), gpu, and on a
//! machine with a battery the battery. All show the moment under the cursor.

use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};

use super::kit::{self, bar, label, mono, stacked, swatch};
use super::paint;
use super::{AmApp, Moment};
use crate::format;
use crate::settings::CpuStyle;
use crate::theme::theme;

pub fn render(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let b = app.s.boxes;
    let line = theme(cx).line;
    let bat = b.bat && m.pseries.is_some();
    // a laptop without an amdgpu: the battery takes the empty gpu box's place
    let no_gpu = m.snap.as_ref().is_some_and(|s| s.machine.gpu.is_none());
    let gpu_box = b.gpu && !(bat && no_gpu);
    div()
        .flex()
        .flex_none()
        .gap(px(8.))
        .pt(px(10.))
        .px(px(14.))
        .pb(px(10.))
        .h(px(184.))
        .border_t_1()
        .border_b_1()
        .border_color(line)
        .when(b.cpu, |d| d.child(kit::grow(cpu(app, m, cx), 2.6)))
        .when(b.mem, |d| d.child(kit::grow(mem(m, cx), 1.45)))
        .when(b.net, |d| d.child(kit::grow(net(app, m, cx), 1.05)))
        .when(gpu_box, |d| d.child(kit::grow(gpu(m, cx), 0.95)))
        .when(bat, |d| d.child(kit::grow(battery(m, cx), 1.2)))
        .into_any_element()
}

fn head(name: &str, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    div().flex().items_center().gap(px(10.)).h(px(16.)).flex_none().child(label(name, cx).text_color(t.fg))
}

fn kv(k: &str, v: String, cx: &Context<AmApp>) -> Div {
    div().flex().justify_between().items_center().child(label(k, cx)).child(mono(v, 11., cx))
}

fn cpu(app: &AmApp, m: &Moment, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let o = &app.s.display;
    let f = &m.frame;
    let machine = m.snap.as_ref().map(|s| s.machine.clone());
    let model = machine
        .as_ref()
        .map(|mc| format!("{} · {}c/{}t", if mc.cpu_model.is_empty() { "cpu" } else { &mc.cpu_model }, mc.phys_cores, mc.ncpu))
        .unwrap_or_default();
    let (usr, sys, nic, irq) = (t.fg, t.fg_muted, t.ctx, t.dim);
    let style = app.s.cpu_style;
    let mut header = head("cpu", cx).child(mono(model, 10.5, cx).text_color(t.fg_muted)).child(kit::spacer());
    if o.detail && style == CpuStyle::Bar {
        header = header.child(div().flex().gap(px(8.)).font_family(t.font_mono.clone()).text_size(px(9.5)).text_color(t.fg_muted).children(
            [("usr", usr), ("sys", sys), ("nice", nic), ("irq", irq)].map(|(n, c)| div().flex().items_center().gap(px(4.)).child(swatch(c, 6.)).child(n)),
        ));
    }
    if o.freq
        && let Some(fq) = f.freq
    {
        header = header.child(mono(format!("{fq:.2} GHz"), 10.5, cx));
    }
    if o.temp
        && let Some(c) = f.ctemp
    {
        header = header.child(mono(format!("Tctl {}°C", c.round() as i32), 10.5, cx).text_color(t.fg_muted));
    }

    let uptime = m.snap.as_ref().map(|s| s.uptime - (m.now - m.t)).unwrap_or(0.0);
    let [procs, thr, kthr, run] = f.tasks;
    let left = div()
        .w(px(176.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(mono(format!("{}%", f.cpu.round() as i32), 22., cx).font_weight(FontWeight::MEDIUM))
                .child(mono("total", 10.5, cx).text_color(t.fg_muted).pb(px(3.))),
        )
        .child(div().flex().child(bar(f.cpu / 100.0, 5., t.fg, cx)))
        .child(kv("load avg", format!("{:.2}  {:.2}  {:.2}", f.load[0], f.load[1], f.load[2]), cx))
        .child(kv("uptime", format::uptime(uptime), cx))
        .child(
            div()
                .font_family(t.font_mono.clone())
                .text_size(px(10.5))
                .text_color(t.fg_muted)
                .child(format!("{procs} tasks · {thr} thr · {kthr} kthr · {} running", run.max(1))),
        );

    // per core: live splits, or the history total split like the aggregate
    let ncores = f.cores.len();
    let splits: Vec<(f32, f32, f32, f32, f32)> = (0..ncores)
        .map(|c| {
            let x = f.cores[c];
            if m.live
                && let Some(sp) = m.snap.as_ref().and_then(|s| s.cores.get(c))
            {
                return (x, sp.user, sp.system, sp.nice, sp.irq);
            }
            let tot = (f.usr + f.sys + f.nice + f.irq).max(1e-3);
            (x, x * f.usr / tot, x * f.sys / tot, x * f.nice / tot, x * f.irq / tot)
        })
        .collect();
    let rows = ncores.div_ceil(4);
    let frac = m.frac();
    let mut grid = div().flex().flex_col().gap(px(5.)).flex_1().min_w_0();
    for r in 0..rows {
        let mut row = div().flex().gap(px(16.));
        for col in 0..4 {
            let c = r * 4 + col;
            if c >= ncores {
                row = row.child(div().flex_1().min_w_0());
                continue;
            }
            let (x, u, s, n, i) = splits[c];
            let meter: AnyElement = match style {
                CpuStyle::Bar if o.detail => stacked(&[(u / 100.0, usr), (s / 100.0, sys), (n / 100.0, nic), (i / 100.0, irq)], 4., cx).into_any_element(),
                CpuStyle::Bar => bar(x / 100.0, 4., t.fg_muted, cx).into_any_element(),
                CpuStyle::Text => div().flex_1().into_any_element(),
                CpuStyle::Graph => {
                    let vals = m.series.cores.get(c).cloned().unwrap_or_default();
                    let mx = paint::max_of(&vals, 20.0);
                    div().flex_1().min_w_0().child(paint::sparkline(vals, mx, 14., t.fg, 1.2, Some((frac, theme::alpha(t.fg, 0.5))))).into_any_element()
                }
            };
            row = row.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .h(px(15.))
                    .child(mono(format!("{}", if o.from1 { c + 1 } else { c }), 10., cx).text_color(t.fg_muted).w(px(16.)).flex().justify_end())
                    .child(meter)
                    .child(mono(format!("{}%", x.round() as i32), 10.5, cx).w(px(32.)).flex().justify_end()),
            );
        }
        grid = grid.child(row);
    }

    kit::panel_box(cx).child(header).child(div().flex().gap(px(18.)).flex_1().min_h_0().child(left).child(grid))
}

use crate::theme;

fn mem(m: &Moment, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let f = &m.frame;
    let tot = f.mtot.max(0.001);
    let used_wo_shared = (f.mem - f.shm).max(0.0);
    let legend = |name: &str, c, v: f32| {
        div().flex().items_center().gap(px(5.)).child(swatch(c, 6.)).child(div().text_color(t.fg_muted).child(name.to_string())).child(format::gib(v as f64))
    };
    let swap_frac = if f.stot > 0.0 { f.swap / f.stot } else { 0.0 };
    let mut disks = div().flex().flex_col().gap(px(4.)).border_t_1().border_color(t.line).pt(px(6.)).overflow_hidden();
    if let Some(s) = &m.snap {
        for d in s.disks.iter().take(4) {
            let rw = if m.live { format!("r {} w {}", format::rate(d.r as f64), format::rate(d.w as f64)) } else { "r — w —".into() };
            disks = disks.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(15.))
                    .font_family(t.font_mono.clone())
                    .text_size(px(10.5))
                    .child(div().w(px(112.)).flex_none().overflow_hidden().text_ellipsis().whitespace_nowrap().child(d.dir.clone()))
                    .child(bar(d.used as f32 / d.size.max(1) as f32, 4., t.fg_muted, cx))
                    .child(div().w(px(74.)).flex_none().flex().justify_end().text_color(t.fg_muted).child(format!(
                        "{}/{}",
                        format::bytes(d.used as f64),
                        format::bytes(d.size as f64)
                    )))
                    .child(div().w(px(86.)).flex_none().flex().justify_end().whitespace_nowrap().child(rw)),
            );
        }
    }
    kit::panel_box(cx)
        .child(
            head("mem", cx)
                .child(kit::spacer())
                .child(mono(format!("{} / {}", format::gib(f.mem as f64), format::gib(f.mtot as f64)), 10.5, cx))
                .child(mono(format!("{}%", (f.mem / tot * 100.0).round() as i32), 10.5, cx).text_color(t.fg_muted)),
        )
        .child(div().flex().child(stacked(&[(used_wo_shared / tot, t.fg), (f.shm / tot, t.fg_muted), (f.buf / tot, t.ctx), (f.cache / tot, t.dim)], 8., cx)))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(12.))
                .font_family(t.font_mono.clone())
                .text_size(px(10.5))
                .child(legend("used", t.fg, f.mem))
                .child(legend("shared", t.fg_muted, f.shm))
                .child(legend("buffers", t.ctx, f.buf))
                .child(legend("cache", t.dim, f.cache))
                .child(div().flex().gap(px(4.)).child(div().text_color(t.fg_muted).child("avail")).child(format::gib(f.avail as f64))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(label("swap", cx).w(px(34.)))
                .child(bar(swap_frac, 4., if f.swap > 2.0 { t.warn } else { t.ctx }, cx))
                .child(mono(format!("{} / {}", format::gib(f.swap as f64), format::gib(f.stot as f64)), 10.5, cx).w(px(92.)).flex().justify_end()),
        )
        .child(disks)
}

fn net(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let ifaces = m.snap.as_ref().map(|s| s.ifaces.clone()).unwrap_or_default();
    if ifaces.is_empty() {
        return kit::panel_box(cx).child(head("net", cx)).child(mono("no interfaces", 10.5, cx).text_color(t.fg_muted));
    }
    let i = app.iface % ifaces.len();
    let ifc = &ifaces[i];
    let point = m.frame.net_of(&ifc.name).cloned().unwrap_or_default();
    let (down, up): (Vec<f32>, Vec<f32>) = m.series.net_of(&ifc.name).map(|(d, u)| (d.to_vec(), u.to_vec())).unwrap_or_default();
    let (pk_d, pk_u) = (paint::max_of(&down, 0.0), paint::max_of(&up, 0.0));
    let scale = if app.s.display.net_fixed { 125.0 } else { (pk_d.max(pk_u) * 1.1).max(0.01) };
    let frac = m.frac();
    let cursor = Some((frac, theme::alpha(t.fg, 0.45)));
    let row = |arrow: &str, v: f32, pk: f32, tot: f64| {
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(8.))
            .child(mono(arrow.to_string(), 11., cx).text_color(t.fg_muted).w(px(10.)))
            .child(mono(format!("{} MB/s", format::rate(v as f64)), 15., cx).font_weight(FontWeight::MEDIUM))
            .child(kit::spacer())
            .child(mono(format!("peak {} MB/s · {}", format::rate(pk as f64), format::bytes(tot)), 10., cx).text_color(t.fg_muted).pb(px(2.)))
    };
    kit::panel_box(cx)
        .child(
            head("net", cx)
                .child(kit::spacer())
                .child(div().id("if-prev").cursor_pointer().child(mono("‹ b", 11., cx).text_color(t.fg_muted)).on_click(cx.listener(|app, _, _, cx| {
                    app.iface = app.iface.wrapping_sub(1);
                    cx.notify();
                })))
                .child(mono(ifc.name.clone(), 11., cx).font_weight(FontWeight::MEDIUM))
                .child(div().id("if-next").cursor_pointer().child(mono("N ›", 11., cx).text_color(t.fg_muted)).on_click(cx.listener(|app, _, _, cx| {
                    app.iface = app.iface.wrapping_add(1);
                    cx.notify();
                }))),
        )
        .child(
            div().flex().flex_none().justify_between().font_family(t.font_mono.clone()).text_size(px(10.)).text_color(t.fg_muted).child(ifc.addr.clone()).child(format!(
                "{} · {}",
                ifc.link,
                if app.s.display.net_fixed { "scale 1 Gb/s" } else { "auto scale" }
            )),
        )
        // Six rows in a 172px strip: tighter gaps, and the charts take what the text leaves.
        .gap(px(4.))
        .child(row("↓", point.down, pk_d, point.rx_total))
        .child(paint::sparkline_fill(down, scale, 8., t.fg, 1.2, cursor))
        .child(row("↑", point.up, pk_u, point.tx_total))
        .child(paint::sparkline_fill(up, scale, 8., t.fg_muted, 1.2, cursor))
}

fn gpu(m: &Moment, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let name = m.snap.as_ref().and_then(|s| s.machine.gpu.clone());
    let Some(info) = name else {
        return kit::panel_box(cx).child(head("gpu", cx)).child(mono("no amdgpu found", 10.5, cx).text_color(t.fg_muted));
    };
    let g = m.frame.gpu.clone().unwrap_or_default();
    let meter_row = |k: &str, frac: f32, text: String| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(label(k, cx).w(px(40.)))
            .child(bar(frac, 4., t.fg_muted, cx))
            .child(mono(text, 10.5, cx).w(px(92.)).flex().justify_end())
    };
    kit::panel_box(cx)
        .child(head("gpu", cx).child(mono(format!("{} · {}", info.name, info.driver), 10.5, cx).text_color(t.fg_muted).overflow_hidden()))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(mono(format!("{}%", g.util.round() as i32), 22., cx).font_weight(FontWeight::MEDIUM))
                .child(mono("util", 10.5, cx).text_color(t.fg_muted).pb(px(3.)))
                .child(kit::spacer())
                .child(mono(format!("{}°C", g.temp.round() as i32), 11., cx).pb(px(3.))),
        )
        .child(div().flex().child(bar(g.util / 100.0, 5., t.fg, cx)))
        .child(meter_row("vram", if g.vram_total > 0.0 { g.vram_used / g.vram_total } else { 0.0 }, format!("{:.1} / {:.1}G", g.vram_used, g.vram_total)))
        .child(meter_row(
            "power",
            if g.power_cap > 0.0 { g.power / g.power_cap } else { 0.0 },
            format!("{} / {} W", g.power.round() as i32, g.power_cap.round() as i32),
        ))
        .child(
            div()
                .flex()
                .justify_between()
                .font_family(t.font_mono.clone())
                .text_size(px(10.5))
                .text_color(t.fg_muted)
                .child(div().flex().gap(px(4.)).child("sclk").child(div().text_color(t.fg).child(format!("{} MHz", g.sclk.round() as i32))))
                .child(div().flex().gap(px(4.)).child("fan").child(div().text_color(t.fg).child(format!("{} rpm", g.fan.round() as i32)))),
        )
}

/// Words for the battery's state at a sample.
pub fn state_word(p: &PowerFrame) -> &'static str {
    match p.status {
        BatStatus::Discharging => "on battery",
        BatStatus::Charging => "charging",
        BatStatus::Full => "on charger · full",
        BatStatus::Held => "on charger · not charging",
        BatStatus::Unknown if p.plugged() => "on charger",
        BatStatus::Unknown => "state unknown",
    }
}

/// Bar colour for a battery level: warn at 20 %, err at 10 % on battery; ok while charging.
pub fn level_color(p: &PowerFrame, t: &crate::theme::Theme) -> gpui::Hsla {
    match p.status {
        BatStatus::Charging => t.ok,
        BatStatus::Discharging if p.level <= 10.0 => t.err,
        BatStatus::Discharging if p.level <= 20.0 => t.warn,
        _ => t.fg,
    }
}

fn battery(m: &Moment, cx: &mut Context<AmApp>) -> gpui::Stateful<Div> {
    let t = theme(cx).clone();
    let info = m.snap.as_ref().and_then(|s| s.battery.clone()).unwrap_or_default();
    let mut header = head("battery", cx).child(mono(info.name.clone(), 10.5, cx).text_color(t.fg_muted)).child(kit::spacer());
    if let Some(h) = info.health() {
        header = header.child(mono(format!("health {}%", h.round() as i32), 10.5, cx).text_color(t.fg_muted));
    }
    let bx = kit::panel_box(cx).id("battery-box").cursor_pointer().on_click(cx.listener(|app, _, w, cx| app.apply(crate::keymap::Action::Battery, w, cx)));
    let Some(p) = m.power.clone() else {
        // in a hole: say what the samples either side tell
        let Some(g) = m.pgap else {
            return bx.child(header).child(mono("no battery sample at this moment", 10.5, cx).text_color(t.fg_muted));
        };
        let what = if g.asleep { format!("asleep {}", format::dur(g.slept)) } else { format!("no data for {}", format::dur(g.t1 - g.t0)) };
        let mut b = bx
            .child(header)
            .child(div().flex().items_end().gap(px(8.)).child(mono(what, 15., cx).font_weight(FontWeight::MEDIUM)))
            .child(mono(
                format!("{}% → {}%  ({} → {})", g.l0.round() as i32, g.l1.round() as i32, format::clock(g.t0, format::ClockFmt::Hm), format::clock(g.t1, format::ClockFmt::Hm)),
                10.5,
                cx,
            ));
        if let Some(w) = g.sleep_w {
            b = b.child(mono(format!("{} W average drain asleep", format::watts(w)), 10.5, cx).text_color(t.fg_muted));
        }
        return b;
    };
    let mono_row = |k: &str, v: String, rest: String| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .overflow_hidden()
            .child(label(k, cx).w(px(46.)))
            .child(mono(v, 11., cx).flex_none())
            .child(mono(rest, 10.5, cx).text_color(t.fg_muted).overflow_hidden().text_ellipsis())
    };
    // time left (or to full) at the 5-minute average, else at the reading
    let rate = match p.status {
        BatStatus::Discharging => m.avg_draw.or(p.watts),
        BatStatus::Charging => p.watts,
        _ => None,
    };
    let left = rate.and_then(|w| power::time_left(&p, w)).map(|s| match p.status {
        BatStatus::Charging => format!("full in {}", format::dur(s)),
        _ => format!("{} left", format::dur(s)),
    });
    let mut body = bx
        .child(header)
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(mono(format!("{}%", p.level.round() as i32), 22., cx).font_weight(FontWeight::MEDIUM).when(p.discharging() && p.level <= 20.0, |d| d.text_color(level_color(&p, &t))))
                .child(mono(state_word(&p), 10.5, cx).text_color(t.fg_muted).pb(px(3.)))
                .child(kit::spacer())
                .children(left.map(|l| mono(l, 11., cx).pb(px(3.)))),
        )
        .child(div().flex().child(bar(p.level / 100.0, 5., level_color(&p, &t), cx)));
    // watts: the machine's draw on battery, the charge rate on the charger; never a sum
    match (p.draw(), p.charge_rate()) {
        (Some(w), _) => {
            let avg = m.avg_draw.map(|a| format!("avg {} · 5 min", format::watts(a as f64))).unwrap_or_default();
            body = body.child(mono_row("draw", format!("{} W", format::watts(w as f64)), avg));
        }
        (_, Some(w)) => body = body.child(mono_row("charge", format!("{} W", format::watts(w as f64)), "into battery".into())),
        _ => {}
    }
    if let Some(pk) = p.pkg_w {
        // RAPL: a part of the draw on battery; on the charger the total is not measured
        let whose = if p.discharging() { "of it, CPU pkg" } else { "CPU package" };
        body = body.child(mono_row("cpu", format!("{} W", format::watts(pk as f64)), whose.into()));
    }
    body
}

use crate::model::{BatStatus, PowerFrame};
use crate::power;
