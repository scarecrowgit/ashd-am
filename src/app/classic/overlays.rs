//! The classic design: bottom line (F-key bar or the search prompt), the toast, and the
//! dialogs: signal, keys, user, sort.

use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, Stateful, div, prelude::*, px};

use super::super::{AmApp, Moment};
use super::kit::{self, label, mono, sans};
use super::text::{self, HELP};
use crate::columns::ColId;
use crate::keymap::{Action, Modal};
use crate::sys::act::{SIGNALS, signal_name};
use crate::theme::theme;

pub fn bottom_bar(app: &AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    if app.finding {
        return div()
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_t_1()
            .border_color(t.accent)
            .bg(t.surface_2)
            .child(mono("Search:", 12., cx).font_weight(FontWeight::MEDIUM).text_color(t.accent))
            .child(div().flex().items_center().child(mono(app.filter.clone(), 12., cx)).child(div().w(px(7.)).h(px(13.)).ml(px(1.)).bg(t.fg)))
            .child(kit::spacer())
            .child(mono("shows only matching processes · ! for regex · Enter keep · Esc clear", 10.5, cx).text_color(t.fg_muted))
            .child(
                div()
                    .id("prompt-done")
                    .cursor_pointer()
                    .child(sans("done", 11., cx).text_color(t.fg_muted))
                    .on_click(cx.listener(|app, _, w, cx| app.apply(Action::PromptDone, w, cx))),
            )
            .into_any_element();
    }
    let keys: [(&str, &str, Action); 10] = [
        ("F1", "Help", Action::Help),
        ("F2", "Setup", Action::Setup),
        ("F3", "Search", Action::Find),
        ("F4", "Filter", Action::Find),
        ("F5", if app.s.display.tree { "List" } else { "Tree" }, Action::ToggleTree),
        ("F6", "SortBy", Action::SortMenu),
        ("F7", "Nice −", Action::Nice(-1)),
        ("F8", "Nice +", Action::Nice(1)),
        ("F9", "Kill", Action::Kill),
        ("F10", "Quit", Action::Quit),
    ];
    div()
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .px(px(8.))
        .border_t_1()
        .border_color(t.line)
        .children(keys.into_iter().enumerate().map(|(i, (k, name, a))| {
            div()
                .id(("fkey", i))
                .h(px(22.))
                .flex()
                .cursor_pointer()
                .child(div().flex().items_center().pl(px(8.)).pr(px(4.)).child(mono(k, 11., cx).font_weight(FontWeight::MEDIUM)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(6.))
                        .pr(px(10.))
                        .min_w(px(50.))
                        .bg(t.surface_2)
                        .text_color(t.fg_muted)
                        .font_family(t.font_sans.clone())
                        .text_size(px(11.5))
                        .child(name),
                )
                .on_click(cx.listener(move |app, _, w, cx| app.apply(a.clone(), w, cx)))
        }))
        .child(kit::spacer())
        .child(
            mono("←→ cursor · ⇧←→ ×10 · { } range · ↑↓ select · H K threads · u user · P M T sort · i invert · l e s x a I panels", 10., cx)
                .text_color(t.fg_muted)
                .overflow_hidden(),
        )
        .into_any_element()
}

pub fn toast(app: &AmApp, cx: &Context<AmApp>) -> Option<AnyElement> {
    let (text, _) = app.toast.as_ref()?;
    let t = theme(cx);
    Some(
        div()
            .absolute()
            .right(px(400.))
            .bottom(px(64.))
            .px(px(12.))
            .py(px(8.))
            .bg(t.surface_2)
            .border_1()
            .border_l_2()
            .border_color(t.line)
            .child(div().absolute().left(px(-2.)).top_0().bottom_0().w(px(2.)).bg(t.accent))
            .child(
                // what an action did is said whole
                div().max_w(px(640.)).font_family(t.font_mono.clone()).text_size(px(11.5)).child(crate::format::one_line(text).into_owned()),
            )
            .into_any_element(),
    )
}

pub(super) fn dialog(title: &str, hint: &str, width: f32, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div().w(px(width)).bg(t.surface).border_1().border_color(t.accent).flex().flex_col().occlude().child(
        div()
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_b_1()
            .border_color(t.line)
            .child(sans(title.to_string(), 13., cx).font_weight(FontWeight::SEMIBOLD))
            .child(kit::spacer())
            .child(mono(hint.to_string(), 10.5, cx).text_color(t.fg_muted))
            .child(
                div()
                    .id("close")
                    .cursor_pointer()
                    .text_color(t.fg_muted)
                    .text_size(px(14.))
                    .child("×")
                    .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))),
            ),
    )
}

pub fn modal(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Option<AnyElement> {
    let which = app.modal?;
    let body = match which {
        Modal::Kill => kill(app, m, cx),
        Modal::Setup => super::setup::view(app, cx),
        Modal::Help => help(cx),
        Modal::User => user(app, m, cx),
        Modal::Sort => sort(app, cx),
        // the battery view is the window; the dropdowns belong to buttons that are not here
        Modal::Battery | Modal::Layout | Modal::Iface => return None,
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().id("scrim").absolute().inset_0().occlude().bg(gpui::hsla(60. / 360., 0.05, 0.04, 0.62)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    app.modal = None;
                    cx.notify();
                }),
            ))
            .child(body)
            .into_any_element(),
    )
}

fn kill(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let snap = app.snap.as_deref();
    let ready = app.stop.any(snap);
    let mut cols = div().flex_1().p(px(10.)).flex().gap(px(8.));
    for half in 0..2 {
        let mut col = div().flex_1().flex().flex_col();
        for (i, sname) in SIGNALS.iter().enumerate().skip(half * 16).take(16) {
            let sig = i as i32 + 1;
            let on = app.sig == sig;
            let strong = [9, 15, 19, 18, 1, 2].contains(&sig);
            col = col.child(
                div()
                    .id(("sig", i))
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
                    .when(!on, |d| d.text_color(if strong { t.fg } else { t.fg_muted }))
                    .cursor_pointer()
                    .child(mono(format!("{:>2} SIG{}", sig, sname), 11.5, cx))
                    .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, w, cx| {
                        app.sig = sig;
                        if ev.click_count() >= 2 {
                            app.apply(Action::ModalPick, w, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        cols = cols.child(col);
    }
    let hint = if !ready {
        "nothing is sent".to_string()
    } else if m.live {
        "signals go to the live process".to_string()
    } else {
        format!("you are looking at {} — sending jumps to now", crate::format::clock(m.t, app.s.range.clock()))
    };
    let hint = if ready { format!("{hint}. Tagged processes all get the signal.") } else { hint };
    // it warns: a target that has ended or takes no signals
    let warning = (app.stop.left(snap) < app.stop.targets.len()).then(|| app.stop.text(snap));
    let deep = app.stop.deep.then(|| format!("and the {} it started", app.stop.kids.len()));
    let side = div()
        .w(px(220.))
        .flex_none()
        .border_l_1()
        .border_color(t.line)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(label("targets", cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .max_h(px(190.))
                .overflow_hidden()
                .children(app.stop.targets.iter().map(|x| mono(format!("{}  {}", x.pid, x.name), 11.5, cx)))
                .children(deep.map(|s| mono(s, 11.5, cx).text_color(t.accent))),
        )
        .children(warning.map(|w| div().font_family(t.font_sans.clone()).text_size(px(11.)).text_color(t.warn).child(w)))
        .child(div().font_family(t.font_sans.clone()).text_size(px(11.)).text_color(t.fg_muted).child(hint))
        .child(kit::spacer())
        .child(
            div()
                .id("send")
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .bg(t.accent)
                .text_color(t.on_accent)
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .map(|d| if ready { d.cursor_pointer() } else { d.opacity(0.35) })
                .child(format!("send SIG{}", signal_name(app.sig)))
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::ModalPick, w, cx))),
        )
        .child(
            div()
                .id("cancel")
                .h(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(t.line)
                .font_family(t.font_sans.clone())
                .text_size(px(12.))
                .cursor_pointer()
                .child("cancel")
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))),
        );
    dialog("Send signal", "↑↓←→ or type the number · Enter send · Esc", 640., cx).child(div().flex().min_h_0().child(cols).child(side))
}

fn list_item(id: (&'static str, usize), text: String, right: String, cursor: bool, active: bool, cx: &Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx);
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .border_1()
        .border_color(if cursor { t.accent } else { gpui::transparent_black() })
        .when(active, |d| d.bg(t.surface_2))
        .font_family(t.font_mono.clone())
        .text_size(px(12.))
        .cursor_pointer()
        .child(div().flex_1().child(text))
        .child(div().text_color(t.fg_muted).child(right))
}

fn user(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let list = app.user_list(m);
    let items: Vec<_> = list
        .into_iter()
        .enumerate()
        .map(|(i, (uid, name, n))| {
            let name = if uid.is_none() { "all users".into() } else { name };
            list_item(("user", i), name, n.to_string(), i == app.mi, uid == app.user, cx).on_click(cx.listener(move |app, _, w, cx| {
                app.mi = i;
                app.apply(Action::ModalPick, w, cx);
            }))
        })
        .collect();
    dialog("Show processes of", "↑↓ Enter · Esc", 320., cx)
        .child(div().id("users").p(px(6.)).flex().flex_col().max_h(px(420.)).overflow_y_scroll().children(items))
}

fn sort(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let cols: Vec<ColId> = app.s.cols().to_vec();
    let items: Vec<_> = cols
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let on = app.s.sort == c;
            list_item(
                ("sort", i),
                text::def(c).header.to_string(),
                if on { if app.s.invert { "▲" } else { "▼" }.into() } else { String::new() },
                i == app.mi,
                on,
                cx,
            )
            .on_click(cx.listener(move |app, _, w, cx| {
                app.mi = i;
                app.apply(Action::ModalPick, w, cx);
            }))
        })
        .collect();
    dialog("Sort by", "↑↓ Enter · Esc", 320., cx).child(div().p(px(6.)).flex().flex_col().children(items))
}

fn help(cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let mut grid = div().p(px(16.)).flex().flex_wrap().gap_y(px(18.));
    for (section, keys) in HELP {
        grid = grid.child(div().w(relative_third()).pr(px(24.)).flex().flex_col().gap(px(4.)).child(label(section, cx).mb(px(4.))).children(keys.iter().map(
            |(k, what)| {
                div()
                    .flex()
                    .gap(px(10.))
                    .items_end()
                    .child(mono(*k, 11., cx).font_weight(FontWeight::MEDIUM).w(px(120.)).flex_none())
                    .child(sans(*what, 11.5, cx).text_color(t.fg_muted))
            },
        )));
    }
    dialog("Keys", "F1 / Esc close", 900., cx).child(grid).child(
        div().px(px(16.)).py(px(10.)).border_t_1().border_color(t.line).font_family(t.font_sans.clone()).text_size(px(11.)).text_color(t.fg_muted).child(
            "The keys of htop and btop. Mouse: hover a chart to preview a moment, click to pin it; click a row to select, a header to sort.",
        ),
    )
}

fn relative_third() -> gpui::DefiniteLength {
    gpui::relative(1.0 / 3.0)
}

