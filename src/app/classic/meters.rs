//! The meter boxes of the classic design: cpu (per core), mem (+swap, disks), net (per
//! interface), gpu; the battery only when asked for (key 7).
//! All show the moment under the cursor.

use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};

use super::super::{AmApp, Moment};
use super::kit::{self, bar, label, mono, stacked, swatch};
use super::{paint, text};
use crate::format;
use crate::model::BatStatus;
use crate::settings::CpuStyle;
use crate::theme::{self, theme};

pub fn render(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let b = app.s.boxes;
    div()
        .flex()
        .flex_none()
        .gap(px(8.))
        .pt(px(10.))
        .px(px(14.))
        .h(px(172.))
        .when(b.cpu, |d| d.child(kit::grow(cpu(app, m, cx), 2.6)))
        .when(b.mem, |d| d.child(kit::grow(mem(app, m, cx), 1.45)))
        .when(b.net, |d| d.child(kit::grow(net(app, m, cx), 1.05)))
        .when(b.gpu, |d| d.child(kit::grow(gpu(app, m, cx), 0.95)))
        .when(b.bat && m.pseries.is_some(), |d| d.child(kit::grow(battery(m, cx), 0.95)))
        .into_any_element()
}

/// The value, or a dash at a moment nobody measured.
fn known(m: &Moment, v: String) -> String {
    if m.gone.is_some() { "—".into() } else { v }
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
        .map(|mc| format!("{} · {}c/{}t", if mc.cpu_model.is_empty() { "cpu" } else { &mc.cpu_model }, mc.first_threads.len(), mc.ncpu))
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
                .child(mono(known(m, format!("{}%", f.cpu.round() as i32)), 22., cx).font_weight(FontWeight::MEDIUM))
                .child(mono("total", 10.5, cx).text_color(t.fg_muted).pb(px(3.))),
        )
        .child(div().flex().child(bar(f.cpu / 100.0, 5., t.fg, cx)))
        .child(kv("load avg", known(m, format!("{:.2}  {:.2}  {:.2}", f.load[0], f.load[1], f.load[2])), cx))
        .child(kv("uptime", known(m, text::uptime(uptime)), cx))
        .child(
            div()
                .font_family(t.font_mono.clone())
                .text_size(px(10.5))
                .text_color(t.fg_muted)
                .child(known(m, format!("{procs} tasks · {thr} thr · {kthr} kthr · {} running", run.max(1)))),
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
                    .child(mono(known(m, format!("{}%", x.round() as i32)), 10.5, cx).w(px(32.)).flex().justify_end()),
            );
        }
        grid = grid.child(row);
    }

    kit::panel_box(cx).child(header).child(div().flex().gap(px(18.)).flex_1().min_h_0().child(left).child(grid))
}

fn mem(app: &AmApp, m: &Moment, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let f = &m.frame;
    let tot = f.mtot.max(0.001);
    let used_wo_shared = (f.mem - f.shm).max(0.0);
    let legend = |name: &str, c, v: f32| {
        div().flex().items_center().gap(px(5.)).child(swatch(c, 6.)).child(div().text_color(t.fg_muted).child(name.to_string())).child(known(m, format::gib(v as f64)))
    };
    let swap_frac = if f.stot > 0.0 { f.swap / f.stot } else { 0.0 };
    let mut disks = div().flex().flex_col().gap(px(4.)).border_t_1().border_color(t.line).pt(px(6.)).overflow_hidden();
    if let Some(s) = m.snap.as_ref().filter(|_| app.s.boxes.disk) {
        for d in s.disks.iter().take(4) {
            let rw = if m.live { format!("r {} w {}", text::rate(d.r as f64), text::rate(d.w as f64)) } else { "r — w —".into() };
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
                .child(mono(known(m, format!("{} / {}", format::gib(f.mem as f64), format::gib(f.mtot as f64))), 10.5, cx))
                .child(mono(known(m, format!("{}%", (f.mem / tot * 100.0).round() as i32)), 10.5, cx).text_color(t.fg_muted)),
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
                .child(div().flex().gap(px(4.)).child(div().text_color(t.fg_muted).child("avail")).child(known(m, format::gib(f.avail as f64)))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(label("swap", cx).w(px(34.)))
                .child(bar(swap_frac, 4., if f.swap > 2.0 { t.warn } else { t.ctx }, cx))
                .child(mono(known(m, format!("{} / {}", format::gib(f.swap as f64), format::gib(f.stot as f64))), 10.5, cx).w(px(92.)).flex().justify_end()),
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
            .child(mono(known(m, format!("{} MB/s", text::rate(v as f64))), 15., cx).font_weight(FontWeight::MEDIUM))
            .child(kit::spacer())
            .child(mono(format!("peak {} MB/s · {}", text::rate(pk as f64), known(m, format::bytes(tot))), 10., cx).text_color(t.fg_muted).pb(px(2.)))
    };
    kit::panel_box(cx)
        .child(
            head("net", cx)
                .child(kit::spacer())
                .child(div().id("if-prev").cursor_pointer().child(mono("‹", 11., cx).text_color(t.fg_muted)).on_click(cx.listener(|app, _, _, cx| {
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
                text::link(&ifc.link),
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

fn gpu(app: &AmApp, m: &Moment, cx: &Context<AmApp>) -> Div {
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
    let pct = |v: f32| known(m, format!("{}%", v.round() as i32));
    let small = |k: &'static str, v: String| div().flex().gap(px(4.)).child(k).child(div().text_color(t.fg).child(known(m, v)));
    let last = div().flex().justify_between().font_family(t.font_mono.clone()).text_size(px(10.5)).text_color(t.fg_muted);
    let sclk = small("sclk", format!("{} MHz", g.sclk.round() as i32));
    let frac = |v: f32, of: f32| if of > 0.0 { v / of } else { 0.0 };
    // a card inside the processor has no memory, power or fan of its own to read
    let own = !info.integrated;
    kit::panel_box(cx)
        .child(head("gpu", cx).child(mono(format!("{} · {}", info.name, info.driver), 10.5, cx).text_color(t.fg_muted).overflow_hidden()))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(mono(pct(g.util), 22., cx).font_weight(FontWeight::MEDIUM))
                .child(mono("util", 10.5, cx).text_color(t.fg_muted).pb(px(3.)))
                .child(kit::spacer())
                .when(own, |d| d.child(mono(known(m, format!("{}°C", g.temp.round() as i32)), 11., cx).pb(px(3.)))),
        )
        .child(div().flex().child(bar(g.util / 100.0, 5., t.fg, cx)))
        .when(own, |d| {
            d.child(meter_row("vram", frac(g.vram_used, g.vram_total), known(m, format!("{:.1} / {:.1}G", g.vram_used, g.vram_total))))
                .when(app.s.display.watts, |d| {
                    d.child(meter_row("power", frac(g.power, g.power_cap), known(m, format!("{} / {} W", g.power.round() as i32, g.power_cap.round() as i32))))
                })
                .child(last.child(sclk).child(small("fan", format!("{} rpm", g.fan.round() as i32))))
        })
        .when(!own, |d| {
            let max = info.clock_max;
            d.child(meter_row("video", g.video.unwrap_or(0.0) / 100.0, pct(g.video.unwrap_or(0.0))))
                .child(meter_row("sclk", frac(g.sclk, max), known(m, format!("{} / {} MHz", g.sclk.round() as i32, max.round() as i32))))
        })
}

/// The battery in the manner of the others.
fn battery(m: &Moment, cx: &Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let info = m.snap.as_ref().and_then(|s| s.battery.clone()).unwrap_or_default();
    let Some(p) = m.power.as_ref() else {
        return kit::panel_box(cx).child(head("battery", cx)).child(mono("not measured", 10.5, cx).text_color(t.fg_muted));
    };
    let doing = match p.status {
        BatStatus::Charging => "charging",
        BatStatus::Discharging => "on battery",
        BatStatus::Full => "full",
        BatStatus::Held => "not charging",
        BatStatus::Unknown => "",
    };
    let left = p.discharging().then(|| m.avg_draw.or(p.watts)).flatten().and_then(|w| crate::power::time_left(p, w)).map(format::dur);
    let watts = p.watts.map(|w| format!("{} W", format::watts(w as f64)));
    let row = |k: &str, v: Option<String>| kv(k, v.unwrap_or_else(|| "—".into()), cx);
    kit::panel_box(cx)
        .child(head("battery", cx).child(kit::spacer()).child(mono(doing, 10.5, cx).text_color(t.fg_muted)))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(mono(format!("{}%", p.level.round() as i32), 22., cx).font_weight(FontWeight::MEDIUM))
                .child(kit::spacer())
                .children(left.map(|l| mono(format!("{l} left"), 11., cx).pb(px(3.)))),
        )
        .child(div().flex().child(bar(p.level / 100.0, 5., if p.discharging() && p.level < 15.0 { t.warn } else { t.fg }, cx)))
        .child(row(if p.plugged() { "into it" } else { "draw" }, watts))
        .child(row("energy", p.energy.zip(p.full).map(|(e, f)| format!("{e:.1} / {f:.1} Wh"))))
        .child(row("health", info.health().map(|h| format!("{}%", h.round() as i32))))
}
