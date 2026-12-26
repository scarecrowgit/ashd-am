//! The setup dialog of the classic design (F2): display options, meters, screens and columns,
//! colors. Its controls are those of `super::super::setup` ([`Ctl`]): the pointer presses them,
//! and the arrows walk the places of [`places`] with an accent frame around the one they are on.

use gpui::{AnyElement, Context, Div, FontWeight, Hsla, Stateful, div, prelude::*, px};

use super::super::setup::{CLASSIC_CORES, Ctl, Pick, Place, THEMES};
use super::super::AmApp;
use super::kit::{self, check, keycap, label, mono, sans};
use super::overlays::dialog;
use super::text::{self, DISPLAY_OPTS};
use crate::columns::ColId;
use crate::keymap::Box_;
use crate::settings::PRESETS;
use crate::theme::{ThemeName, palette, theme};

const BOXES: [(Box_, &str, &str); 5] = [
    (Box_::Cpu, "CPUs · frequency · temperature · load · uptime · tasks", "1"),
    (Box_::Mem, "Memory · swap · disks (usage and I/O)", "2"),
    (Box_::Net, "Network · interface switch", "3"),
    (Box_::Gpu, "GPU · VRAM · power · clock", "4"),
    (Box_::Hist, "History charts · event lane", "6"),
];
/// The cards, in this order: places in [`THEMES`].
const CARDS: [usize; 2] = [2, 1];
/// Its line for "like the shell".
const FOLLOW: usize = 0;

/// The columns of a table, then the others.
fn listed(cols: &[ColId]) -> Vec<ColId> {
    let mut all = cols.to_vec();
    all.extend(ColId::ALL.iter().filter(|c| !cols.contains(c)));
    all
}

pub fn places(app: &AmApp) -> Vec<Place> {
    let grid = |i: usize| ((i % 2) as i32, (i / 2) as i32);
    let mut v: Vec<Place> = Vec::new();
    match app.setup_tab {
        0 => {
            v.extend(DISPLAY_OPTS.iter().enumerate().map(|(i, o)| (Ctl::Option(o.0), grid(i).0, grid(i).1)));
            v.push((Ctl::Pick(Pick::Every), 0, 1000));
        }
        1 => {
            v.extend(BOXES.iter().enumerate().map(|(i, b)| (Ctl::Part(b.0), 0, i as i32)));
            v.extend([(Ctl::Pick(Pick::Cores), 0, 1000), (Ctl::Preset, 0, 1001)]);
        }
        2 => {
            let n = app.s.screens.len();
            v.extend((0..n).map(|i| (Ctl::Table(i), 0, i as i32)));
            v.push((Ctl::NewTable, 0, n as i32));
            if n > 1 {
                v.push((Ctl::RemoveTable, 0, n as i32 + 1));
            }
            let all = listed(&app.s.screens[app.edited()].cols);
            v.extend(all.iter().enumerate().map(|(i, c)| (Ctl::Column(*c), 1 + grid(i).0, grid(i).1)));
        }
        _ => {
            v.extend(CARDS.iter().enumerate().map(|(i, c)| (Ctl::Look(*c), i as i32, 0)));
            v.push((Ctl::Look(FOLLOW), 0, 1));
        }
    }
    v
}

/// The colour of a frame around a control: the accent while the arrows are on it.
fn ring(app: &AmApp, c: Ctl, else_: Hsla, cx: &Context<AmApp>) -> Hsla {
    if app.setup_at == Some(c) { theme(cx).accent } else { else_ }
}

/// The same for a control without a frame of its own: it lies over it and takes no room.
fn framed<E: ParentElement + Styled>(d: E, app: &AmApp, c: Ctl, cx: &Context<AmApp>) -> E {
    if app.setup_at != Some(c) {
        return d;
    }
    d.relative().child(div().absolute().inset_0().border_1().border_color(theme(cx).accent))
}

fn on_press(c: Ctl, cx: &mut Context<AmApp>) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    cx.listener(move |app, _, window, cx| {
        app.setup_at = None;
        app.press(c, window, cx);
    })
}

pub fn view(app: &mut AmApp, cx: &mut Context<AmApp>) -> Div {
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
                    app.show_page(i);
                    cx.notify();
                }))
        }));
    let body: AnyElement = match app.setup_tab {
        0 => setup_display(app, cx),
        1 => setup_meters(app, cx),
        2 => setup_columns(app, cx),
        _ => setup_colors(app, cx),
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
        .child(check(on, 14., cx))
        .child(div().flex_1().child(text.to_string()))
        .when(!key.is_empty(), |d| d.child(keycap(key.to_string(), cx)))
}

fn stepper(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    div()
        .flex()
        .items_center()
        .border_1()
        .border_color(ring(app, Ctl::Pick(Pick::Every), t.line, cx))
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
    for (i, (id, words, key)) in DISPLAY_OPTS.iter().enumerate() {
        let c = Ctl::Option(id);
        let row = check_row(("opt", i), app.s.display.get(id), words, key, cx);
        grid = grid.child(div().w(gpui::relative(0.5)).pr(px(16.)).child(framed(row, app, c, cx).on_click(on_press(c, cx))));
    }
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
    let on = [b.cpu, b.mem, b.net, b.gpu, b.hist];
    let rows = BOXES.iter().zip(on).enumerate().map(|(i, ((bx, words, key), on))| {
        let c = Ctl::Part(*bx);
        framed(check_row(("meter", i), on, words, key, cx), app, c, cx).on_click(on_press(c, cx)).into_any_element()
    });
    let rows: Vec<AnyElement> = rows.collect();
    let styles = div().flex().gap(px(2.)).p(px(2.)).border_1().border_color(ring(app, Ctl::Pick(Pick::Cores), t.line, cx)).children(
        CLASSIC_CORES.into_iter().enumerate().map(|(i, s)| {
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
                    app.setup_at = None;
                    app.pick(Pick::Cores, i, cx);
                }))
        }),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .children(rows)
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
            div().flex().items_center().gap(px(10.)).mt(px(10.)).child(sans("Layout preset", 12., cx)).child(
                kit::tool_button("preset2", None, format!("preset {} · {}", app.s.classic.preset + 1, PRESETS[app.s.classic.preset].0), ring(app, Ctl::Preset, t.line, cx), t.fg, cx)
                    .h(px(26.))
                    .on_click(on_press(Ctl::Preset, cx)),
            ),
        )
        .into_any_element()
}

fn setup_columns(app: &mut AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let se = app.edited();
    let screens = div()
        .w(px(150.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(label("screens", cx).mb(px(4.)))
        .children(app.s.screens.iter().enumerate().map(|(i, s)| {
            let (on, c) = (i == se, Ctl::Table(i));
            framed(div(), app, c, cx)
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
                .on_click(on_press(c, cx))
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
                .border_color(ring(app, Ctl::NewTable, t.line, cx))
                .text_color(t.fg_muted)
                .font_family(t.font_sans.clone())
                .text_size(px(11.5))
                .cursor_pointer()
                .child("+ new screen")
                .on_click(on_press(Ctl::NewTable, cx)),
        )
        .child(
            framed(div(), app, Ctl::RemoveTable, cx)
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
                .on_click(on_press(Ctl::RemoveTable, cx)),
        );
    let cols = app.s.screens[se].cols.clone();
    let mut grid = div().flex_1().flex().flex_wrap().content_start();
    for (k, c) in listed(&cols).into_iter().enumerate() {
        let on = cols.contains(&c);
        let movable = on && c != ColId::Cmd;
        let mv = |d: i32| {
            move |app: &mut AmApp, _: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut Context<AmApp>| {
                app.setup_at = None;
                app.move_column(c, d, cx);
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
                    framed(div(), app, Ctl::Column(c), cx)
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
                        .child(text::def(c).header)
                        .on_click(on_press(Ctl::Column(c), cx)),
                )
                .when(movable, |d| {
                    d.child(div().id(("up", k)).w(px(18.)).text_color(t.fg_muted).cursor_pointer().child("↑").on_click(cx.listener(mv(-1))))
                        .child(div().id(("dn", k)).w(px(18.)).text_color(t.fg_muted).cursor_pointer().child("↓").on_click(cx.listener(mv(1))))
                }),
        );
    }
    div().flex().gap(px(16.)).child(screens).child(grid).into_any_element()
}

fn setup_colors(app: &AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let current = t.name;
    let cards = div().flex().gap(px(8.)).children(CARDS.into_iter().map(|i| {
        let name = THEMES[i].unwrap_or(ThemeName::Ash);
        let c = Ctl::Look(i);
        let p = palette(name);
        let on = name == current;
        div()
            .id(("theme", name as usize))
            .flex_1()
            .border_1()
            .border_color(ring(app, c, if on { t.accent } else { t.line }, cx))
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
            .on_click(on_press(c, cx))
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
        .child({
            let c = Ctl::Look(FOLLOW);
            let on = app.s.own_theme().is_none() && !app.theme_forced;
            framed(check_row(("follow", 0), on, "Follow the shell's theme", "", cx), app, c, cx).mt(px(8.)).ml(px(-6.)).on_click(on_press(c, cx))
        })
        .into_any_element()
}
