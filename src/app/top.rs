//! The top line: the moment on screen as a heading and a sentence, then range, time steps,
//! interval, parts, layout, setup and keys. It drops controls as the window narrows.

use gpui::{AnyElement, Context, FontWeight, Hsla, Window, div, prelude::*, px};

use super::charts::text_w;
use super::kit;
use super::{AmApp, Moment};
use crate::format::{self, ClockFmt};
use crate::keymap::{Action, Box_, Modal};
use crate::settings::{LAYOUTS, RangeKind};
use crate::theme::{Theme, theme};

pub const HEIGHT: f32 = 56.;

/// One part of the window: its key, name, colour, whether it is shown.
pub(super) struct Part {
    pub key: &'static str,
    pub name: &'static str,
    pub color: Hsla,
    pub on: bool,
    pub part: Box_,
}

pub(super) fn parts(app: &AmApp, t: &Theme) -> Vec<Part> {
    let b = app.s.boxes;
    let p = |key, name, color, on, part| Part { key, name, color, on, part };
    let mut v = vec![
        p("1", "Processor", t.prism[0], b.cpu, Box_::Cpu),
        p("2", "Memory", t.prism[1], b.mem, Box_::Mem),
        p("3", "Network", t.prism[2], b.net, Box_::Net),
        p("4", "Graphics", t.prism[3], b.gpu, Box_::Gpu),
        p("5", "Disks", t.prism[4], b.disk, Box_::Disk),
        p("6", "History", t.fg, b.hist, Box_::Hist),
    ];
    if app.has_battery() {
        v.push(p("7", "Battery", t.fg, b.bat, Box_::Bat));
    }
    v
}

/// "Now", or the moment under the cursor.
fn title(app: &AmApp, m: &Moment) -> String {
    match (m.live, app.paused) {
        (true, false) => "Now".into(),
        (true, true) => format::clock(m.t, ClockFmt::Hms),
        _ => format::clock(m.t, app.s.range.clock()),
    }
}

/// The sentence after the heading, and shorter ones for when it does not fit.
fn sentence(app: &AmApp, m: &Moment) -> Vec<gpui::SharedString> {
    if !m.live {
        return app.past_sentence(m).into_iter().map(Into::into).collect();
    }
    if app.paused {
        return vec!["Paused, the numbers stand still".into(), "Paused".into()];
    }
    let Some(s) = &m.snap else { return Vec::new() };
    let when = format!("{}, {}", format::day_date(m.t), format::clock(m.t, ClockFmt::Hm));
    let up = format::span(s.uptime);
    vec![format!("{when}, {} up {up}", s.machine.host).into(), format!("{when}, up {up}").into(), when.into()]
}

pub fn render(app: &AmApp, m: &Moment, window: &Window, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let w = app.widths;
    let act = |a: Action| cx.listener(move |app: &mut AmApp, _: &gpui::ClickEvent, window, cx| app.apply(a.clone(), window, cx));

    let ranges = kit::seg(cx).children(RangeKind::ALL.map(|r| {
        kit::seg_button(("range", r.index()), r.label(), r == app.s.range, cx).on_click(cx.listener(move |app, _, _, cx| app.set_range(r, cx)))
    }));
    let time = kit::seg(cx)
        .child(kit::seg_icon("prev", "icons/chevron_left.svg", false, cx).on_click(act(Action::Cursor(-1))))
        .child(kit::seg_icon("next", "icons/chevron_right.svg", false, cx).on_click(act(Action::Cursor(1))))
        .child(kit::seg_icon("pause", "icons/pause.svg", app.paused, cx).on_click(act(Action::Pause)));
    let every = kit::seg(cx)
        .child(kit::seg_icon("faster", "icons/minus.svg", false, cx).on_click(cx.listener(|app, _, _, cx| app.set_interval(-1, cx))))
        .child(kit::mono(format::interval(app.s.interval_ms), 12., cx).min_w(px(46.)).flex().justify_center().text_color(t.fg))
        .child(kit::seg_icon("slower", "icons/plus.svg", false, cx).on_click(cx.listener(|app, _, _, cx| app.set_interval(1, cx))));
    let parts = kit::seg(cx).children(parts(app, &t).into_iter().enumerate().map(|(i, p)| {
        let name = p.name;
        kit::part_button(("part", i), p.key, p.color, p.on, cx)
            .tooltip(move |_, cx| kit::tooltip(name, cx))
            .on_click(act(Action::ToggleBox(p.part)))
    }));

    let open = app.modal == Some(Modal::Layout);
    const OWN: &str = "My own";
    let shown = app.s.layout().map(|i| LAYOUTS[i].0).unwrap_or(OWN);
    // always as wide as its longest name, so that the buttons before it stay where they are;
    // where the sentence needs the room, as wide as the third longest, the others are cut
    let mut names: Vec<f32> = LAYOUTS.iter().map(|l| l.0).chain([OWN]).map(|n| text_w(window, n, &t.font_sans, 13.).ceil()).collect();
    names.sort_by(|a, b| b.total_cmp(a));
    let name_w = names[if app.win_w >= 1400. { 0 } else { 2 }];
    let layout = div()
        .relative()
        .flex_none()
        .child(
            kit::text_button("layout", open, true, cx)
                .w(px(name_w + 33.))
                .justify_end()
                .child(kit::clipped_plain(shown))
                .tooltip(move |_, cx| kit::tooltip(shown, cx))
                .child(kit::icon("icons/chevron_down.svg", 14., if open { t.strong } else { t.fg }))
                .on_click(act(Action::LayoutMenu)),
        )
        .when(open, |d| {
            let items = LAYOUTS
                .iter()
                .enumerate()
                .map(|(i, (name, _))| app.menu_item(("lay", i), i, *name, format!("Ctrl+{}", i + 1), app.s.layout() == Some(i), cx).into_any_element())
                .collect();
            d.child(kit::menu(268., |c| c.right_0().top(px(34.)), items, cx))
        });

    div()
        .h(px(HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .pl(px(20.))
        .pr(px(16.))
        .child(
            div().flex_none().whitespace_nowrap().text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(title(app, m)),
        )
        .child(
            div().flex_1().min_w_0().pt(px(6.)).child(kit::fitted(sentence(app, m), t.subtle).text_size(px(13.)).line_height(px(19.))),
        )
        .when(app.cursor.is_some(), |d| {
            d.child(kit::link("back-to-now", "Back to now", cx).on_click(cx.listener(|app, _, _, cx| {
                app.go_live();
                cx.notify();
            })))
        })
        .child(ranges)
        .when(!w.tiny, |d| d.child(time))
        .when(!w.mid, |d| d.child(every))
        .when(!w.narrow, |d| d.child(parts))
        .when(!w.mid, |d| d.child(layout))
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(2.))
                .ml(px(-4.))
                .mr(px(-6.))
                .child(kit::icon_button("setup", "icons/sliders.svg", 18., app.modal == Some(Modal::Setup), cx).on_click(act(Action::Setup)))
                .when(!w.narrow, |d| {
                    d.child(kit::icon_button("help", "icons/keyboard.svg", 18., app.modal == Some(Modal::Help), cx).on_click(act(Action::Help)))
                }),
        )
        .into_any_element()
}
