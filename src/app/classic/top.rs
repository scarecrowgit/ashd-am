//! The classic design: title line and the time toolbar (range, step, clock, live/history, pause, interval,
//! box toggles, preset, setup, help).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, svg};

use super::super::{AmApp, Moment};
use super::kit::{self, mono};
use super::text;
use crate::format;
use crate::settings::{PRESETS, RangeKind};
use crate::model::Snapshot;
use crate::theme::theme;

pub fn title_bar(m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let (who, right) = match &m.snap {
        Some(s) => {
            let mc = &s.machine;
            (
                format!("{}@{}", me(s), mc.host),
                format!(" · {} threads · {} · up {}", mc.ncpu, format::gib(m.frame.mtot.max(s.frame.mtot) as f64), text::uptime(s.uptime)),
            )
        }
        None => ("…".into(), String::new()),
    };
    div()
        .h(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.))
        .border_b_1()
        .border_color(t.line)
        .font_family(t.font_mono.clone())
        .text_size(px(11.))
        .child(div().flex().child("tasks").child(div().text_color(t.fg_muted).child(" · htop / btop keys")))
        .child(div().text_color(t.fg_muted).child(format!("{who}{right}")))
        .into_any_element()
}

/// The name of the user it runs as.
fn me(s: &Snapshot) -> String {
    s.procs.iter().find(|r| r.uid == s.machine.me_uid).map(|r| r.user.to_string()).unwrap_or_else(|| s.machine.me_uid.to_string())
}

pub fn icon_button(id: &'static str, path: &'static str, cx: &Context<AmApp>) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx);
    let s2 = t.surface_2;
    div()
        .id(id)
        .size(px(30.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(t.line)
        .cursor_pointer()
        .hover(move |s| s.bg(s2))
        .child(svg().path(path).size(px(14.)).text_color(t.fg))
}

pub fn toolbar(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let range = app.s.range;
    let ranges = div().flex().gap(px(2.)).p(px(2.)).border_1().border_color(t.line).children(RangeKind::ALL.iter().map(|r| {
        let on = *r == range;
        let r = *r;
        div()
            .id(("range", r.index()))
            .h(px(26.))
            .px(px(11.))
            .flex()
            .items_center()
            .font_family(t.font_sans.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(12.))
            .cursor_pointer()
            .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
            .when(!on, |d| d.text_color(t.fg_muted))
            .child(r.label())
            .on_click(cx.listener(move |app, _, _, cx| app.set_range(r, cx)))
    }));

    let clock_fmt = range.clock();
    let cur_time = if clock_fmt == format::ClockFmt::DayHm {
        format::clock(m.t, clock_fmt)
    } else {
        format!("{} · {}", format::clock(m.t, clock_fmt), format::day_date(m.t))
    };
    let cur_ago = if m.live && !app.paused { format!("now · every {} ms", app.s.interval_ms) } else { text::ago(m.now - m.t) };
    let mode = if app.hover.is_some() {
        "preview"
    } else if app.paused && app.cursor.is_none() {
        "paused"
    } else if m.live {
        "live"
    } else {
        "history"
    };
    let (mode_c, mode_b) = match mode {
        "live" => (t.accent, t.accent),
        "paused" => (t.warn, t.line),
        _ => (t.fg, t.line),
    };
    let s2 = t.surface_2;

    let boxes = app.s.boxes;
    let box_list = [("cpu", "1", boxes.cpu), ("mem", "2", boxes.mem), ("net", "3", boxes.net), ("gpu", "4", boxes.gpu), ("history", "6", boxes.hist)];

    div()
        .h(px(48.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(14.))
        .border_b_1()
        .border_color(t.line)
        .child(ranges)
        .child(
            icon_button("prev", "icons-ash/chevron_left.svg", cx)
                .on_click(cx.listener(|app, _, window, cx| app.apply(crate::keymap::Action::Cursor(-1), window, cx))),
        )
        .child(
            icon_button("next", "icons-ash/chevron_right.svg", cx)
                .on_click(cx.listener(|app, _, window, cx| app.apply(crate::keymap::Action::Cursor(1), window, cx))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .min_w(px(186.))
                .child(mono(cur_time, 14., cx).font_weight(FontWeight::MEDIUM))
                .child(mono(cur_ago, 10., cx).text_color(t.fg_muted)),
        )
        .child(
            div()
                .id("mode")
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_1()
                .border_color(mode_b)
                .text_color(mode_c)
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .cursor_pointer()
                .hover(move |s| s.bg(s2))
                .child(div().size(px(6.)).rounded(px(3.)).bg(mode_c))
                .child(mode)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.go_live();
                    cx.notify();
                })),
        )
        .child(
            kit::tool_button("pause", Some("Z"), if app.paused { "resume" } else { "pause" }, t.line, t.fg, cx)
                .px(px(9.))
                .on_click(cx.listener(|app, _, window, cx| app.apply(crate::keymap::Action::Pause, window, cx))),
        )
        .child(
            div()
                .h(px(30.))
                .flex()
                .items_center()
                .border_1()
                .border_color(t.line)
                .child(
                    div()
                        .id("faster")
                        .w(px(26.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.fg_muted)
                        .cursor_pointer()
                        .child("−")
                        .on_click(cx.listener(|app, _, _, cx| app.set_interval(-1, cx))),
                )
                .child(mono(format!("{} ms", app.s.interval_ms), 11.5, cx).min_w(px(62.)).flex().justify_center())
                .child(
                    div()
                        .id("slower")
                        .w(px(26.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.fg_muted)
                        .cursor_pointer()
                        .child("+")
                        .on_click(cx.listener(|app, _, _, cx| app.set_interval(1, cx))),
                ),
        )
        .child(kit::spacer())
        .child(div().flex().gap(px(4.)).children(box_list.into_iter().enumerate().map(|(i, (name, key, on))| {
            kit::tool_button(("box", i), Some(key), name, if on { t.accent } else { t.line }, if on { t.fg } else { t.fg_muted }, cx).on_click(cx.listener(
                move |app, _, window, cx| {
                    let b =
                        [crate::keymap::Box_::Cpu, crate::keymap::Box_::Mem, crate::keymap::Box_::Net, crate::keymap::Box_::Gpu, crate::keymap::Box_::Hist][i];
                    app.apply(crate::keymap::Action::ToggleBox(b), window, cx)
                },
            ))
        })))
        .child(
            kit::tool_button("preset", None, format!("preset {} · {}", app.s.classic.preset + 1, PRESETS[app.s.classic.preset].0), t.line, t.fg_muted, cx)
                .px(px(9.))
                .on_click(cx.listener(|app, _, _, cx| app.next_preset(cx))),
        )
        .child(
            kit::tool_button("setup", Some("F2"), "setup", t.line, t.fg, cx)
                .on_click(cx.listener(|app, _, window, cx| app.apply(crate::keymap::Action::Setup, window, cx))),
        )
        .child(
            kit::tool_button("help", Some("F1"), "help", t.line, t.fg, cx)
                .on_click(cx.listener(|app, _, window, cx| app.apply(crate::keymap::Action::Help, window, cx))),
        )
        .into_any_element()
}
