//! The process list: the bar over it (tables, count, switches, whose, order) or the search
//! line in its place, the header, the rows.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, HighlightStyle, ScrollWheelEvent, StrikethroughStyle, StyledText, UnderlineStyle, Window, canvas,
    div, prelude::*, px,
};

use super::kit::{self, Tips, mono};
use super::paint::{self, Plot};
use super::{AmApp, Moment};
use crate::columns::{self, ColId, GAP, ORDERS, PAD};
use crate::format;
use crate::history::ProcSeries;
use crate::keymap::{Action, DetailTab, Modal};
use crate::model::{IoPrio, Key, Kind, ProcRow};
use crate::table::{Filter, VisRow};
use crate::theme::{Theme, theme};

const BAR_H: f32 = 42.;
const HEAD_H: f32 = 22.;
/// Air over the first row.
const TOP: f32 = 3.;
/// The table is at least this wide when it also says where a program lives.
const PATH_FROM: f32 = 1181.;
pub fn has_room_for_path(table_w: f32) -> bool {
    table_w >= PATH_FROM
}

/// Points of the curve in a row.
const CURVE_N: usize = 28;

/// The same for every row of a frame.
struct Ctx {
    t: Theme,
    filter: Filter,
    /// The curve is disk traffic, not processor time.
    disk_curve: bool,
    path: bool,
    ncpu: f32,
    me: Option<u32>,
    mem_total_kb: f64,
    series: Arc<HashMap<Key, ProcSeries>>,
}

/// A table about disks: its curve and the order by it are disk traffic.
pub fn is_disk_table(cols: &[ColId]) -> bool {
    !cols.contains(&ColId::Cpu) && [ColId::Rd, ColId::Wr, ColId::IoRate].iter().any(|c| cols.contains(c))
}

pub fn render(app: &mut AmApp, m: &Moment, _window: &mut Window, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let width = app.table_w.get();
    let cols: Vec<ColId> = columns::fit(app.s.cols(), width);
    let disk_curve = is_disk_table(app.s.cols());
    let row_h = app.s.density.row_h();

    let page = app.body_rows.get().max(1);
    let start = app.scroll_top.min(m.vis.len());
    let shown = start..(start + page + 1).min(m.vis.len());
    let series = if cols.contains(&ColId::Graph) {
        let keys: Vec<Key> = shown.clone().map(|j| m.rows[m.vis[j].ix].key).collect();
        app.proc_series(&m.win, &keys)
    } else {
        Arc::default()
    };
    let c = Ctx {
        filter: Filter::parse(&app.filter),
        disk_curve,
        path: app.s.display.path && has_room_for_path(width),
        ncpu: m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32,
        me: m.snap.as_ref().map(|s| s.machine.me_uid),
        mem_total_kb: (m.frame.mtot as f64 * 1_048_576.0).max(1.0),
        series,
        t: t.clone(),
    };

    let mut body = div()
        .id("rows")
        .flex_1()
        .min_h_0()
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .pt(px(TOP))
        .child({
            let cell = app.body_rows.clone();
            canvas(move |b, _, _| cell.set(((f32::from(b.size.height) - TOP) / row_h).floor().max(1.0) as usize), |_, _, _, _| {}).absolute().inset_0()
        })
        .on_scroll_wheel(cx.listener(move |app, ev: &ScrollWheelEvent, _, cx| {
            let dy = f32::from(ev.delta.pixel_delta(px(row_h)).y);
            let lines = (dy / row_h).round() as isize;
            let lines = if lines == 0 && dy.abs() > 0.5 { dy.signum() as isize } else { lines };
            app.scroll_top = (app.scroll_top as isize - lines * 3).max(0) as usize;
            cx.notify();
        }));
    if let Some((title, text)) = nothing(app, m, &c.filter) {
        body = body.child(
            div()
                .px(px(PAD))
                .py(px(36. - TOP))
                .child(div().text_size(px(26.)).line_height(px(31.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(title))
                .child(div().mt(px(8.)).text_size(px(14.)).line_height(px(21.)).text_color(t.fg_muted).child(text)),
        );
    }
    for j in shown {
        body = body.child(row(app, m, j, &cols, row_h, &c, cx));
    }

    // its key opens a dropdown of the bar during a search too
    let menu = matches!(app.modal, Some(Modal::User | Modal::Sort));
    let bar = if (app.finding || !app.filter.is_empty()) && !menu { find_bar(app, m, cx) } else { bar(app, m, cx) };
    let measured = app.table_w.clone();
    div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(
            // the table's width, for `columns::fit` on the next frame
            canvas(
                move |b, window, _| {
                    let w = f32::from(b.size.width);
                    if (measured.get() - w).abs() > 0.5 {
                        measured.set(w);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(bar)
        .child(header(app, &cols, disk_curve, cx))
        .child(body)
        .into_any_element()
}

/// Every process of the moment, kernel threads included.
fn total(m: &Moment) -> u32 {
    m.frame.tasks[0] + m.frame.tasks[2]
}

/// How many of them a search or a user leaves; what has just ended is still drawn, not counted.
/// Nothing at a moment nobody recorded.
fn left(m: &Moment) -> String {
    if !counted(m) {
        return String::new();
    }
    let n = m.vis.iter().filter(|v| m.rows[v.ix].state != 'X').count();
    format!("{} of {}", format::group(n as u64), format::group(total(m) as u64))
}

/// Something is known about how many there were.
fn counted(m: &Moment) -> bool {
    m.have_rows && m.gone.is_none() && m.snap.is_some()
}

fn quiet(text: String, t: &Theme) -> Div {
    div().text_size(px(13.)).line_height(px(19.)).text_color(t.subtle).whitespace_nowrap().child(text)
}

fn bar(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let act = |a: Action| cx.listener(move |app: &mut AmApp, _: &ClickEvent, window, cx| app.apply(a.clone(), window, cx));
    let w = app.table_w.get();
    let (roomy, some) = (w <= 0. || w > 780., w <= 0. || w > 520.);
    let o = &app.s.display;

    let tables: Vec<_> = app
        .s
        .screens
        .iter()
        .enumerate()
        .map(|(i, sc)| {
            let on = i == app.s.screen;
            kit::text_button(("table", i), false, false, cx)
                .relative()
                .when(on, |d| d.text_color(t.strong).child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(t.strong)))
                .child(sc.name.clone())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.show_table(i, cx);
                }))
        })
        .collect();
    let [_, threads, kernel, running] = m.frame.tasks;
    let count = if app.user.is_some() {
        left(m)
    } else if !counted(m) {
        String::new()
    } else {
        let mut s = format!("{} processes", format::group(total(m) as u64));
        if kernel > 0 {
            s += &format!(", {} kernel", format::group(kernel as u64));
        }
        s + &format!(", {} threads, {running} running", format::group(threads as u64))
    };

    // whose
    let open = app.modal == Some(Modal::User);
    let users = (roomy || open).then(|| {
        let name = match app.user {
            None => "Everyone".to_string(),
            Some(u) => AmApp::user_name(m, u),
        };
        div().relative().flex_none().child(kit::text_button("users", open, true, cx).child(name).on_click(act(Action::UserMenu))).when(open, |d| {
            let items = app
                .user_list(m)
                .into_iter()
                .enumerate()
                .map(|(i, (uid, name, n))| app.menu_item(("user", i), i, name, n.to_string(), uid == app.user, cx).into_any_element())
                .collect();
            d.child(kit::menu(232., |c| c.right_0().top(px(32.)), items, cx))
        })
    });
    // in which order
    let open = app.modal == Some(Modal::Sort);
    let arrow = if app.s.invert { "↑" } else { "↓" };
    let order = div()
        .relative()
        .flex_none()
        .child(kit::text_button("order", open, true, cx).child(format!("{} {arrow}", app.s.sort.word())).on_click(act(Action::SortMenu)))
        .when(open, |d| {
            let mut items: Vec<AnyElement> = ORDERS
                .iter()
                .enumerate()
                .map(|(i, (c, name, key))| app.menu_item(("order", i), i, *name, *key, app.s.sort == *c, cx).into_any_element())
                .collect();
            items.push(kit::menu_rule(cx).into_any_element());
            items.push(app.menu_item("turn", ORDERS.len(), "Turn it over", "I", false, cx).into_any_element());
            d.child(kit::menu(232., |c| c.right_0().top(px(32.)), items, cx))
        });

    div()
        .h(px(BAR_H))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(12.))
        .pr(px(14.))
        .children(tables)
        .when(some, |d| {
            d.child(kit::text_button("columns", false, false, cx).child("+").tip(cx, |_, cx| kit::tooltip("Another set of columns", cx)).on_click(cx.listener(
                |app, _, window, cx| {
                    app.setup_tab = 2;
                    app.apply(Action::Setup, window, cx);
                },
            )))
        })
        .child(div().flex_1().min_w_0().px(px(10.)).child(kit::clipped(count, t.subtle).text_size(px(13.)).line_height(px(19.))))
        .when(!app.tags.is_empty(), |d| {
            d.child(kit::text_button("tagged", false, true, cx).child(format!("{} tagged", app.tags.len())).on_click(act(Action::UntagAll)))
        })
        .child(kit::text_button("tree", o.tree && app.user.is_none(), false, cx).child("Tree").on_click(act(Action::ToggleTree)))
        .when(roomy, |d| {
            d.child(kit::text_button("threads", !o.hide_threads, false, cx).child("Threads").on_click(act(Action::ToggleThreads)))
                .child(kit::text_button("kernel", !o.hide_kernel, false, cx).child("Kernel").on_click(act(Action::ToggleKernel)))
        })
        .children(users)
        .child(order)
        .child(kit::icon_button("find", "icons/search.svg", 16., false, cx).on_click(act(Action::Find)))
}

/// The search line. It stays while a search narrows the list, with a caret while typing.
fn find_bar(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let empty = app.filter.is_empty();
    let caret = || div().w(px(1.)).h(px(20.)).flex_none().bg(t.strong);
    div()
        .h(px(BAR_H))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(12.))
        .pr(px(14.))
        .child(
            div()
                .id("find-line")
                .flex_1()
                .min_w_0()
                .h_full()
                .pl(px(10.))
                .flex()
                .items_center()
                .overflow_hidden()
                .cursor_text()
                .text_size(px(18.))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .when(empty && app.finding, |d| d.child(caret()))
                .child(div().flex_none().text_color(if empty { t.subtle } else { t.strong }).child(if empty { "Which process?".to_string() } else { app.filter.clone() }))
                .when(!empty && app.finding, |d| d.child(caret().ml(px(1.))))
                .on_click(cx.listener(|app, _, window, cx| app.apply(Action::Find, window, cx))),
        )
        .child(quiet(left(m), &t).flex_none().pr(px(6.)))
        .child(
            kit::icon_button("find-close", "icons/close.svg", 16., false, cx).on_click(cx.listener(|app, _, window, cx| app.apply(Action::PromptCancel, window, cx))),
        )
}

fn header(app: &AmApp, cols: &[ColId], disk_curve: bool, cx: &mut Context<AmApp>) -> Div {
    let t = theme(cx).clone();
    let (strong, arrow) = (t.strong, if app.s.invert { " ↑" } else { " ↓" });
    div().h(px(HEAD_H + 1.)).flex_none().flex().items_center().gap(px(GAP)).px(px(PAD)).border_b_1().border_color(t.line).children(cols.iter().map(|&c| {
        let d = c.def();
        let on = app.s.sort == c;
        let name = if c == ColId::Graph { app.s.range.label().to_uppercase() } else { d.header.to_string() };
        // the curve orders by what it draws
        let by = match c {
            ColId::Graph if disk_curve => ColId::IoRate,
            ColId::Graph => ColId::Cpu,
            c => c,
        };
        let cell = div()
            .id(("head", c as usize))
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .when(d.right, |e| e.justify_end())
            .text_color(if on { t.strong } else { t.subtle })
            .hover(move |s| s.text_color(strong))
            .cursor_pointer()
            .child(mono(if on { format!("{name}{arrow}") } else { name }, 11., cx).flex_none())
            .on_click(cx.listener(move |app, _, _, cx| {
                if app.s.sort == by {
                    app.s.invert = !app.s.invert;
                } else {
                    app.s.sort = by;
                    app.s.invert = false;
                }
                app.screens_changed(cx);
            }));
        if d.width > 0.0 { cell.w(px(d.width)).flex_none() } else { cell.flex_1().min_w_0() }
    }))
}

/// What an empty list says.
fn nothing(app: &AmApp, m: &Moment, filter: &Filter) -> Option<(String, String)> {
    if let Some(b) = m.gone.filter(|_| m.vis.is_empty()) {
        let (title, text) = b.explain();
        return Some((title.into(), text));
    }
    let (title, text) = if !m.have_rows && m.now - m.t < 86400. {
        ("No processes at this moment".into(), "Nothing was recording them then.")
    } else if !m.have_rows {
        ("No processes this far back".into(), "They are kept for 24 hours, the loads for 7 days.")
    } else if m.snap.is_none() || !m.vis.is_empty() {
        return None;
    } else if matches!(filter, Filter::Bad) {
        ("This pattern is not complete".into(), "Esc clears the search. Without the ! it looks for the text as it is.")
    } else if !app.filter.is_empty() {
        (format!("No process matches {}", app.filter.trim()), "Esc clears the search. Start with ! to search by pattern.")
    } else {
        ("Nothing to show".into(), "The switches over the list hide every process.")
    };
    Some((title, text.to_string()))
}

fn row(app: &AmApp, m: &Moment, j: usize, cols: &[ColId], row_h: f32, c: &Ctx, cx: &mut Context<AmApp>) -> AnyElement {
    let t = &c.t;
    let o = &app.s.display;
    let v = &m.vis[j];
    let r = &m.rows[v.ix];
    let on = m.sel == Some(j);
    let tagged = if r.kind == Kind::Thread { app.tags.contains(&r.pid) } else { app.tags.contains(&r.owner_pid()) };
    let dim = r.kind == Kind::Kernel || (r.kind == Kind::Thread && o.thread_color) || (o.shadow && c.me.is_some_and(|u| u != r.uid));
    let hover = t.surface;
    let pid = r.pid;
    div()
        .id(("row", r.pid as u64 * 2 + (r.kind == Kind::Thread) as u64))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(GAP))
        .h(px(row_h))
        .px(px(PAD))
        .cursor_pointer()
        .when(on, |d| d.bg(t.line).child(div().absolute().right_0().top(px((row_h - 14.) / 2.)).w(px(2.)).h(px(14.)).bg(t.strong)))
        .when(!on, |d| d.when(tagged, |d| d.bg(t.surface_2)).hover(move |s| s.bg(hover)))
        .children(cols.iter().map(|&col| {
            if col == ColId::Cmd {
                return name_cell(m, r, v, on, dim, tagged, o.basename, c, cx);
            }
            let d = col.def();
            // a number longer than its column (a 7-digit pid) reaches into the gap, uncut
            let cell = div().w(px(d.width)).flex_none().flex().map(|e| if d.right { e.justify_end() } else { e.overflow_hidden() });
            if col == ColId::Graph {
                let color = if on { t.strong } else { t.subtle };
                return cell.children(curve(m, r, c).map(|vals| {
                    canvas(|_, _, _| {}, move |b, _, window, _| paint::line(window, &b, &vals, 1.0, Plot { top: 4.5, height: 14.0 }, color, 1.))
                        .w(px(d.width))
                        .h(px(22.))
                }));
            }
            let (text, tone) = value(app, m, r, v, col, c);
            let color = match tone {
                Tone::Quiet => t.subtle,
                _ if dim => t.subtle,
                Tone::Plain => t.fg,
                Tone::Hot => t.strong,
            };
            // words may be longer than their column
            if !d.right {
                return cell.child(kit::clipped(text, color).font_family(t.font_mono.clone()).text_size(px(12.)));
            }
            cell.child(mono(text, 12., cx).flex_none().text_color(color).when(tone == Tone::Hot, |d| d.font_weight(FontWeight::MEDIUM)))
        }))
        .on_click(cx.listener(move |app, ev: &ClickEvent, window, cx| {
            app.select_pid(pid, cx);
            if ev.click_count() >= 2 {
                app.apply(Action::Tab(DetailTab::Info), window, cx);
            }
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn name_cell(m: &Moment, r: &ProcRow, v: &VisRow, on: bool, dim: bool, tagged: bool, stand_out: bool, c: &Ctx, cx: &mut Context<AmApp>) -> Div {
    let t = &c.t;
    let ended = r.kind != Kind::Thread && m.old_keys.contains(&r.key);
    let new = !ended && m.new_keys.contains(&r.key);
    let color = if dim {
        t.subtle
    } else if on {
        t.strong
    } else if stand_out {
        t.fg
    } else {
        t.fg_muted
    };
    let name = r.name.to_string();
    let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    if ended {
        marks.push((0..name.len(), HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: Some(t.subtle) }), ..Default::default() }));
    } else if let Some(hit) = c.filter.hit(&name) {
        let underline = Some(UnderlineStyle { thickness: px(1.), color: Some(t.strong), wavy: false });
        marks.push((hit, HighlightStyle { color: Some(t.strong), underline, ..Default::default() }));
    }
    let (path, args) = command(r);
    let args = if v.inside > 0 { format!("and {} inside", v.inside) } else { args.to_string() };
    let pid = r.pid;
    let strong = t.strong;
    let with_path = c.path && !path.is_empty();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(13.))
        .line_height(px(20.))
        .when(!v.rail.is_empty(), |d| {
            d.child(
                mono(v.rail.clone(), 13., cx).line_height(px(22.)).id(("fold", pid as u64)).flex_none().text_color(t.line_3).when(v.has_kids, |d| {
                    d.hover(move |s| s.text_color(strong)).on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        if !app.collapsed.remove(&pid) {
                            app.collapsed.insert(pid);
                        }
                        cx.notify();
                    }))
                }),
            )
        })
        .when(tagged || new, |d| {
            d.child(div().size(px(5.)).mr(px(7.)).flex_none().bg(t.strong).when(!tagged, |d| d.rounded(px(2.5))))
        })
        .child(div().flex_none().text_color(color).child(StyledText::new(name).with_highlights(marks)))
        .when(!args.is_empty(), |d| d.child(kit::clipped(args, t.subtle).ml(px(8.)).text_size(px(12.))))
        .when(with_path, |d| d.child(kit::clipped(path.to_string(), t.line_3).ml(px(8.)).font_family(t.font_mono.clone()).text_size(px(12.))))
}

/// (the program's path as it was started, its arguments); nothing for threads.
fn command(r: &ProcRow) -> (&str, &str) {
    if r.kind != Kind::Proc {
        return ("", "");
    }
    let (first, rest) = r.cmd.split_once(' ').unwrap_or((&r.cmd, ""));
    (if first.contains('/') { first } else { "" }, rest.trim())
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    /// Zeros and columns that only identify.
    Quiet,
    Hot,
}

fn value(app: &AmApp, m: &Moment, r: &ProcRow, v: &VisRow, col: ColId, c: &Ctx) -> (String, Tone) {
    use Tone::{Hot, Plain, Quiet};
    let some = |s: String| {
        let tone = if matches!(s.as_str(), "0" | "0.0" | "—") { Quiet } else { Plain };
        (s, tone)
    };
    let none = || ("—".to_string(), Quiet);
    // what a folded branch adds up
    let l = v.load(&m.rows);
    let size = |kb: u64| if kb == 0 { "—".to_string() } else { format::kib(kb as f64) };
    let all = |b: u64| if b == 0 { "0".to_string() } else { format::bytes(b as f64) };
    match col {
        ColId::Pid => (r.pid.to_string(), Quiet),
        ColId::Ppid => (r.ppid.to_string(), Quiet),
        ColId::User => (r.user.to_string(), Quiet),
        ColId::Pri => (if r.prio < 0 { "RT".into() } else { r.prio.to_string() }, Quiet),
        ColId::Ni => (r.nice.to_string(), Quiet),
        ColId::Virt => (size(r.virt_kb), Quiet),
        ColId::Shr => (size(r.shr_kb), Quiet),
        ColId::Res => some(size(l.rss_kb)),
        ColId::S => (r.state.to_string(), if matches!(r.state, 'S' | 'I') { Quiet } else { Plain }),
        ColId::Cpu => {
            let s = format::percent(if app.s.display.irix { l.cpu } else { l.cpu / c.ncpu });
            if l.cpu >= 50. && app.s.display.large { (s, Hot) } else { some(s) }
        }
        ColId::Mem => some(format!("{:.1}", l.rss_kb as f64 / c.mem_total_kb * 100.0)),
        ColId::Time => (format::cputime(r.time_s), Quiet),
        ColId::Start => (format::start(r.start_t, m.t), Quiet),
        ColId::Thr => (r.threads.to_string(), Quiet),
        // the kernel tells it only for one's own processes
        ColId::Gpu if l.gpu < 0.05 && c.me != Some(r.uid) => none(),
        ColId::Gpu => some(format::percent(l.gpu)),
        ColId::Net => none(),
        ColId::Iop => (r.ioprio.as_ref().map(IoPrio::words).unwrap_or_else(|| "—".into()), Quiet),
        ColId::IoRate => some(format::percent(l.io_rate)),
        ColId::Rd => some(format::percent(l.rd_rate)),
        ColId::Wr => some(format::percent(l.wr_rate)),
        ColId::IoRead => some(all(r.rd_bytes)),
        ColId::IoWrite => some(all(r.wr_bytes)),
        ColId::IoWait => some(format!("{:.1}", r.iowait)),
        ColId::Unit => (r.unit.as_ref().map(|u| u.to_string()).unwrap_or_else(|| "—".into()), Quiet),
        ColId::Graph | ColId::Cmd => (String::new(), Quiet),
    }
}

/// The last stretch of the range up to the cursor, 0…1, on a root scale so that small loads
/// show; `None` for a process that did nothing.
fn curve(m: &Moment, r: &ProcRow, c: &Ctx) -> Option<Vec<f32>> {
    let s = c.series.get(&r.key).filter(|_| r.kind != Kind::Thread)?;
    let (vals, full, floor) = if c.disk_curve { (&s.disk, 60., 0.02) } else { (&s.cpu, 130., 0.05) };
    let step = (m.win.n / 60).max(1);
    let at = |k: usize| {
        let i = m.idx.checked_sub((CURVE_N - 1 - k) * step)?;
        // it did not run yet, but the machine did: a zero, not a hole
        let ran = m.series.cpu.get(i).is_some_and(|v| v.is_finite());
        vals.get(i).copied().filter(|v| v.is_finite()).or(ran.then_some(0.))
    };
    let out: Vec<f32> = (0..CURVE_N).map(|k| at(k).unwrap_or(f32::NAN)).collect();
    (paint::max_of(&out, 0.) >= floor).then(|| out.into_iter().map(|v| if v.is_finite() { (v / full).sqrt().min(1.) } else { v }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_about_disks() {
        let s = columns::default_screens();
        assert!(!is_disk_table(&s[0].cols) && is_disk_table(&s[1].cols));
        assert!(!is_disk_table(&[ColId::Cmd, ColId::Pid]));
    }
}
