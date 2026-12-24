//! Bottom line (F-key bar or the search/filter prompt), the toast, and the dialogs:
//! signal, setup, keys, user, sort.

use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, Stateful, div, prelude::*, px};

use super::kit::{self, check, keycap, label, mono, sans};
use super::{AmApp, Moment};
use crate::columns::{self, ColId};
use crate::keymap::{Action, HELP, HELP_BATTERY, Modal, PromptKind};
use crate::settings::{CpuStyle, DISPLAY_OPTS, INTERVALS, LAYOUTS};
use crate::sys::act::{SIGNALS, signal_name};
use crate::theme::{ThemeName, alpha, palette, theme};

pub fn bottom_bar(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    if let Some(kind) = app.prompt {
        let (lab, text) = match kind {
            PromptKind::Filter => ("Search:", app.filter.clone()),
            PromptKind::Search => ("Search:", app.search.clone()),
        };
        let found = kind == PromptKind::Filter || app.search.is_empty() || crate::table::find(&m.rows, &m.vis, 0, &app.search).is_some();
        let hint = match kind {
            PromptKind::Filter => "shows only matching processes · ! for regex · Enter keep · Esc clear",
            PromptKind::Search if found => "F3 next · Enter done · Esc cancel",
            PromptKind::Search => "not found · Esc cancel",
        };
        return div()
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_t_1()
            .border_color(t.accent)
            .bg(if found { t.surface_2 } else { alpha(t.err, 0.16) })
            .child(mono(lab, 12., cx).font_weight(FontWeight::MEDIUM).text_color(t.accent))
            .child(div().flex().items_center().child(mono(text, 12., cx)).child(div().w(px(7.)).h(px(13.)).ml(px(1.)).bg(t.fg)))
            .child(kit::spacer())
            .child(mono(hint, 10.5, cx).text_color(t.fg_muted))
            .child(
                div()
                    .id("prompt-done")
                    .cursor_pointer()
                    .child(sans("done", 11., cx).text_color(t.fg_muted))
                    .on_click(cx.listener(|app, _, w, cx| app.apply(Action::PromptDone, w, cx))),
            )
            .into_any_element();
    }
    // (key, name, action, dropped when there is little room)
    let mut keys: Vec<(&str, &str, Action, bool)> = vec![
        ("F1", "Keys", Action::Help, false),
        ("F2", "Setup", Action::Setup, false),
        ("F3", "Find", Action::Filter, false),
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
            div().flex_1().min_w_0().pl(px(12.)).flex().justify_end().child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(t.subtle).child(s))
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
        Modal::Kill => kill(app, m, cx),
        Modal::Setup => setup(app, cx),
        Modal::Help => help(app.has_battery(), cx),
        Modal::Battery => super::battery::view(app, m, cx),
        Modal::User => user(app, m, cx),
        Modal::Sort => sort(app, cx),
        // dropdowns are drawn by the bar their button is in
        Modal::Layout => return None,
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
            .child(div().relative().max_w(gpui::relative(0.98)).flex().child(body).child(kit::lit_edge(cx)))
            .into_any_element(),
    )
}

fn kill(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let targets = app.targets(m);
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
    let hint = if m.live {
        "signals go to the live process".to_string()
    } else {
        format!("you are looking at {} — sending jumps to now", crate::format::clock(m.t, app.s.range.clock()))
    };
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
        .children(targets.iter().map(|pid| {
            let name = m.rows.iter().find(|r| r.pid == *pid).map(|r| r.name.to_string()).unwrap_or_default();
            mono(format!("{pid}  {name}"), 11.5, cx)
        }))
        .child(div().font_family(t.font_sans.clone()).text_size(px(11.)).text_color(t.fg_muted).child(format!("{hint}. Tagged processes all get the signal.")))
        .child(kit::spacer())
        .child(
            kit::button("send", format!("Send {}", signal_name(app.sig)), true, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::ModalPick, w, cx))),
        )
        .child(kit::button("cancel", "Cancel", false, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))));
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
            list_item(("user", i), name, n.to_string(), i == app.mi, uid == app.user, cx).on_click(cx.listener(move |app, _, _, cx| {
                app.user = uid;
                app.modal = None;
                cx.notify();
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
                c.def().header.to_string(),
                if on { if app.s.invert { "▲" } else { "▼" }.into() } else { String::new() },
                i == app.mi,
                on,
                cx,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.s.sort = c;
                app.modal = None;
                app.screens_changed(cx);
            }))
        })
        .collect();
    dialog("Sort by", "↑↓ Enter · Esc", 320., cx).child(div().p(px(6.)).flex().flex_col().children(items))
}

fn help(battery: bool, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let mut grid = div().p(px(16.)).flex().flex_wrap().gap_y(px(18.));
    let sections = HELP.iter().chain(battery.then_some(&HELP_BATTERY));
    for (section, keys) in sections {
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
            "Every htop and btop binding works here. Mouse: hover a chart to preview a moment, click to pin it; click a row to select, a header to sort.",
        ),
    )
}

fn relative_third() -> gpui::DefiniteLength {
    gpui::relative(1.0 / 3.0)
}

fn setup(app: &mut AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let tabs = ["Display options", "Meters", "Screens & columns", "Colors"];
    let side =
        div().w(px(180.)).flex_none().border_r_1().border_color(t.line).py(px(8.)).flex().flex_col().children(tabs.iter().enumerate().map(|(i, name)| {
            let on = app.setup_tab == i;
            div()
                .id(("stab", i))
                .h(px(30.))
                .px(px(14.))
                .flex()
                .items_center()
                .border_l_2()
                .border_color(if on { t.accent } else { gpui::transparent_black() })
                .when(on, |d| d.bg(t.surface_2))
                .text_color(if on { t.fg } else { t.fg_muted })
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .cursor_pointer()
                .child(*name)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.setup_tab = i;
                    cx.notify();
                }))
        }));
    let body: AnyElement = match app.setup_tab {
        0 => setup_display(app, cx),
        1 => setup_meters(app, cx),
        2 => setup_columns(app, cx),
        _ => setup_colors(cx),
    };
    dialog("Setup", "←→ section · F2 / Esc close", 860., cx)
        .child(div().flex().h(px(500.)).child(side).child(div().id("setup-body").flex_1().px(px(16.)).py(px(14.)).overflow_y_scroll().child(body)))
}

fn check_row(id: (&'static str, usize), on: bool, text: &str, key: &str, cx: &Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx);
    div()
        .id(id)
        .h(px(26.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .font_family(t.font_sans.clone())
        .text_size(px(12.))
        .cursor_pointer()
        .child(div().flex_1().child(text.to_string()))
        .when(!key.is_empty(), |d| d.child(keycap(key.to_string(), cx)))
        .child(kit::toggle(on, cx))
}

fn stepper(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div()
        .flex()
        .items_center()
        .border_1()
        .border_color(t.line)
        .child(
            div()
                .id("st-")
                .w(px(26.))
                .h(px(26.))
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
                .id("st+")
                .w(px(26.))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.fg_muted)
                .cursor_pointer()
                .child("+")
                .on_click(cx.listener(|app, _, _, cx| app.set_interval(1, cx))),
        )
}

fn setup_display(app: &mut AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let mut grid = div().flex().flex_wrap();
    for (i, (id, text, key)) in DISPLAY_OPTS.iter().enumerate() {
        let on = app.s.display.get(id);
        let id = *id;
        grid =
            grid.child(div().w(gpui::relative(0.5)).pr(px(16.)).child(check_row(("opt", i), on, text, key, cx).on_click(cx.listener(move |app, _, w, cx| {
                match id {
                    "tree" => app.apply(Action::ToggleTree, w, cx),
                    _ => app.toggle_display(id, cx),
                }
            }))));
    }
    let _ = INTERVALS;
    div()
        .child(grid)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mt(px(12.))
                .pt(px(12.))
                .border_t_1()
                .border_color(t.line)
                .child(sans("Update interval", 12., cx))
                .child(stepper(app, cx))
                .child(sans("history is always sampled at 2 s / 10 s and rolled up after 24 h", 11., cx).text_color(t.fg_muted)),
        )
        .into_any_element()
}

fn setup_meters(app: &mut AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let b = app.s.boxes;
    let rows = [
        (crate::keymap::Box_::Cpu, b.cpu, "CPUs · frequency · temperature · load · uptime · tasks", "1"),
        (crate::keymap::Box_::Mem, b.mem, "Memory · swap · disks (usage and I/O)", "2"),
        (crate::keymap::Box_::Net, b.net, "Network · interface switch", "3"),
        (crate::keymap::Box_::Gpu, b.gpu, "GPU · VRAM · power · clock", "4"),
        (crate::keymap::Box_::Hist, b.hist, "History charts · event lane", "5"),
    ];
    let rows: Vec<_> = rows
        .into_iter()
        .chain(app.has_battery().then_some((crate::keymap::Box_::Bat, b.bat, "Battery · level, draw, time left · battery charts", "6")))
        .collect();
    let styles = div().flex().gap(px(2.)).p(px(2.)).border_1().border_color(t.line).children(
        [CpuStyle::Bar, CpuStyle::Text, CpuStyle::Graph].into_iter().enumerate().map(|(i, s)| {
            let on = app.s.cpu_style == s;
            div()
                .id(("cstyle", i))
                .h(px(24.))
                .px(px(12.))
                .flex()
                .items_center()
                .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
                .when(!on, |d| d.text_color(t.fg_muted))
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(11.5))
                .cursor_pointer()
                .child(["bar", "text", "graph"][i])
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.s.cpu_style = s;
                    app.screens_changed(cx);
                }))
        }),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .children(rows.into_iter().enumerate().map(|(i, (bx, on, text, key))| {
            check_row(("meter", i), on, text, key, cx).on_click(cx.listener(move |app, _, w, cx| app.apply(Action::ToggleBox(bx), w, cx)))
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mt(px(12.))
                .pt(px(12.))
                .border_t_1()
                .border_color(t.line)
                .child(sans("CPU meter style", 12., cx))
                .child(styles)
                .child(sans("detailed cpu time splits bars into usr / sys / nice / irq", 11., cx).text_color(t.fg_muted)),
        )
        .child(
            div().flex().items_center().gap(px(10.)).mt(px(10.)).child(sans("Layout", 12., cx)).child(kit::seg(cx).children(
                LAYOUTS
                    .iter()
                    .enumerate()
                    .map(|(i, (name, _))| kit::seg_button(("lay2", i), *name, app.s.layout() == Some(i), cx).on_click(cx.listener(move |app, _, _, cx| app.set_layout(i, cx)))),
            )),
        )
        .into_any_element()
}

fn setup_columns(app: &mut AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let se = app.setup_screen.min(app.s.screens.len() - 1);
    let screens = div()
        .w(px(150.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(label("screens", cx).mb(px(4.)))
        .children(app.s.screens.iter().enumerate().map(|(i, s)| {
            let on = i == se;
            div()
                .id(("escr", i))
                .h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .when(on, |d| d.bg(t.surface_2))
                .text_color(if on { t.fg } else { t.fg_muted })
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .cursor_pointer()
                .child(s.name.clone())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.setup_screen = i;
                    cx.notify();
                }))
        }))
        .child(
            div()
                .id("addscr")
                .h(px(26.))
                .mt(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(t.line)
                .text_color(t.fg_muted)
                .font_family(t.font_sans.clone())
                .text_size(px(11.5))
                .cursor_pointer()
                .child("+ new screen")
                .on_click(cx.listener(|app, _, _, cx| {
                    let n = app.s.screens.len() + 1;
                    app.s.screens.push(columns::new_screen(n));
                    app.setup_screen = app.s.screens.len() - 1;
                    app.screens_changed(cx);
                })),
        )
        .child(
            div()
                .id("delscr")
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.err)
                .font_family(t.font_sans.clone())
                .text_size(px(11.5))
                .cursor_pointer()
                .child("remove screen")
                .on_click(cx.listener(move |app, _, _, cx| {
                    if app.s.screens.len() > 1 {
                        app.s.screens.remove(se);
                        app.setup_screen = 0;
                        app.s.screen = app.s.screen.min(app.s.screens.len() - 1);
                        app.screens_changed(cx);
                    }
                })),
        );
    let ec = app.s.screens[se].cols.clone();
    let mut all: Vec<ColId> = ec.clone();
    all.extend(ColId::ALL.iter().filter(|c| !ec.contains(c)));
    let mut grid = div().flex_1().flex().flex_wrap().content_start();
    for (k, c) in all.into_iter().enumerate() {
        let on = ec.contains(&c);
        let i = ec.iter().position(|x| *x == c).unwrap_or(0);
        let movable = on && c != ColId::Cmd;
        let toggle = cx.listener(move |app: &mut AmApp, _: &gpui::ClickEvent, _, cx| {
            if c == ColId::Cmd {
                return;
            }
            let l = &mut app.s.screens[se].cols;
            if let Some(p) = l.iter().position(|x| *x == c) {
                l.remove(p);
            } else {
                let at = l.len().saturating_sub(1);
                l.insert(at, c);
            }
            app.screens_changed(cx);
        });
        let mv = move |d: isize| {
            move |app: &mut AmApp, _: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut Context<AmApp>| {
                let l = &mut app.s.screens[se].cols;
                let j = i as isize + d;
                if j >= 0 && (j as usize) < l.len().saturating_sub(1) {
                    l.swap(i, j as usize);
                    app.screens_changed(cx);
                }
            }
        };
        grid = grid.child(
            div()
                .w(gpui::relative(0.5))
                .pr(px(14.))
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .id(("col", k))
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(if on { t.fg } else { t.fg_muted })
                        .font_family(t.font_mono.clone())
                        .text_size(px(11.5))
                        .cursor_pointer()
                        .child(check(on, 13., cx))
                        .child(c.def().header)
                        .on_click(toggle),
                )
                .when(movable, |d| {
                    d.child(div().id(("up", k)).w(px(18.)).text_color(t.fg_muted).cursor_pointer().child("↑").on_click(cx.listener(mv(-1))))
                        .child(div().id(("dn", k)).w(px(18.)).text_color(t.fg_muted).cursor_pointer().child("↓").on_click(cx.listener(mv(1))))
                }),
        );
    }
    div().flex().gap(px(16.)).child(screens).child(grid).into_any_element()
}

fn setup_colors(cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let current = t.name;
    let cards = div().flex().gap(px(8.)).children(ThemeName::ALL.into_iter().map(|name| {
        let p = palette(name);
        let on = name == current;
        div()
            .id(("theme", name as usize))
            .flex_1()
            .border_1()
            .border_color(if on { t.accent } else { t.line })
            .cursor_pointer()
            .child(
                div()
                    .h(px(64.))
                    .bg(gpui::rgb(p.bg))
                    .relative()
                    .child(div().absolute().left(px(10.)).bottom(px(10.)).w(px(28.)).h(px(4.)).bg(gpui::rgb(p.accent))),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px(px(8.))
                    .py(px(6.))
                    .font_family(t.font_sans.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.5))
                    .child(name.title())
                    .child(mono(if on { "active" } else { "" }, 10., cx).text_color(t.fg_muted)),
            )
            .on_click(cx.listener(move |app, _, _, cx| app.set_theme(name, cx)))
    }));
    div()
        .child(cards)
        .child(
            sans(
                "Follows the rice theme switch ($XDG_STATE_HOME/ashd/theme). Charts keep one accent for the selected process and neutral greys for totals.",
                11.5,
                cx,
            )
            .whitespace_normal()
            .text_color(t.fg_muted)
            .mt(px(12.)),
        )
        .into_any_element()
}
