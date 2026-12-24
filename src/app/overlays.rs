//! The footer (keys, and what the app is doing or has just done) and what lies under every
//! dialog: the scrim, the frame, the lit edge.

use gpui::{AnyElement, Context, Div, MouseButton, div, prelude::*, px};

use super::kit::{self, keycap};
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
        ("F5", if app.s.display.tree && app.user.is_none() { "List" } else { "Tree" }, Action::ToggleTree, true),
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

/// What lies under an open dialog or dropdown, over all of the window: a press on it closes
/// them and does nothing else. It takes the pointer (`occlude`), so that nothing under it is
/// hovered, scrolled or pressed.
fn shield(cx: &mut Context<AmApp>) -> Div {
    let close = |app: &mut AmApp, _: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut Context<AmApp>| {
        app.modal = None;
        cx.notify();
    };
    div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, cx.listener(close)).on_mouse_down(MouseButton::Right, cx.listener(close))
}

/// Under an open dropdown.
pub fn click_away(cx: &mut Context<AmApp>) -> impl IntoElement {
    gpui::deferred(shield(cx)).with_priority(1)
}

pub fn modal(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Option<AnyElement> {
    let which = app.modal?;
    let body = match which {
        Modal::Kill => super::signal::view(app, m, cx),
        Modal::Setup => super::setup::view(app, cx),
        Modal::Help => super::keys::view(app, cx),
        // dropdowns are drawn by the bar their button is in, the battery view is the window
        Modal::User | Modal::Sort | Modal::Layout | Modal::Iface | Modal::Battery => return None,
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(shield(cx).bg(alpha(theme(cx).bg, 0.66)))
            // the edge lies over the card's own border, which is painted after its children
            .child(div().relative().max_w(gpui::relative(0.98)).max_h(gpui::relative(0.98)).flex().child(body).child(kit::lit_edge(cx)))
            .into_any_element(),
    )
}
