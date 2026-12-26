//! The window as it was before Lumen: what the theme Ash looks like. Only the drawing is here;
//! state, keys and what an action does are the app's own, and the parts take from it what they
//! need. Where a key has to follow the picture (the order dialog lists the columns of the table,
//! the signal dialog has two columns of numbers) [`act`] says so.
//!
//! The strict look of Lumen (`strict.rs`) does not reach it: it has no round corners, and its
//! icons are in `assets/icons-ash`.

mod battery;
mod charts;
mod detail;
mod kit;
mod meters;
mod overlays;
mod paint;
mod procs;
mod setup;
mod text;
mod top;

use gpui::{Context, Div, Stateful, Window, div, prelude::*, px};

use super::{AmApp, Moment};
use crate::keymap::{Action, Modal};
use crate::model::{Kind, ProcRow, SysFrame};
use crate::settings::LAYOUTS;
use crate::theme::theme;

pub(super) use setup::places as setup_places;

/// The width class it is drawn for, whatever the window's.
pub const WIDTH: f32 = 1200.;

/// The kernel tells it: disk traffic and graphics of other people's processes it does not.
fn knows(m: &Moment, r: &ProcRow) -> bool {
    r.kind == Kind::Kernel || super::detail::can_know(m, r)
}

/// The few actions that depend on what is drawn. True when that was one.
pub(super) fn act(app: &mut AmApp, a: &Action, cx: &mut Context<AmApp>) -> bool {
    match (a, app.modal) {
        // the columns of the table, not the menu of orders
        (Action::ModalMove(d), Some(Modal::Sort)) => {
            let last = app.s.cols().len() as i32 - 1;
            app.mi = if app.mi == super::NOWHERE { 0 } else { (app.mi as i32 + d).clamp(0, last) as usize };
        }
        (Action::ModalPick, Some(Modal::Sort)) => {
            if let Some(c) = app.s.cols().get(app.mi) {
                app.s.sort = *c;
                app.save_settings(cx);
            }
            app.modal = None;
        }
        // all signals in two columns of sixteen
        (Action::SigPlain(d), _) => {
            app.sig_buf.clear();
            app.sig = (app.sig + d).clamp(1, 31);
        }
        (Action::ModalMove(d), Some(Modal::Kill)) => app.sig = (app.sig + d * 16).clamp(1, 31),
        // a layout never brings the battery box, that is asked for with its key
        (Action::Layout(i), _) => {
            let bat = app.s.boxes.bat;
            app.s.boxes = LAYOUTS[(*i).min(LAYOUTS.len() - 1)].1;
            (app.s.boxes.bat, app.s.boxes.disk) = (bat, true);
            app.s.match_preset();
            app.save_settings(cx);
        }
        // paths show at every width
        (Action::TogglePath, _) => app.toggle_display("path", cx),
        // no such menus
        (Action::LayoutMenu | Action::IfaceMenu, _) => {}
        _ => return false,
    }
    true
}

impl AmApp {
    pub(super) fn next_preset(&mut self, cx: &mut Context<Self>) {
        self.s.set_preset(self.s.classic.preset + 1);
        self.save_settings(cx);
        cx.notify();
    }
}

pub(super) fn render(app: &mut AmApp, root: Stateful<Div>, mut m: Moment, window: &mut Window, cx: &mut Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx).clone();
    let root = root.bg(t.surface);
    if app.modal == Some(Modal::Battery) {
        if app.has_battery() {
            return root.child(battery::view(app, &m, cx));
        }
        app.modal = None;
    }
    if m.gone.is_some() {
        // no numbers of another moment
        let ncpu = m.snap.as_ref().map_or(0, |s| s.machine.ncpu);
        m.frame = SysFrame { t: m.t, cores: vec![0.0; ncpu], mtot: m.snap.as_ref().map_or(0.0, |s| s.frame.mtot), ..Default::default() };
    }
    let m = &m;
    let b = app.s.boxes;
    root.child(top::title_bar(m, cx))
        .child(top::toolbar(app, m, cx))
        .when(b.cpu || b.mem || b.net || b.gpu || (b.bat && m.pseries.is_some()), |d| d.child(meters::render(app, m, cx)))
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .mt(px(8.))
                .border_t_1()
                .border_color(t.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .when(b.hist, |d| d.child(charts::render(app, m, window, cx)))
                        .child(procs::render(app, m, window, cx)),
                )
                .child(detail::render(app, m, cx)),
        )
        .child(overlays::bottom_bar(app, cx))
        .children(overlays::toast(app, cx))
        .children(overlays::modal(app, m, cx))
}
