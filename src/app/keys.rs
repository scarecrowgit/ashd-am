//! The keys sheet (F1, ?): everything `keymap` binds, in eight groups.

use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};

use super::AmApp;
use super::kit::{self, keycap};
use crate::keymap::{Action, HELP, HelpKey};
use crate::theme::theme;

fn group(name: &str, rows: &[HelpKey], battery: bool, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    div().pb(px(16.)).child(kit::label(name, cx).line_height(px(15.)).mb(px(4.))).children(rows.iter().filter(|r| battery || !r.battery).map(|r| {
        div()
            .h(px(25.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(px(13.))
            .line_height(px(19.))
            .child(kit::clipped(r.what, t.fg_muted).flex_1())
            .child(keycap(r.keys, cx).text_color(t.fg))
    }))
}

pub fn view(app: &AmApp, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let battery = app.has_battery();
    // two groups to a column, four columns; two columns in a narrow window
    let columns = HELP.chunks(2).map(|pair| div().flex_1().min_w_0().children(pair.iter().map(|(name, rows)| group(name, rows, battery, cx)))).collect::<Vec<_>>();
    let mut columns = columns.into_iter();
    let per = if app.widths.mid { 2 } else { 4 };
    let mut body = div().mt(px(12.));
    loop {
        let line: Vec<Div> = columns.by_ref().take(per).collect();
        if line.is_empty() {
            break;
        }
        body = body.child(div().flex().gap(px(32.)).children(line));
    }
    kit::dialog_card(if app.widths.mid { 560. } else { 1040. }, cx)
        .child(
            div()
                .id("keys")
                .w_full()
                .overflow_y_scroll()
                .pt(px(22.))
                .px(px(28.))
                .pb(px(14.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().flex_1().text_size(px(26.)).line_height(px(31.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child("Which key?"))
                        .child(kit::icon_button("close", "icons/close.svg", 18., false, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx)))),
                )
                .child(body),
        )
        .into_any_element()
}
