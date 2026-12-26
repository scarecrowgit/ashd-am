//! Small building blocks matching the mock's recurring styles.

use gpui::{
    AnyElement, AnyView, App, Background, BorderStyle, Bounds, ContentMask, Context, Deferred, Div, ElementId, FontWeight, Hsla, SharedString, Stateful, Svg, TextRun, Window,
    canvas, deferred, div, linear_color_stop, linear_gradient, point, prelude::*, px, quad, relative, size, svg,
};

use crate::format::one_line;
use crate::strict;
use crate::theme::{alpha, theme};

/// How the window's width changes the layout: `wide` ≥ 1500, `mid` ≤ 1100, `narrow` ≤ 860
/// (one column), `tiny` ≤ 640.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widths {
    pub wide: bool,
    pub mid: bool,
    pub narrow: bool,
    pub tiny: bool,
}

impl Widths {
    pub fn of(w: f32) -> Widths {
        Widths { wide: w >= 1500., mid: w <= 1100., narrow: w <= 860., tiny: w <= 640. }
    }

    /// The panel of the chosen process.
    pub fn side(self) -> f32 {
        if self.wide {
            400.
        } else if self.mid {
            304.
        } else {
            360.
        }
    }
}

/// `text` fit for one line, see [`one_line`].
pub(super) fn single(text: impl Into<SharedString>) -> SharedString {
    let text: SharedString = text.into();
    match one_line(&text) {
        std::borrow::Cow::Owned(s) => s.into(),
        _ => text,
    }
}

/// Mono text.
pub fn mono(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    div().font_family(t.font_mono.clone()).text_size(px(size)).whitespace_nowrap().child(single(text))
}

/// Sans text.
pub fn sans(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    div().font_family(t.font_sans.clone()).text_size(px(size)).whitespace_nowrap().child(single(text))
}

/// One line of text that shrinks with its box and then ends in "…". Set size and line height
/// on it, padding around it. GPUI's own `text_ellipsis` keeps the first measure of a line, so
/// it never cuts one in a flexible box: here the text itself only makes the width, unseen,
/// and what fits is painted over it.
pub fn clipped(text: impl Into<SharedString>, color: Hsla) -> Div {
    fitted(vec![text.into()], color)
}

/// [`clipped`] in the colour of the box around it, hovered or not.
pub fn clipped_plain(text: impl Into<SharedString>) -> Div {
    fit(vec![text.into()], None)
}

/// [`clipped`] with a choice: the first of `texts` (the longest one first) that fits, else the
/// last one cut.
pub fn fitted(texts: Vec<SharedString>, color: Hsla) -> Div {
    fit(texts, Some(color))
}

fn fit(texts: Vec<SharedString>, color: Option<Hsla>) -> Div {
    let texts: Vec<SharedString> = texts.into_iter().map(single).collect();
    let text = texts.first().cloned().unwrap_or_default();
    div().relative().min_w_0().overflow_hidden().whitespace_nowrap().child(div().text_color(gpui::transparent_black()).child(text)).child(
        canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let height = style.line_height.to_pixels(size.into(), window.rem_size());
                let color = color.unwrap_or(style.color);
                let shape = |s: SharedString, window: &Window| {
                    let run = TextRun { color, ..style.to_run(s.len()) };
                    window.text_system().shape_line(s, size, &[run], None)
                };
                let Some(last) = texts.last() else { return };
                let fits = |l: &gpui::ShapedLine| l.width <= b.size.width + px(0.5);
                let mut line = shape(last.clone(), window);
                if let Some(l) = texts.iter().map(|s| shape(s.clone(), window)).find(fits) {
                    line = l;
                } else {
                    let room = (b.size.width - shape("…".into(), window).width).max(px(0.));
                    let cut = line.index_for_x(room).unwrap_or(0);
                    line = shape(format!("{}…", last[..cut].trim_end()).into(), window);
                }
                let _ = line.paint(b.origin, height, window, cx);
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// A caps label: mono 11, uppercase, subtle (no letter-spacing in GPUI).
pub fn label(text: &str, cx: &App) -> Div {
    mono(text.to_uppercase(), 11., cx).text_color(theme(cx).subtle).flex_none()
}

/// A stroke icon from `assets/icons`, in the text colour given.
pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(name).size(px(size)).flex_none().text_color(color)
}

/// Keycap: mono 11/18, hairline border.
pub fn keycap(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = theme(cx);
    mono(text, 11., cx).line_height(px(18.)).px(px(6.)).flex_none().border_1().border_color(t.line_2).rounded(strict::key()).text_color(t.subtle)
}

/// The frame of a segmented control; fill it with [`seg_button`] / [`seg_icon`].
pub fn seg(cx: &App) -> Div {
    div().h(px(32.)).p(px(2.)).flex().flex_none().items_center().gap(px(1.)).border_1().border_color(theme(cx).line_2).rounded(strict::button())
}

fn seg_cell(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let strong = t.strong;
    div()
        .id(id)
        .h(px(26.))
        .min_w(px(26.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(strict::small_segment())
        .text_size(px(13.))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(if on { t.strong } else { t.fg_muted })
        .when(on, |d| d.bg(t.line))
        .hover(move |s| s.text_color(strong))
}

/// A word in a segmented control.
pub fn seg_button(id: impl Into<ElementId>, text: impl Into<SharedString>, on: bool, cx: &App) -> Stateful<Div> {
    seg_cell(id, on, cx).px(px(9.)).child(text.into())
}

/// An icon in a segmented control.
pub fn seg_icon(id: impl Into<ElementId>, name: &'static str, on: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    seg_cell(id, on, cx).group("seg-ico").w(px(28.)).child(hover_icon(name, 16., "seg-ico", if on { t.strong } else { t.fg_muted }, cx))
}

/// An icon that turns strong while the pointer is over its group.
fn hover_icon(name: &'static str, size: f32, group: &'static str, color: Hsla, cx: &App) -> Svg {
    let strong = theme(cx).strong;
    icon(name, size, color).group_hover(group, move |s| s.text_color(strong))
}

/// A part of the window in the "Parts" control: its key over a line in its load colour.
pub fn part_button(id: impl Into<ElementId>, key: impl Into<SharedString>, color: Hsla, on: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    seg_cell(id, false, cx)
        .relative()
        .font_family(t.font_mono.clone())
        .text_size(px(12.))
        .when(on, |d| d.text_color(t.strong))
        .pb(px(4.))
        .child(key.into())
        .child(div().absolute().left(px(8.)).right(px(8.)).bottom(px(3.)).h(px(2.)).bg(if on { color } else { t.line_2 }))
}

/// A bare 34 px icon button.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, size: f32, on: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let s1 = t.surface;
    div()
        .id(id)
        .group("ico")
        .size(px(34.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(strict::button())
        .cursor_pointer()
        .when(on, |d| d.bg(t.line))
        .when(!on, |d| d.hover(move |s| s.bg(s1)))
        .child(hover_icon(name, size, "ico", if on { t.strong } else { t.fg_muted }, cx))
}

/// A quiet text button of a bar: subtle, `on` = pressed or its menu is open. `set` marks one
/// that shows a value ("Everyone", "Processor ↓") and is ink at rest.
pub fn text_button(id: impl Into<ElementId>, on: bool, set: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let strong = t.strong;
    div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .rounded(strict::small())
        .text_size(px(13.))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(if on {
            t.strong
        } else if set {
            t.fg
        } else {
            t.subtle
        })
        .when(on, |d| d.bg(t.line))
        .hover(move |s| s.text_color(strong))
}

/// An underlined action inside a line of text.
pub fn link(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let strong = t.strong;
    div()
        .id(id)
        .flex_none()
        .line_height(px(17.))
        .text_size(px(13.))
        .whitespace_nowrap()
        .text_color(t.fg_muted)
        .border_b_1()
        .border_color(t.line_3)
        .cursor_pointer()
        .hover(move |s| s.text_color(strong))
        .child(text.into())
}

/// The small bordered button; `primary` is the one filled button a dialog may have.
pub fn button(id: impl Into<ElementId>, text: impl Into<SharedString>, primary: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let (s2, l3) = (t.surface_2, t.line_3);
    div()
        .id(id)
        .h(px(30.))
        .px(px(11.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .border_1()
        .rounded(strict::button())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(13.))
        .whitespace_nowrap()
        .cursor_pointer()
        .when(primary, |d| d.bg(t.accent).border_color(t.accent).text_color(t.on_accent))
        .when(!primary, |d| d.border_color(t.line_2).text_color(t.strong).hover(move |s| s.bg(s2).border_color(l3)))
        .child(text.into())
}

/// An on/off switch, 36×20.
pub fn toggle(on: bool, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex()
        .flex_none()
        .rounded(strict::track())
        .bg(if on { t.strong } else { t.line_2 })
        .when(on, |d| d.justify_end())
        .child(div().size(px(16.)).rounded(strict::knob()).bg(if on { t.bg } else { t.subtle }))
}

/// A dropdown: `items` in a card, painted over everything. Put it into the `relative()`
/// wrapper of its button and place it there with `.right_0().top(px(34.))` through `place`.
/// While one is open (`Modal::is_menu`) the window draws a click-away layer under it, and
/// `keymap` moves the highlight (`AmApp::mi`).
pub fn menu(width: f32, place: impl FnOnce(Div) -> Div, items: Vec<AnyElement>, cx: &App) -> Deferred {
    let t = theme(cx);
    let card = div()
        .absolute()
        .w(px(width))
        .p(px(6.))
        .bg(t.surface)
        .border_1()
        .border_color(t.line_2)
        .rounded(strict::menu())
        .occlude()
        .child(div().id("menu").flex().flex_col().max_h(px(460.)).overflow_y_scroll().children(items));
    deferred(place(card)).with_priority(2)
}

/// One line of a [`menu`]: `checked` is the current value, `cursor` where the arrows (or the
/// pointer) are, `note` the mono text on the right.
pub fn menu_item(id: impl Into<ElementId>, text: impl Into<SharedString>, note: impl Into<SharedString>, checked: bool, cursor: bool, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    div()
        .id(id)
        .min_h(px(32.))
        .px(px(10.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .rounded(strict::button())
        .text_size(px(13.))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(if checked || cursor { t.strong } else { t.fg })
        .when(cursor, |d| d.bg(t.line))
        .when(checked && !cursor, |d| d.bg(t.surface_2))
        .child(clipped(text, if checked || cursor { t.strong } else { t.fg }).flex_1())
        .child(mono(note, 12., cx).text_color(t.subtle))
}

/// The hairline between groups of a [`menu`].
pub fn menu_rule(cx: &App) -> Div {
    div().h(px(1.)).flex_none().my(px(6.)).mx(px(10.)).bg(theme(cx).line)
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div()
            .px(px(8.))
            .py(px(4.))
            .bg(t.surface)
            .border_1()
            .border_color(t.line_2)
            .rounded(strict::small())
            .font_family(t.font_sans.clone())
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(t.fg)
            .child(self.0.clone())
    }
}

/// A dialog or a dropdown lies over the window.
struct Covered(bool);

impl gpui::Global for Covered {}

/// Say so before the window is drawn, see [`Tips::tip`].
pub fn cover(on: bool, cx: &mut App) {
    if covered(cx) != on {
        cx.set_global(Covered(on));
    }
}

fn covered(cx: &App) -> bool {
    cx.try_global::<Covered>().is_some_and(|c| c.0)
}

pub trait Tips: StatefulInteractiveElement + Sized {
    /// `.tooltip(…)` for everything a dialog can cover: GPUI keeps a tooltip up while the
    /// pointer is within the bounds of its element, whatever lies over that. An element
    /// without one loses the tooltip it shows or waits to show.
    fn tip(self, cx: &App, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        if covered(cx) { self } else { self.tooltip(build) }
    }
}

impl<E: StatefulInteractiveElement> Tips for E {}

/// For `.tooltip(…)`: the name of an icon or a number.
pub fn tooltip(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    let text = text.into();
    cx.new(|_| Tip(text)).into()
}

// a tooltip for what a line had to cut
struct LongTip(SharedString);

impl Render for LongTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div()
            .max_w(px(480.))
            .px(px(8.))
            .py(px(4.))
            .bg(t.surface)
            .border_1()
            .border_color(t.line_2)
            .rounded(strict::small())
            .font_family(t.font_mono.clone())
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(t.fg)
            .child(div().line_clamp(16).child(self.0.clone()))
    }
}

/// For `.tooltip(…)`: a whole path or value, wrapped, in mono.
pub fn long_tooltip(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    let text = text.into();
    cx.new(|_| LongTip(text)).into()
}

/// The lit top edge of a dialog card: its border turns white at the top and fades out within
/// 90 px. A sibling over the card in a `relative()` wrapper of its size (the corners of a dialog).
pub fn lit_edge(cx: &App) -> impl IntoElement {
    let strong = theme(cx).strong;
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            // GPUI has no gradient borders: the same rounded border, cut into bands
            let fall = |y: f32| if y < 1.0 { 1.0 } else { 0.55 * (1.0 - (y - 2.0).max(0.0) / 88.0) };
            let mut y = 0.0;
            while y < 90.0 {
                let h = if y < 2.0 { 1.0 } else { 4.0 };
                let band = Bounds { origin: point(b.origin.x, b.origin.y + px(y)), size: size(b.size.width, px(h)) };
                let color = alpha(strong, fall(y + h / 2.0).clamp(0.0, 1.0));
                window.with_content_mask(Some(ContentMask { bounds: band }), |w| {
                    w.paint_quad(quad(b, strict::dialog(), gpui::transparent_black(), px(1.), color, BorderStyle::Solid));
                });
                y += h;
            }
        },
    )
    .absolute()
    .inset_0()
}

/// `color` from `from` opacity to full, left to right.
fn lit(color: Hsla, from: f32) -> Background {
    linear_gradient(90., linear_color_stop(alpha(color, from), 0.), linear_color_stop(color, 1.))
}

/// The light over a load: 2 px along the top edge, as wide as the load (`frac`).
/// A child of a load's `relative()` cell.
pub fn light_line(frac: f32, color: Hsla) -> Div {
    div().absolute().top(px(-1.)).left(px(-1.)).h(px(2.)).w(relative(frac.clamp(0.0, 1.0))).bg(lit(color, 0.3))
}

/// A thin horizontal meter: track in `line_2`, fill lit up to `color` at `frac`.
pub fn bar(frac: f32, h: f32, color: Hsla, cx: &App) -> Div {
    let t = theme(cx);
    div().flex_1().min_w_0().h(px(h)).bg(t.line_2).relative().child(div().absolute().left_0().top_0().bottom_0().w(relative(frac.clamp(0.0, 1.0))).bg(lit(color, 0.28)))
}

/// The card of a dialog without a header of its own. `overlays::modal` lays the
/// scrim under it and the lit edge over it, and keeps it inside the window: what may not
/// fit goes into a scrolling child.
pub fn dialog_card(width: f32, cx: &App) -> Div {
    let t = theme(cx);
    div().w(px(width)).min_w_0().flex().flex_col().bg(t.surface).border_1().border_color(t.line_2).rounded(strict::dialog()).overflow_hidden().occlude()
}

/// Set an arbitrary flex-grow with basis 0 (GPUI only has flex_1/flex_grow()=1).
pub fn grow<E: Styled>(mut d: E, g: f32) -> E {
    d.style().flex_grow = Some(g);
    d.style().flex_shrink = Some(1.0);
    d.style().flex_basis = Some(px(0.).into());
    d
}

pub fn spacer() -> Div {
    div().flex_1()
}

/// A tick box: with ✓ in the first look, in the stricter ones the shell's mark, a square left
/// open in the filled box.
pub fn check(on: bool, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    let frame = div().size(px(size)).flex_none().rounded(strict::tick()).border_color(if on { t.accent } else { t.line_3 });
    if strict::level() > 0 {
        return if on { frame.border(px(4.)) } else { frame.border_1() };
    }
    frame
        .border_1()
        .bg(if on { t.accent } else { gpui::transparent_black() })
        .text_color(t.on_accent)
        .font_family(t.font_sans.clone())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(size - 4.0))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.child("✓"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_never_holds_a_newline() {
        assert_eq!(single("sh -c while :\ndo sleep 1\ndone").as_ref(), "sh -c while : do sleep 1 done");
        assert_eq!(single("cargo test").as_ref(), "cargo test");
    }

    #[test]
    fn width_classes() {
        assert_eq!(Widths::of(1232.), Widths { wide: false, mid: false, narrow: false, tiny: false });
        assert_eq!((Widths::of(1844.).side(), Widths::of(1232.).side(), Widths::of(914.).side()), (400., 360., 304.));
        let n = Widths::of(606.);
        assert!(n.mid && n.narrow && n.tiny && !n.wide);
    }
}
