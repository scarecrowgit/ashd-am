//! Small building blocks matching the mock's recurring styles.

use gpui::{App, Div, FontWeight, Hsla, SharedString, Stateful, div, prelude::*, px, relative};

use crate::theme::theme;

/// Mono text.
pub fn mono(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    div().font_family(t.font_mono.clone()).text_size(px(size)).whitespace_nowrap().child(text.into())
}

/// Sans text.
pub fn sans(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    div().font_family(t.font_sans.clone()).text_size(px(size)).whitespace_nowrap().child(text.into())
}

/// The mock's caps label: mono 9.5, uppercase, muted (no letter-spacing in GPUI).
pub fn label(text: &str, cx: &App) -> Div {
    let t = theme(cx);
    mono(text.to_uppercase(), 9.5, cx).text_color(t.fg_muted).flex_none()
}

/// Keycap: 16 high, mono 9.5, line border with a 2px bottom.
pub fn keycap(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .h(px(16.))
        .min_w(px(16.))
        .px(px(4.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .border_1()
        .border_b_2()
        .border_color(t.line)
        .rounded(t.radius)
        .font_family(t.font_mono.clone())
        .text_size(px(9.5))
        .text_color(t.fg_muted)
        .child(text.into())
}

/// An outlined 30px toolbar button: optional keycap, then text.
pub fn tool_button(id: impl Into<gpui::ElementId>, key: Option<&str>, text: impl Into<SharedString>, border: Hsla, fg: Hsla, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    let s2 = t.surface_2;
    div()
        .id(id)
        .h(px(30.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .border_1()
        .border_color(border)
        .rounded(t.radius)
        .text_color(fg)
        .font_family(t.font_sans.clone())
        .text_size(px(11.5))
        .cursor_pointer()
        .hover(move |s| s.bg(s2))
        .when_some(key, |d, k| d.child(keycap(k.to_string(), cx)))
        .child(text.into())
}

/// A thin horizontal meter: track in `line`, fill `color` at `frac`.
pub fn bar(frac: f32, h: f32, color: Hsla, cx: &App) -> Div {
    let t = theme(cx);
    div().flex_1().min_w_0().h(px(h)).bg(t.line).relative().child(div().absolute().left_0().top_0().bottom_0().w(relative(frac.clamp(0.0, 1.0))).bg(color))
}

/// A segmented meter (used/shared/buffers/cache, usr/sys/nice/irq).
pub fn stacked(parts: &[(f32, Hsla)], h: f32, cx: &App) -> Div {
    let t = theme(cx);
    let mut d = div().flex_1().min_w_0().h(px(h)).bg(t.line).flex().overflow_hidden();
    for (f, c) in parts {
        if *f > 0.0 {
            d = d.child(div().h_full().w(relative(f.clamp(0.0, 1.0))).flex_none().bg(*c));
        }
    }
    d
}

/// Small square swatch.
pub fn swatch(c: Hsla, size: f32) -> Div {
    div().size(px(size)).flex_none().bg(c)
}

/// A box frame for the meters row.
pub fn panel_box(cx: &App) -> Div {
    let t = theme(cx);
    div().min_w_0().border_1().border_color(t.line).rounded(t.radius).pt(px(9.)).px(px(12.)).pb(px(10.)).flex().flex_col().gap(px(7.)).overflow_hidden()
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

/// A checkbox square with ✓.
pub fn check(on: bool, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .size(px(size))
        .flex_none()
        .border_1()
        .border_color(if on { t.accent } else { t.line })
        .bg(if on { t.accent } else { gpui::transparent_black() })
        .text_color(t.on_accent)
        .font_family(t.font_sans.clone())
        .font_weight(FontWeight::BOLD)
        .text_size(px(size - 4.0))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.child("✓"))
}
