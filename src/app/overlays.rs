//! The footer (keys, and what the app is doing or has just done) and what lies under every
//! dialog: the scrim, the frame, the lit edge.

use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, div, prelude::*, px};

use super::kit::{self, keycap, sans};
use super::{AmApp, Moment};
use crate::keymap::{Action, Modal};
use crate::theme::{alpha, theme};

pub fn bottom_bar(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    // (key, name, action, dropped when there is little room)
    let mut keys: Vec<(&str, &str, Action, bool)> = vec![
        ("F1", "Keys", Action::Help, false),
        ("F2", "Setup", Action::Setup, false),
        ("F3", "Find", Action::Find, false),
        ("F5", if app.s.display.tree { "List" } else { "Tree" }, Action::ToggleTree, true),
        ("F6", "Order", Action::SortMenu, true),
        ("F7", "Nice −", Action::Nice(-1), true),
        ("F8", "Nice +", Action::Nice(1), true),
        ("F9", "Stop", Action::Kill, false),
    ];
    if app.has_battery() {
        keys.push(("B", "Battery", Action::Battery, false));
    }
    keys.push(("F10", "Quit", Action::Quit, false));
    // the state gives way in a narrower window, but what an action did (or why it did not)
    // is always said: then some keys give way to it
    let said = app.toast.as_ref().map(|t| t.0.clone());
    let few = app.widths.narrow || (app.widths.mid && said.is_some());
    let state = said.or_else(|| (!app.widths.mid).then(|| state_text(app, m)));
    let (strong, s1) = (t.strong, t.surface);
    div()
        .h(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(14.))
        .pr(px(16.))
        .border_t_1()
        .border_color(t.line)
        .text_size(px(13.))
        .whitespace_nowrap()
        .children(keys.into_iter().enumerate().filter(|(_, k)| !(few && k.3)).map(|(i, (k, name, a, _))| {
            div()
                .id(("fkey", i))
                .h(px(26.))
                .pl(px(6.))
                .pr(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .rounded(kit::R_SM)
                .text_color(t.fg_muted)
                .hover(move |s| s.text_color(strong).bg(s1))
                .cursor_pointer()
                .child(keycap(k, cx))
                .child(name)
                .on_click(cx.listener(move |app, _, w, cx| app.apply(a.clone(), w, cx)))
        }))
        .children(state.map(|s| {
            div().flex_1().min_w_0().pl(px(12.)).flex().justify_end().child(kit::clipped(s, t.subtle))
        }))
        .into_any_element()
}

/// The right end of the footer when nothing was just done.
fn state_text(app: &AmApp, m: &Moment) -> String {
    if app.paused {
        return "Paused".into();
    }
    match app.follow {
        Some(pid) => format!("Following {}", m.rows.iter().find(|r| r.pid == pid).map(|r| r.name.to_string()).unwrap_or_else(|| pid.to_string())),
        None => format!("Reads every {}", crate::format::interval(app.s.interval_ms)),
    }
}

/// A dialog card: big title, close button, the light along its top edge. `hint` is a quiet
/// line of keys before the close button (may be empty).
pub(super) fn dialog(title: &str, hint: &str, width: f32, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div()
        .w(px(width))
        .min_w_0()
        .bg(t.surface)
        .border_1()
        .border_color(t.line_2)
        .rounded(kit::R_XL)
        .flex()
        .flex_col()
        .occlude()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .pt(px(18.))
                .pl(px(28.))
                .pr(px(20.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(26.))
                        .line_height(px(32.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.strong)
                        .whitespace_nowrap()
                        .child(title.to_string()),
                )
                .child(sans(hint.to_string(), 13., cx).text_color(t.subtle))
                .child(kit::icon_button("close", "icons/close.svg", 18., false, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx)))),
        )
}

/// Under an open dropdown: a press anywhere else closes it (and does nothing else).
pub fn click_away(cx: &mut Context<AmApp>) -> impl IntoElement {
    let close = |app: &mut AmApp, _: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut Context<AmApp>| {
        app.modal = None;
        cx.notify();
    };
    gpui::deferred(
        div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, cx.listener(close)).on_mouse_down(MouseButton::Right, cx.listener(close)),
    )
    .with_priority(1)
}

pub fn modal(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Option<AnyElement> {
    let which = app.modal?;
    let body = match which {
        Modal::Kill => super::signal::view(app, m, cx),
        Modal::Setup => super::setup::view(app, cx),
        Modal::Help => super::keys::view(app, cx),
        Modal::Battery => super::battery::view(app, m, cx).into_any_element(),
        // dropdowns are drawn by the bar their button is in
        Modal::User | Modal::Sort | Modal::Layout | Modal::Iface => return None,
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().id("scrim").absolute().inset_0().bg(alpha(theme(cx).bg, 0.66)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    app.modal = None;
                    cx.notify();
                }),
            ))
            // the edge lies over the card's own border, which is painted after its children
            .child(div().relative().max_w(gpui::relative(0.98)).max_h(gpui::relative(0.98)).flex().child(body).child(kit::lit_edge(cx)))
            .into_any_element(),
    )
}
