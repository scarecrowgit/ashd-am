//! The setup dialog (F2): what it shows, parts and layouts, tables and columns, look.
//!
//! Every control is a [`Ctl`] with a place on its page ([`places`]). The pointer presses it
//! directly; the arrows walk the places (a ring shows where they are) and Space or Enter
//! presses the one they are on, so nothing here works with one of the two only. The pages
//! list whatever `DISPLAY_OPTS`, `LAYOUTS`, the top line's parts and `ColId::ALL` hold.

use gpui::{AnyElement, Background, ClickEvent, Context, Div, FontWeight, Hsla, IntoElement, Pixels, Rgba, Stateful, Window, canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative};

use super::kit::{self, keycap, label, mono};
use super::{AmApp, top};
use crate::columns::ColId;
use crate::keymap::{Action, Box_};
use crate::settings::{Boxes, CpuStyle, DISPLAY_OPTS, Density, INTERVALS, LAYOUTS};
use crate::strict;
use crate::theme::{self, Theme, ThemeName, alpha, theme};

const PAGES: [&str; 4] = ["What it shows", "Parts and layouts", "Tables and columns", "Look"];

/// A one-of-several control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Every,
    Cores,
    EveryCore,
    NetScale,
    Rows,
}

/// Anything on a page that can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctl {
    Option(&'static str),
    Pick(Pick),
    Layout(usize),
    Part(Box_),
    Table(usize),
    NewTable,
    RemoveTable,
    Column(ColId),
    /// The "Change…" button and its menu.
    Theme,
    // the classic design's: the next preset, and one of [`THEMES`]
    Preset,
    Look(usize),
}

/// (what, column, row) on the page: only the order and neighbourhood count.
pub(super) type Place = (Ctl, i32, i32);

/// The options shown: watts only where some are measured, the processor's or a card's.
fn options(app: &AmApp) -> Vec<(&'static str, &'static str, &'static str)> {
    let watts = app.snap.as_ref().is_some_and(|s| s.rapl.is_some() || s.frame.gpu.as_ref().is_some_and(|g| g.power > 0.));
    DISPLAY_OPTS.into_iter().filter(|o| o.0 != "watts" || watts).collect()
}

/// The columns of the table being edited in their order, then the others. Never the name:
/// it is always there and always first.
fn listed(cols: &[ColId]) -> Vec<ColId> {
    let mut all: Vec<ColId> = cols.to_vec();
    all.extend(ColId::ALL.iter().filter(|c| !cols.contains(c)));
    all.retain(|c| *c != ColId::Cmd);
    all
}

fn halves(n: usize, one: bool) -> usize {
    if one { n } else { n.div_ceil(2) }.max(1)
}

const STYLES: [Pick; 3] = [Pick::Cores, Pick::EveryCore, Pick::NetScale];

fn places(app: &AmApp, cx: &gpui::App) -> Vec<Place> {
    if app.is_classic() {
        return super::classic::setup_places(app);
    }
    let one = app.widths.narrow;
    let mut v = Vec::new();
    match app.setup_tab {
        0 => {
            v.extend(options(app).iter().enumerate().map(|(i, o)| {
                let i = i as i32;
                (Ctl::Option(o.0), if one { 0 } else { i % 2 }, if one { i } else { i / 2 })
            }));
            v.push((Ctl::Pick(Pick::Every), 0, 1000));
        }
        1 => {
            v.extend((0..LAYOUTS.len()).map(|i| (Ctl::Layout(i), i as i32, 0)));
            let parts = top::parts(app, theme(cx));
            let n = parts.len() as i32;
            v.extend(parts.iter().enumerate().map(|(i, p)| (Ctl::Part(p.part), 0, 1 + i as i32)));
            v.extend(STYLES.iter().enumerate().map(|(i, p)| (Ctl::Pick(*p), !one as i32, if one { n + 1 + i as i32 } else { 1 + 2 * i as i32 })));
        }
        2 => {
            let n = app.s.screens.len();
            v.extend((0..n).map(|i| (Ctl::Table(i), 0, i as i32)));
            v.push((Ctl::NewTable, 0, n as i32));
            if n > 1 {
                v.push((Ctl::RemoveTable, 0, n as i32 + 1));
            }
            let all = listed(&app.s.screens[app.edited()].cols);
            let half = halves(all.len(), one);
            v.extend(all.iter().enumerate().map(|(i, c)| (Ctl::Column(*c), 1 + (i / half) as i32, (i % half) as i32)));
        }
        _ => v.extend([(Ctl::Theme, 0, 0), (Ctl::Pick(Pick::Rows), 0, 1)]),
    }
    v
}

/// The place one arrow press away from `from`; `None` past the top or left edge (back to
/// the page names).
fn step(places: &[Place], from: Ctl, dx: i32, dy: i32) -> Option<Ctl> {
    let &(_, col, row) = places.iter().find(|p| p.0 == from)?;
    let next = if dy != 0 {
        let ahead = |p: &&Place| (p.2 - row) * dy > 0;
        // straight on, else the nearest row
        let straight = places.iter().filter(ahead).filter(|p| p.1 == col).min_by_key(|p| (p.2 - row).abs());
        straight.or_else(|| places.iter().filter(ahead).min_by_key(|p| ((p.2 - row).abs(), (p.1 - col).abs())))
    } else {
        places.iter().filter(|p| (p.1 - col) * dx > 0).min_by_key(|p| ((p.1 - col).abs(), (p.2 - row).abs()))
    };
    match next {
        Some(p) => Some(p.0),
        None if dx < 0 || dy < 0 => None,
        None => Some(from),
    }
}

/// What a column holds, in words.
fn about(c: ColId) -> &'static str {
    match c {
        ColId::Pid => "number",
        ColId::Ppid => "its parent",
        ColId::User => "who",
        ColId::Pri => "priority",
        ColId::Ni => "nice",
        ColId::Thr => "threads",
        ColId::Virt => "asked for",
        ColId::Res => "holds",
        ColId::Shr => "shared",
        ColId::S => "state",
        ColId::Cpu => "processor",
        ColId::Graph => "over time",
        ColId::Mem => "share",
        ColId::Gpu => "graphics",
        ColId::Net => "not measured yet",
        ColId::IoRate => "disk now",
        ColId::Time => "time used",
        ColId::Start => "since",
        ColId::Iop => "disk class",
        ColId::Rd => "reads now",
        ColId::Wr => "writes now",
        ColId::IoRead | ColId::IoWrite => "since its start",
        ColId::IoWait => "waits for the disk",
        ColId::Unit => "service, container",
        ColId::Cmd => "",
    }
}

/// The options that are stored the other way round ("hide …") but said as "Show …".
fn is_on(app: &AmApp, id: &str) -> bool {
    app.s.display.get(id) != id.starts_with("hide_")
}

fn pick_words(p: Pick) -> Vec<String> {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect();
    match p {
        Pick::Every => INTERVALS.iter().map(|ms| crate::format::interval(*ms)).collect(),
        Pick::Cores => words(&["Curves", "Lines", "Numbers"]),
        Pick::EveryCore => words(&["Together", "Every core"]),
        Pick::NetScale => words(&["By itself", "1 Gb/s"]),
        Pick::Rows => words(&["Tight", "Normal", "Loose"]),
    }
}

const CORES: [CpuStyle; 3] = [CpuStyle::Graph, CpuStyle::Bar, CpuStyle::Text];
/// In the order of the classic design.
pub(super) const CLASSIC_CORES: [CpuStyle; 3] = [CpuStyle::Bar, CpuStyle::Text, CpuStyle::Graph];
const DENSITIES: [Density; 3] = [Density::Tight, Density::Normal, Density::Loose];

impl AmApp {
    /// The table shown on "Tables and columns".
    pub(super) fn edited(&self) -> usize {
        self.setup_screen.min(self.s.screens.len() - 1)
    }

    fn cores(&self) -> [CpuStyle; 3] {
        if self.is_classic() { CLASSIC_CORES } else { CORES }
    }

    fn picked(&self, p: Pick) -> usize {
        match p {
            Pick::Every => INTERVALS.iter().position(|v| *v == self.s.interval_ms),
            Pick::Cores => self.cores().iter().position(|s| *s == self.s.cpu_style),
            Pick::EveryCore => Some(self.s.every_core as usize),
            Pick::NetScale => Some(self.s.display.net_fixed as usize),
            Pick::Rows => DENSITIES.iter().position(|d| *d == self.s.density),
        }
        .unwrap_or(0)
    }

    pub(super) fn pick(&mut self, p: Pick, i: usize, cx: &mut Context<Self>) {
        match p {
            Pick::Every => {
                self.s.interval_ms = INTERVALS[i];
                self.set_interval(0, cx);
            }
            Pick::Cores => self.s.cpu_style = self.cores()[i],
            Pick::EveryCore => self.s.every_core = i == 1,
            Pick::NetScale => self.s.display.net_fixed = i == 1,
            Pick::Rows => self.s.density = DENSITIES[i],
        }
        self.save_settings(cx);
        cx.notify();
    }

    /// Space, Enter or a click on a control. A picker goes on to its next value.
    pub(super) fn press(&mut self, c: Ctl, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            Ctl::Option(id) => self.toggle_display(id, cx),
            Ctl::Pick(p) => self.pick(p, (self.picked(p) + 1) % pick_words(p).len(), cx),
            Ctl::Layout(i) => self.set_layout(i, cx),
            Ctl::Part(b) => self.apply(Action::ToggleBox(b), window, cx),
            Ctl::Table(i) => self.setup_screen = i,
            Ctl::NewTable => {
                let n = (1..).find(|n| !self.s.screens.iter().any(|s| s.name == self.s.new_table(*n).name)).unwrap_or(1);
                let new = self.s.new_table(n.max(self.s.screens.len() + 1));
                self.s.screens.push(new);
                self.setup_screen = self.s.screens.len() - 1;
                self.screens_changed(cx);
            }
            Ctl::RemoveTable => {
                let i = self.edited();
                if self.s.screens.len() > 1 {
                    self.s.screens.remove(i);
                    // the list keeps showing the table it showed, if that is not this one
                    if self.s.screen > i {
                        self.s.screen -= 1;
                    }
                    self.setup_screen = 0;
                    self.screens_changed(cx);
                    if self.setup_at.is_some() {
                        self.setup_at = Some(Ctl::Table(0));
                    }
                }
            }
            Ctl::Column(c) => {
                let i = self.edited();
                let cols = &mut self.s.screens[i].cols;
                match cols.iter().position(|x| *x == c) {
                    Some(p) => {
                        cols.remove(p);
                    }
                    None => cols.push(c),
                }
                self.screens_changed(cx);
            }
            Ctl::Theme => {
                self.setup_menu = !self.setup_menu;
                self.mi = THEMES.iter().position(|t| *t == self.s.own_theme()).unwrap_or(0);
            }
            Ctl::Preset => self.next_preset(cx),
            Ctl::Look(i) => self.pick_theme(i, cx),
        }
        cx.notify();
    }

    /// Move a column of the edited table one place earlier or later.
    pub(super) fn move_column(&mut self, c: ColId, d: i32, cx: &mut Context<Self>) {
        let i = self.edited();
        let classic = self.is_classic();
        let cols = &mut self.s.screens[i].cols;
        // 0 is the name, in the classic design it is the last one
        let free = if classic { 0..cols.len() as i32 - 1 } else { 1..cols.len() as i32 };
        if let Some(p) = cols.iter().position(|x| *x == c) {
            let to = p as i32 + d;
            if free.contains(&(p as i32)) && free.contains(&to) {
                cols.swap(p, to as usize);
                self.screens_changed(cx);
            }
        }
    }

    fn pick_theme(&mut self, i: usize, cx: &mut Context<Self>) {
        self.setup_menu = false;
        let own = THEMES.get(i).copied().flatten();
        self.s.theme = own.map(|t| t.label().to_string());
        // like at the start without a theme of its own
        self.set_theme(own.or_else(theme::read_state_theme).unwrap_or(ThemeName::Ash), cx);
        self.save_settings(cx);
    }

    /// The setup dialog's keys.
    pub(super) fn setup_key(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup_menu {
            match a {
                Action::SetupMove(_, dy) => self.mi = (self.mi as i32 + dy).clamp(0, THEMES.len() as i32 - 1) as usize,
                Action::SetupPress => self.pick_theme(self.mi, cx),
                _ => {}
            }
            return;
        }
        let at = self.setup_at;
        match (a, at) {
            (Action::SetupPress, Some(c)) => self.press(c, window, cx),
            (Action::SetupShift(d), Some(Ctl::Column(c))) => self.move_column(c, d, cx),
            // on the page names: ← → change the page, ↓ goes into it
            (Action::SetupMove(dx, 0), None) => self.setup_page(dx),
            (Action::SetupMove(_, 1), None) | (Action::SetupPress, None) => self.setup_at = places(self, cx).first().map(|p| p.0),
            (Action::SetupMove(dx, 0), Some(Ctl::Pick(p))) => {
                let i = (self.picked(p) as i32 + dx).clamp(0, pick_words(p).len() as i32 - 1) as usize;
                if i != self.picked(p) {
                    self.pick(p, i, cx);
                }
            }
            (Action::SetupMove(dx, dy), Some(c)) => self.setup_at = step(&places(self, cx), c, dx, dy),
            _ => {}
        }
        self.setup_reveal.set(true);
    }

    /// The page `d` further on.
    pub(super) fn setup_page(&mut self, d: i32) {
        self.show_page((self.setup_tab as i32 + d).rem_euclid(PAGES.len() as i32) as usize);
    }

    pub(super) fn show_page(&mut self, i: usize) {
        self.setup_tab = i;
        self.setup_at = None;
        self.setup_menu = false;
        self.setup_scroll.set_offset(gpui::point(px(0.), px(0.)));
    }
}

/// The theme menu: like the shell, or one of its own.
pub(super) const THEMES: [Option<ThemeName>; 3] = [None, Some(ThemeName::Lumen), Some(ThemeName::Ash)];

/// `inner` with the ring of the arrows around it while they are on `c`.
fn ringed(app: &AmApp, c: Ctl, radius: Pixels, inner: impl IntoElement, cx: &Context<AmApp>) -> Div {
    let d = div().relative().flex_none().child(inner);
    if app.setup_at != Some(c) {
        return d;
    }
    let (scroll, reveal) = (app.setup_scroll.clone(), app.setup_reveal.clone());
    d.child(div().absolute().top(px(-4.)).left(px(-4.)).right(px(-4.)).bottom(px(-4.)).border_2().border_color(theme(cx).strong).rounded(strict::ring(radius))).child(
        // scroll it into view after a key press
        canvas(
            move |b, window, _| {
                if !reveal.replace(false) {
                    return;
                }
                let view = scroll.bounds();
                let mut to = scroll.offset();
                let (over, under) = (b.bottom() + px(12.) - view.bottom(), view.top() - b.top() + px(12.));
                if over > px(0.) {
                    to.y -= over;
                } else if under > px(0.) {
                    to.y = (to.y + under).min(px(0.));
                } else {
                    return;
                }
                scroll.set_offset(to);
                window.refresh();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

/// A click on a control: does what the key does and takes the ring away.
fn on_press(c: Ctl, cx: &mut Context<AmApp>) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |app, _, window, cx| {
        app.setup_at = None;
        app.press(c, window, cx);
    })
}

fn text13(s: impl Into<gpui::SharedString>) -> Div {
    div().text_size(px(13.)).line_height(px(20.)).whitespace_nowrap().child(s.into())
}

/// The picker: a rounded frame of equal cells, `h` px high.
fn picker(app: &AmApp, p: Pick, h: f32, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let strong = t.strong;
    let on = app.picked(p);
    let frame = div().w_full().flex().gap(px(2.)).p(px(3.)).border_1().border_color(t.line_2).rounded(strict::control()).children(pick_words(p).into_iter().enumerate().map(|(i, w)| {
        kit::grow(div().id(gpui::SharedString::from(format!("{p:?} {i}"))), 1.)
            .min_w_0()
            .h(px(h))
            .flex()
            .items_center()
            .justify_center()
            .rounded(strict::segment())
            .cursor_pointer()
            .text_color(if i == on { t.strong } else { t.fg_muted })
            .when(i == on, |d| d.bg(t.line))
            .hover(move |s| s.text_color(strong))
            .child(text13(w))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.setup_at = None;
                app.pick(p, i, cx);
            }))
    }));
    ringed(app, Ctl::Pick(p), strict::control(), frame, cx)
}

/// A line with a switch at its right end; a click anywhere on it flips the switch.
fn switch_row(app: &AmApp, c: Ctl, id: (&'static str, usize), h: f32, on: bool, cx: &mut Context<AmApp>, inside: impl FnOnce(Stateful<Div>) -> Stateful<Div>) -> Stateful<Div> {
    let line = theme(cx).line;
    let row = div().id(id).h(px(h)).flex().items_center().gap(px(12.)).border_b_1().border_color(line).cursor_pointer();
    let switch = ringed(app, c, strict::track(), kit::toggle(on, cx), cx);
    inside(row).child(switch).on_click(on_press(c, cx))
}

pub fn view(app: &AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let strong = t.strong;
    let nav = div()
        .w(px(if app.widths.tiny { 160. } else { 186. }))
        .flex_none()
        .relative()
        .py(px(20.))
        .child(div().absolute().top_0().bottom_0().right_0().w(px(1.)).bg(t.line))
        .child(div().px(px(20.)).pb(px(12.)).text_size(px(18.)).line_height(px(23.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child("Setup"))
        .children(PAGES.iter().enumerate().map(|(i, name)| {
            let on = app.setup_tab == i;
            div()
                .id(("page", i))
                .relative()
                .h(px(36.))
                .px(px(20.))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_color(if on { t.strong } else { t.fg_muted })
                .hover(move |s| s.text_color(strong))
                .child(text13(*name))
                .when(on, |d| d.child(div().absolute().right(px(-1.)).top(px(9.)).w(px(2.)).h(px(18.)).bg(t.strong)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.show_page(i);
                    cx.notify();
                }))
        }));
    let page = match app.setup_tab {
        0 => shows(app, cx),
        1 => parts(app, cx),
        2 => tables(app, cx),
        _ => look(app, cx),
    };
    kit::dialog_card(880., cx)
        .h(px(552.))
        .flex_row()
        .child(nav)
        .child(div().id("setup-body").flex_1().min_w_0().h_full().pt(px(18.)).px(px(24.)).pb(px(20.)).overflow_y_scroll().track_scroll(&app.setup_scroll).child(page))
        .into_any_element()
}

/// Two columns side by side, one under the other in a narrow window.
fn two(app: &AmApp, gap: f32, a: Div, b: Div) -> Div {
    if app.widths.narrow { div().child(a).child(b) } else { div().flex().gap(px(gap)).child(a.flex_1().min_w_0()).child(b.flex_1().min_w_0()) }
}

fn shows(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let mut cols = [div(), div()];
    for (i, (id, text, key)) in options(app).into_iter().enumerate() {
        let cap = (!key.is_empty()).then(|| keycap(key, cx));
        let row = switch_row(app, Ctl::Option(id), ("opt", i), 46., is_on(app, id), cx, |d| {
            d.child(kit::clipped(text, t.fg).flex_1().text_size(px(13.)).line_height(px(20.))).children(cap)
        });
        // in one column they keep their order
        let k = if app.widths.narrow { 0 } else { i % 2 };
        let col = std::mem::replace(&mut cols[k], div());
        cols[k] = col.child(row);
    }
    let [a, b] = cols;
    let every = picker(app, Pick::Every, 30., cx);
    div()
        .child(two(app, 32., a, b))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(20.))
                .pt(px(18.))
                .when(app.widths.narrow, |d| d.flex_col().items_start().gap(px(8.)))
                .child(text13("Read the machine every").when(!app.widths.narrow, |d| d.flex_1()))
                .child(every.map(|d| if app.widths.narrow { d.w_full() } else { d.w(px(420.)) })),
        )
        .child(note("The history is kept every 2 and 10 seconds whatever you choose here, and in longer steps after a day.", &t).mt(px(10.)))
}

fn note(s: &'static str, t: &Theme) -> Div {
    div().text_size(px(13.)).line_height(px(19.)).text_color(t.subtle).child(s)
}

/// How many loads, and whether the history, a layout shows (whatever parts there are).
fn shape(b: &Boxes) -> (usize, bool) {
    let all = serde_json::to_value(b).unwrap_or_default();
    let on = |k: &str| all[k].as_bool().unwrap_or(false);
    let loads = all.as_object().map(|o| o.keys().filter(|k| !matches!(k.as_str(), "hist" | "bat") && on(k)).count()).unwrap_or(0);
    (loads, on("hist"))
}

/// The lines of a layout's drawing in a 146×82 box: (x, y, width, height), a zero side is
/// the thickness of the line.
fn drawing(b: &Boxes) -> Vec<(f32, f32, f32, f32)> {
    let (loads, hist) = shape(b);
    let (w, h, side) = (146., 82., 104.);
    let mut v = vec![(0., 0., w, 0.), (0., h - 1., w, 0.), (0., 0., 0., h), (w - 1., 0., 0., h)];
    let mut y = 0.;
    if loads > 0 {
        y = 22.;
        v.push((0., y, w, 0.));
        let step = if loads == 2 { 49. } else { 23. };
        v.extend((1..loads).map(|i| (w + 0.5 - step * i as f32 - 0.5, 0., 0., y)));
    }
    v.push((side, y, 0., h - y));
    if hist {
        v.extend([6., 11., 16.].map(|d| (8., y + d, 90., 0.)));
        y += 21.;
        v.push((0., y, side, 0.));
    }
    let mut k = y + 7.;
    while k < 78. {
        v.push((8., k, 90., 0.));
        k += 6.;
    }
    v
}

fn parts(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let heading = |s: &str, below: f32, cx: &Context<AmApp>| label(s, cx).line_height(px(15.)).mb(px(below));
    let chosen = app.s.layout();
    let cards: Vec<Stateful<Div>> = LAYOUTS
        .iter()
        .enumerate()
        .map(|(i, (name, boxes))| {
            let color = if chosen == Some(i) { t.fg } else { t.line_3 };
            let lines = drawing(boxes);
            let picture = canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let k = f32::from(b.size.width) / 146.;
                    let one = 1. / window.scale_factor().max(1.);
                    for (x, y, w, h) in &lines {
                        // whole pixels, or a hairline smears over two; the right edge stays inside
                        let x = if *w == 0. && *x > 144. { f32::from(b.size.width) - 1. } else { (x * k / one).round() * one };
                        let at = gpui::point(b.origin.x + px(x), b.origin.y + px(*y));
                        let size = gpui::size(px(if *w == 0. { 1. } else { w * k }), px(if *h == 0. { 1. } else { *h }));
                        window.paint_quad(gpui::fill(gpui::Bounds { origin: at, size }, color));
                    }
                },
            )
            .w_full()
            .h(px(82.));
            kit::grow(div().id(("layout", i)), 1.)
                .min_w_0()
                .cursor_pointer()
                .child(ringed(app, Ctl::Layout(i), strict::bare(), picture, cx))
                // a narrow window gives the longer names two lines
                .child(div().mt(px(8.)).when(app.widths.narrow, |d| d.h(px(36.))).text_size(px(13.)).line_height(px(18.)).child(*name))
                .child(mono(format!("Ctrl+{}", i + 1), 12., cx).line_height(px(16.)).text_color(t.subtle))
                .on_click(on_press(Ctl::Layout(i), cx))
        })
        .collect();

    let mut list = div().child(heading("Parts", 4., cx));
    for (i, p) in top::parts(app, &t).into_iter().enumerate() {
        let colour = if p.on { p.color } else { t.line_2 };
        let cap = keycap(p.key, cx);
        list = list.child(switch_row(app, Ctl::Part(p.part), ("box", i), 40., p.on, cx, |d| {
            d.child(cap).child(text13(p.name).flex_1()).child(div().w(px(36.)).h(px(2.)).flex_none().bg(colour))
        }));
    }
    let mut styles = div().child(heading("How they look", 14., cx));
    for p in STYLES {
        let name = match p {
            Pick::Cores => "Cores",
            Pick::EveryCore => "Processor in the history",
            _ => "Network scale",
        };
        styles = styles.child(text13(name).line_height(px(19.)).mb(px(6.)).text_color(t.fg_muted)).child(picker(app, p, 26., cx).mb(px(14.)));
    }
    div()
        .child(heading("Layouts", 12., cx))
        .child(div().flex().gap(px(12.)).children(cards))
        .child(two(app, 32., list, styles.when(app.widths.narrow, |d| d.mt(px(20.)))).mt(px(20.)))
}

fn tables(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let (strong, l1) = (t.strong, t.line);
    let edited = app.edited();
    let screen = &app.s.screens[edited];
    let cols = screen.cols.clone();
    let names: Vec<Div> = app
        .s
        .screens
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let on = i == edited;
            let item = div()
                .id(("table", i))
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(strict::button())
                .cursor_pointer()
                .when(on, |d| d.bg(t.line))
                .hover(move |s| s.bg(l1).text_color(strong))
                .child(kit::clipped(s.name.clone(), if on { t.strong } else { t.fg }).flex_1().text_size(px(14.)).line_height(px(21.)))
                .on_click(on_press(Ctl::Table(i), cx));
            ringed(app, Ctl::Table(i), strict::button(), item, cx).ml(px(-12.))
        })
        .collect();
    let new = kit::button("new-table", "New table", false, cx).w_full().h(px(32.)).on_click(on_press(Ctl::NewTable, cx));
    let left = div()
        .child(label("Tables", cx).line_height(px(15.)).mb(px(8.)))
        .children(names)
        .child(ringed(app, Ctl::NewTable, strict::button(), new, cx).mt(px(12.)))
        .when(app.s.screens.len() > 1, |d| {
            let link = kit::link("remove-table", "Remove this one", cx).on_click(on_press(Ctl::RemoveTable, cx));
            d.child(div().mt(px(14.)).flex().child(ringed(app, Ctl::RemoveTable, strict::bare(), link, cx)))
        });

    let all = listed(&cols);
    let half = halves(all.len(), app.widths.narrow);
    let mut lists: Vec<Div> = Vec::new();
    for (k, c) in all.into_iter().enumerate() {
        if k % half == 0 {
            lists.push(div().flex_1().min_w_0());
        }
        let on = cols.contains(&c);
        let arrow = |id: &'static str, name: &'static str, d: i32, cx: &mut Context<AmApp>| {
            kit::icon_button((id, k), name, 14., false, cx).w(px(20.)).h(px(24.)).on_click(cx.listener(move |app, _, _, cx| {
                app.setup_at = None;
                app.move_column(c, d, cx);
            }))
        };
        let row = div()
            .h(px(29.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .id(("col", k))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(ringed(app, Ctl::Column(c), strict::tick(), kit::check(on, 15., cx), cx))
                    .child(mono(c.def().header, 12., cx).w(px(62.)).flex_none().text_color(t.fg))
                    .child(kit::clipped(about(c), t.subtle).flex_1().text_size(px(13.)).line_height(px(20.)))
                    .on_click(on_press(Ctl::Column(c), cx)),
            )
            .when(on, |d| d.child(arrow("up", "icons/chevron_up.svg", -1, cx)).child(arrow("down", "icons/chevron_down.svg", 1, cx)));
        if let Some(l) = lists.pop() {
            lists.push(l.child(row));
        }
    }
    // the name is not counted: it cannot be taken out
    let n = cols.iter().filter(|c| **c != ColId::Cmd).count();
    let title = format!("{}, {n} {}", screen.name, if n == 1 { "column" } else { "columns" });
    let right = div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .mb(px(8.))
                .child(label(&title, cx).line_height(px(19.)))
                .child(div().flex_1().min_w_0().flex().justify_end().text_size(px(13.)).line_height(px(19.)).child(kit::clipped("A narrow window drops the least needed", t.subtle))),
        )
        .child(div().flex().gap(px(28.)).children(lists));
    let tiny = app.widths.tiny;
    div().flex().gap(px(if tiny { 20. } else { 28. })).child(left.w(px(if tiny { 116. } else { 150. })).flex_none()).child(right)
}

fn hex(c: Hsla) -> String {
    let c = Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u8;
    format!("#{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b))
}

fn look(app: &AmApp, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let own = app.s.own_theme();
    let note_text = match own {
        // `--theme` wins until one is picked here
        _ if app.theme_forced => "from the command line",
        None => "the same as the shell",
        Some(_) => "chosen here",
    };
    let change = kit::button("theme", "Change…", false, cx).h(px(32.)).px(px(12.)).on_click(on_press(Ctl::Theme, cx));
    let menu = app.setup_menu.then(|| {
        let items = THEMES
            .iter()
            .enumerate()
            .map(|(i, th)| {
                let name = th.map(|t| t.title()).unwrap_or("The same as the shell");
                kit::menu_item(("theme-item", i), name, "", !app.theme_forced && *th == own, app.mi == i, cx)
                    .on_mouse_move(cx.listener(move |app, _, _, cx| {
                        if app.mi != i {
                            app.mi = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| app.pick_theme(i, cx)))
                    .into_any_element()
            })
            .collect();
        kit::menu(232., |c| c.right_0().top(px(38.)), items, cx)
    });
    // a press anywhere else closes the menu and does nothing more
    let away = app.setup_menu.then(|| {
        let layer = div().absolute().top(px(-2000.)).left(px(-2000.)).size(px(6000.)).occlude().on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                app.setup_menu = false;
                cx.notify();
            }),
        );
        gpui::deferred(layer).with_priority(1)
    });
    let top = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .mb(px(14.))
        .child(text13("Theme").w(px(if app.widths.tiny { 80. } else { 150. })).flex_none())
        .child(div().flex_1().text_size(px(14.)).line_height(px(21.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(t.name.title()))
        .child(text13(note_text).text_color(t.subtle))
        .child(ringed(app, Ctl::Theme, strict::button(), change, cx).children(away).children(menu));

    let names = ["Processor", "Memory", "Network", "Graphics", "Disks"];
    let colours = names.into_iter().zip(t.prism).chain([("Your process", t.strong)]);
    let light = |c: Hsla| -> Background { linear_gradient(90., linear_color_stop(alpha(c, 0.2), 0.), linear_color_stop(c, 1.)) };
    let rows = colours.map(|(name, c)| {
        div()
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(16.))
            .border_b_1()
            .border_color(t.line)
            .child(text13(name).w(px(150.)).flex_none())
            .child(div().flex_1().h(px(2.)).bg(light(c)))
            .child(mono(hex(c), 12., cx).w(px(70.)).flex_none().flex().justify_end().text_color(t.subtle))
    });
    let rows: Vec<Div> = rows.collect();
    let density = picker(app, Pick::Rows, 30., cx).w(px(300.)).max_w(relative(0.8));
    div()
        .child(top)
        .child(label("Colours", cx).line_height(px(15.)).mb(px(4.)))
        .children(rows)
        .child(div().flex().items_center().gap(px(20.)).pt(px(20.)).child(text13("Rows").flex_1()).child(density))
        .child(note("White is the process you chose. A colour is always a load, never a warning.", &t).mt(px(18.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_reach_every_place_and_leave_at_the_edges() {
        let o = |s: &'static str| Ctl::Option(s);
        let every = Ctl::Pick(Pick::Every);
        let p = [(o("a"), 0, 0), (o("b"), 1, 0), (o("c"), 0, 1), (o("d"), 1, 1), (o("e"), 0, 2), (every, 0, 1000)];
        assert_eq!(step(&p, o("a"), 1, 0), Some(o("b")));
        assert_eq!(step(&p, o("b"), -1, 0), Some(o("a")));
        assert_eq!(step(&p, o("a"), 0, 1), Some(o("c")));
        assert_eq!(step(&p, o("d"), 0, 1), Some(o("e")), "nothing below in this column: the nearest row");
        assert_eq!(step(&p, o("e"), 0, 1), Some(every));
        assert_eq!(step(&p, every, 0, 1), Some(every), "the last one");
        assert_eq!(step(&p, every, 0, -1), Some(o("e")));
        assert_eq!(step(&p, o("a"), 0, -1), None, "back to the page names");
        assert_eq!(step(&p, o("c"), -1, 0), None);
        assert_eq!(step(&p, o("d"), 1, 0), Some(o("d")));
        assert_eq!(step(&p, Ctl::Theme, 0, 1), None, "gone from the page");
    }

    #[test]
    fn drawings_follow_the_parts() {
        let upright = |b: &Boxes| drawing(b).iter().filter(|l| l.2 == 0. && l.1 == 0. && l.3 < 80. && l.0 > 0.).count();
        assert_eq!(shape(&LAYOUTS[1].1), (2, false));
        assert_eq!(shape(&LAYOUTS[2].1), (0, true));
        assert_eq!(shape(&LAYOUTS[3].1), (0, false));
        assert_eq!(upright(&LAYOUTS[0].1), shape(&LAYOUTS[0].1).0 - 1);
        assert_eq!(upright(&LAYOUTS[3].1), 0);
        // only processes: lines from top to bottom, every 6
        assert_eq!(drawing(&LAYOUTS[3].1).iter().filter(|l| l.0 == 8.).count(), 12);
    }

    #[test]
    fn columns_listed_once_without_the_name() {
        let l = listed(&[ColId::Cmd, ColId::Cpu, ColId::Pid]);
        assert_eq!((l[0], l[1], l.len()), (ColId::Cpu, ColId::Pid, ColId::ALL.len() - 1));
        assert!(!l.contains(&ColId::Cmd));
        assert!(l.iter().all(|c| !about(*c).is_empty()));
        assert_eq!((halves(25, false), halves(24, false), halves(3, true)), (13, 12, 3));
    }

    #[test]
    fn colours_as_text() {
        assert_eq!(hex(Theme::get(ThemeName::Lumen).prism[0]), "#9B87F5");
        assert_eq!(hex(Theme::get(ThemeName::Lumen).strong), "#FFFFFF");
    }
}
