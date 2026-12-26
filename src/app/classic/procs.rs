//! The classic design: screen tabs, view chips, the process table (header, rows) and its
//! legend line.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, ClickEvent, Context, FontWeight, Hsla, ScrollWheelEvent, Window, canvas, div, prelude::*, px};

use super::super::{AmApp, Moment};
use super::kit::{self, keycap, mono};
use super::{knows, paint, text};
use crate::columns::ColId;
use crate::format;
use crate::history::ProcSeries;
use crate::keymap::{Action, DetailTab};
use crate::model::{Key, Kind, ProcRow};
use crate::theme::{alpha, theme};

pub const ROW_H: f32 = 22.;

fn chip(id: &'static str, key: &str, text: String, on: bool, cx: &Context<AmApp>) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx);
    let s2 = t.surface_2;
    div()
        .id(id)
        .h(px(24.))
        .px(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .border_1()
        .border_color(if on { t.accent } else { t.line })
        .text_color(if on { t.fg } else { t.fg_muted })
        .font_family(t.font_sans.clone())
        .text_size(px(11.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(s2))
        .child(keycap(key.to_string(), cx).h(px(14.)).min_w(px(14.)).text_size(px(9.)))
        .child(text)
}

pub fn render(app: &mut AmApp, m: &Moment, _window: &mut Window, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let cols: Vec<ColId> = text::fit(app.s.cols(), app.table_w.get());
    let o = app.s.display.clone();
    let ncpu = m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32;
    let me = m.snap.as_ref().map(|s| s.machine.me_uid);
    let mem_total_kb = (m.frame.mtot as f64 * 1_048_576.0).max(1.0);

    // ── screens + chips ──
    let screens = app.s.screens.iter().enumerate().map(|(i, sc)| {
        let on = i == app.s.screen;
        div()
            .id(("screen", i))
            .px(px(12.))
            .flex()
            .items_center()
            .border_b_2()
            .border_color(if on { t.accent } else { gpui::transparent_black() })
            .when(on, |d| d.bg(t.surface_2))
            .text_color(if on { t.fg } else { t.fg_muted })
            .font_family(t.font_sans.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(12.))
            .cursor_pointer()
            .child(sc.name.clone())
            .on_click(cx.listener(move |app, _, _, cx| app.show_table(i, cx)))
    });
    let by_pattern = app.filter.trim().len() > 1 && app.filter.trim().starts_with('!');
    let sort_h = text::def(app.s.sort).header;
    let follow_name = app.follow.and_then(|p| m.rows.iter().find(|r| r.pid == p)).map(|r| r.name.to_string());
    let user_name = app.user.map(|u| m.rows.iter().find(|r| r.uid == u).map(|r| r.user.to_string()).unwrap_or_else(|| u.to_string()));
    let chips = div()
        .flex()
        .items_center()
        .gap(px(4.))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(chip("c-tree", "t", "tree".into(), o.tree, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::ToggleTree, w, cx))))
        .child(chip("c-thr", "H", "threads".into(), !o.hide_threads, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::ToggleThreads, w, cx))))
        .child(chip("c-k", "K", "kernel".into(), !o.hide_kernel, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::ToggleKernel, w, cx))))
        .child(
            chip("c-user", "u", format!("user: {}", user_name.clone().unwrap_or_else(|| "all".into())), user_name.is_some(), cx)
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::UserMenu, w, cx))),
        )
        .child(
            chip("c-sort", "F6", format!("sort: {sort_h}{}", if app.s.invert { " ▲" } else { " ▼" }), true, cx)
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::SortMenu, w, cx))),
        )
        .child(
            chip("c-follow", "F", follow_name.map(|n| format!("following {n}")).unwrap_or_else(|| "follow".into()), app.follow.is_some(), cx)
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Follow, w, cx))),
        )
        .child(
            chip("c-tags", "U", if app.tags.is_empty() { "tags".into() } else { format!("{} tagged", app.tags.len()) }, !app.tags.is_empty(), cx)
                .on_click(cx.listener(|app, _, w, cx| app.apply(Action::UntagAll, w, cx))),
        )
        .child(
            chip(
                "c-filter",
                "\\",
                if app.filter.is_empty() {
                    "search".into()
                } else {
                    format!("{}{}", if by_pattern { "regex: " } else { "search: " }, app.filter.trim_start_matches('!'))
                },
                !app.filter.is_empty(),
                cx,
            )
            .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Find, w, cx))),
        );
    let [procs, thr, kthr, running] = m.frame.tasks;
    let info = format!("{} shown · {procs} tasks, {thr} thr, {kthr} kthr; {} running", m.vis.len(), running.max(1));
    let tabs_row = div()
        .flex()
        .h(px(34.))
        .flex_none()
        .border_t_1()
        .border_b_1()
        .border_color(t.line)
        .pl(px(8.))
        .children(screens)
        .child(div().flex().items_center().pl(px(4.)).pr(px(10.)).child(keycap("Tab", cx)))
        .child(chips)
        .child(div().flex().items_center().px(px(14.)).child(mono(info, 10.5, cx).text_color(t.fg_muted)));

    // ── header ──
    let header = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(24.))
        .flex_none()
        .min_w_0()
        .overflow_hidden()
        .pr(px(14.))
        .border_b_1()
        .border_color(t.line)
        .child(div().w(px(10.)).flex_none())
        .children(cols.iter().map(|c| {
            let d = text::def(*c);
            let on = app.s.sort == *c;
            let words = match c {
                ColId::Graph => format!("CPU · {}", app.s.range.label()),
                _ => d.header.to_string(),
            };
            let words = format!("{words}{}", if on { if app.s.invert { " ▲" } else { " ▼" } } else { "" });
            let c = *c;
            let cell = div()
                .id(("head", c as usize))
                .h(px(20.))
                .px(px(3.))
                .flex()
                .items_center()
                .when(d.right, |e| e.justify_end())
                .when(on, |e| e.bg(t.accent).text_color(t.on_accent))
                .when(!on, |e| e.text_color(t.fg_muted))
                .font_family(t.font_mono.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.))
                .whitespace_nowrap()
                .overflow_hidden()
                .cursor_pointer()
                .child(words)
                .on_click(cx.listener(move |app, _, _, cx| {
                    if app.s.sort == c {
                        app.s.invert = !app.s.invert;
                    } else {
                        app.s.sort = c;
                        app.s.invert = false;
                    }
                    app.screens_changed(cx);
                }));
            if d.width > 0.0 { cell.w(px(d.width)).flex_none() } else { cell.flex_1().min_w_0() }
        }));

    // ── rows ──
    let page = app.body_rows.get().max(1);
    let start = app.scroll_top.min(m.vis.len());
    let end = (start + page + 1).min(m.vis.len());
    let shown: Vec<usize> = (start..end).collect();
    let pseries: Arc<HashMap<Key, ProcSeries>> = if cols.contains(&ColId::Graph) {
        let keys: Vec<Key> = shown.iter().map(|j| m.rows[m.vis[*j].ix].key).collect();
        app.proc_series(&m.win, &keys)
    } else {
        Arc::new(HashMap::new())
    };
    let frac = m.frac();
    let mut body = div()
        .id("rows")
        .flex_1()
        .min_h_0()
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child({
            let cell = app.body_rows.clone();
            canvas(move |b, _, _| cell.set((f32::from(b.size.height) / ROW_H).floor().max(1.0) as usize), |_, _, _, _| {}).absolute().inset_0()
        })
        .on_scroll_wheel(cx.listener(|app, ev: &ScrollWheelEvent, _, cx| {
            let dy = f32::from(ev.delta.pixel_delta(px(ROW_H)).y);
            let lines = (dy / ROW_H).round() as isize;
            let lines = if lines == 0 && dy.abs() > 0.5 { dy.signum() as isize } else { lines };
            app.scroll_top = (app.scroll_top as isize - lines * 3).max(0) as usize;
            cx.notify();
        }));
    if !m.have_rows {
        body = body.child(
            div()
                .p(px(40.))
                .flex()
                .justify_center()
                .text_color(t.fg_muted)
                .font_family(t.font_sans.clone())
                .text_size(px(12.))
                .child(match &m.gone {
                    Some(b) => {
                        let (title, why) = b.explain();
                        format!("{title}. {why}")
                    }
                    None => "No process data this far back — per-process history covers the last 24 h (2 s for the last hour).".into(),
                }),
        );
    } else if m.vis.is_empty() {
        body = body.child(
            div()
                .p(px(40.))
                .flex()
                .justify_center()
                .text_color(t.fg_muted)
                .font_family(t.font_sans.clone())
                .text_size(px(12.))
                .child("No processes match. Esc clears the filter."),
        );
    }
    for j in shown {
        let v = &m.vis[j];
        let r = &m.rows[v.ix];
        let on = m.sel == Some(j);
        let is_old = m.old_keys.contains(&r.key) && r.kind != Kind::Thread;
        let is_new = !is_old && m.new_keys.contains(&r.key);
        let tagged = app.tags.contains(&r.owner_pid()) && r.kind != Kind::Thread || app.tags.contains(&r.pid);
        let (bg, bar) = if on {
            (t.surface_2, t.accent)
        } else if is_old {
            (alpha(t.err, 0.10), t.err)
        } else if is_new {
            (alpha(t.ok, 0.10), t.ok)
        } else {
            (gpui::transparent_black(), gpui::transparent_black())
        };
        let shadow = o.shadow && me.is_some_and(|u| u != r.uid);
        let mut row = div()
            .id(("row", r.pid as u64 * 2 + (r.kind == Kind::Thread) as u64))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(ROW_H))
            .pr(px(14.))
            .border_l_2()
            .border_color(bar)
            .bg(bg)
            .when(shadow, |d| d.opacity(0.45))
            .cursor_pointer()
            .child(div().w(px(8.)).flex_none());
        for c in &cols {
            let d = text::def(*c);
            let cell = cell(app, m, r, v, *c, tagged, on, ncpu, mem_total_kb, &pseries, frac, cx);
            let cell = div().h_full().flex().items_center().overflow_hidden().child(cell);
            let cell = if d.width > 0.0 { cell.w(px(d.width)).flex_none().when(d.right, |e| e.justify_end()) } else { cell.flex_1().min_w_0() };
            row = row.child(cell);
        }
        let pid = r.pid;
        row = row.on_click(cx.listener(move |app, ev: &ClickEvent, window, cx| {
            app.select_pid(pid, cx);
            if ev.click_count() >= 2 {
                app.apply(Action::Tab(DetailTab::Info), window, cx);
            }
        }));
        body = body.child(row);
    }

    // ── legend ──
    let legend = div()
        .flex()
        .items_center()
        .gap(px(14.))
        .h(px(22.))
        .flex_none()
        .px(px(14.))
        .border_t_1()
        .border_color(t.line)
        .font_family(t.font_mono.clone())
        .text_size(px(10.))
        .text_color(t.fg_muted)
        .whitespace_nowrap()
        .overflow_hidden()
        .child(div().flex().gap(px(4.)).child("table at").child(div().text_color(t.fg).child(if m.live {
            "now".to_string()
        } else {
            format::clock(m.t, app.s.range.clock())
        })))
        .child(div().flex().items_center().gap(px(5.)).child(div().w(px(2.)).h(px(10.)).bg(t.ok)).child("started near cursor"))
        .child(div().flex().items_center().gap(px(5.)).child(div().w(px(2.)).h(px(10.)).bg(t.err)).child("exiting"))
        .child(div().flex().items_center().gap(px(5.)).child(div().text_color(t.accent).child("●")).child("tagged"))
        .child(div().flex().items_center().gap(px(5.)).child(div().text_color(t.info).child("name")).child("thread"))
        .child(
            div()
                .flex()
                .child("S: ")
                .child(div().text_color(t.ok).child("R"))
                .child(" run · S sleep · ")
                .child(div().text_color(t.err).child("D"))
                .child(" disk · ")
                .child(div().text_color(t.warn).child("T"))
                .child(" stopped · I idle"),
        )
        .child(kit::spacer())
        .child("click row to select · double-click opens info · click ├─ to fold");

    let width = app.table_w.clone();
    div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(
            // the table's width, for `text::fit` on the next frame
            canvas(
                move |b, window, _| {
                    let w = f32::from(b.size.width);
                    if (width.get() - w).abs() > 0.5 {
                        width.set(w);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(tabs_row)
        .child(header)
        .child(body)
        .child(legend)
        .into_any_element()
}

fn big(kb: f64, large: bool, t: &crate::theme::Theme) -> (Hsla, FontWeight) {
    if !large {
        return (t.fg, FontWeight::NORMAL);
    }
    if kb >= 1_048_576.0 {
        (t.fg, FontWeight::SEMIBOLD)
    } else if kb >= 1024.0 {
        (t.fg, FontWeight::NORMAL)
    } else {
        (t.fg_muted, FontWeight::NORMAL)
    }
}

#[allow(clippy::too_many_arguments)]
fn cell(
    app: &AmApp,
    m: &Moment,
    r: &ProcRow,
    v: &crate::table::VisRow,
    c: ColId,
    tagged: bool,
    selected: bool,
    ncpu: f32,
    mem_total_kb: f64,
    pseries: &HashMap<Key, ProcSeries>,
    frac: f32,
    cx: &mut Context<AmApp>,
) -> AnyElement {
    let t = theme(cx).clone();
    let o = &app.s.display;
    // a folded branch, or every parent when asked, shows the sum of what is inside
    let sum = v.load(&m.rows);
    let share = sum.cpu > r.cpu || sum.rss_kb > r.rss_kb;
    let known = share || knows(m, r);
    let me = m.snap.as_ref().map(|s| s.machine.me_uid);
    let kernel = r.kind == Kind::Kernel;
    let cell = |s: String, color: Hsla, weight: FontWeight| -> AnyElement {
        div()
            .px(px(3.))
            .font_family(t.font_mono.clone())
            .text_size(px(11.5))
            .font_weight(weight)
            .text_color(if tagged { t.accent } else { color })
            .whitespace_nowrap()
            .child(s)
            .into_any_element()
    };
    let n = FontWeight::NORMAL;
    match c {
        ColId::Pid => cell(r.pid.to_string(), t.fg_muted, n),
        ColId::Ppid => cell(r.ppid.to_string(), t.fg_muted, n),
        ColId::User => cell(r.user.to_string(), if Some(r.uid) == me { t.fg } else { t.fg_muted }, n),
        ColId::Pri => cell(if r.prio < 0 { "RT".into() } else { r.prio.to_string() }, t.fg_muted, n),
        ColId::Ni => cell(r.nice.to_string(), if r.nice < 0 { t.accent } else { t.fg_muted }, n),
        ColId::Virt | ColId::Res | ColId::Shr => {
            let kb = match c {
                ColId::Virt => r.virt_kb,
                ColId::Res => sum.rss_kb,
                _ => r.shr_kb,
            } as f64;
            if kernel {
                cell("0".into(), t.fg_muted, n)
            } else {
                let (col, w) = big(kb, o.large, &t);
                cell(format::kib(kb), col, w)
            }
        }
        ColId::S => {
            let col = match r.state {
                'R' => t.ok,
                'D' | 'X' | 'Z' => t.err,
                'T' | 't' => t.warn,
                _ => t.fg_muted,
            };
            cell(r.state.to_string(), col, n)
        }
        ColId::Cpu => {
            let v = if o.irix { sum.cpu } else { sum.cpu / ncpu };
            cell(format!("{v:.1}"), if sum.cpu > 0.05 { t.fg } else { t.fg_muted }, n)
        }
        ColId::Graph => {
            let key = if r.kind == Kind::Thread { 0 } else { r.key };
            let vals = pseries.get(&key).map(|s| s.cpu.clone()).unwrap_or_default();
            let mx = paint::max_of(&vals, 1.0);
            div()
                .w(px(108.))
                .child(paint::sparkline(vals, mx, 16., if selected { t.accent } else { t.ctx }, 1.2, Some((frac, alpha(t.fg, 0.45)))))
                .into_any_element()
        }
        ColId::Mem => cell(format!("{:.1}", sum.rss_kb as f64 / mem_total_kb * 100.0), t.fg, n),
        ColId::Time => cell(text::cputime(r.time_s), if r.time_s > 3600.0 { t.fg } else { t.fg_muted }, n),
        ColId::Start => cell(text::start(r.start_t, m.t), t.fg_muted, n),
        ColId::Thr => cell(r.threads.to_string(), t.fg_muted, n),
        ColId::Gpu => {
            if sum.gpu > 0.05 {
                cell(format!("{:.1}", sum.gpu), t.fg, n)
            } else {
                cell("—".into(), t.fg_muted, n)
            }
        }
        ColId::Net => cell("—".into(), t.fg_muted, n),
        ColId::Iop => cell(r.ioprio.map(|p| p.short()).unwrap_or_else(|| "—".into()), t.fg_muted, n),
        ColId::IoRate | ColId::Rd | ColId::Wr => {
            let v = match c {
                ColId::IoRate => sum.io_rate,
                ColId::Rd => sum.rd_rate,
                _ => sum.wr_rate,
            };
            if v > 0.05 {
                cell(format!("{} M/s", text::rate(v as f64)), t.fg, n)
            } else {
                cell(if known { "0" } else { "—" }.into(), t.fg_muted, n)
            }
        }
        ColId::Unit => cell(r.unit.as_deref().unwrap_or("—").to_string(), t.fg_muted, n),
        ColId::IoRead | ColId::IoWrite => {
            let b = if c == ColId::IoRead { r.rd_bytes } else { r.wr_bytes };
            if b > 1024 { cell(format::bytes(b as f64), t.fg, n) } else { cell(if known { "0" } else { "—" }.into(), t.fg_muted, n) }
        }
        ColId::IoWait => cell(format!("{:.1}", r.iowait), if r.iowait > 5.0 { t.warn } else { t.fg_muted }, n),
        ColId::Cmd => {
            let thread = r.kind == Kind::Thread;
            let full: String = if thread || kernel { format::one_line(&r.name).into_owned() } else { format::one_line(&r.cmd).into_owned() };
            let (first, rest) = match full.find(' ') {
                Some(i) => (full[..i].to_string(), full[i..].to_string()),
                None => (full.clone(), String::new()),
            };
            let (dir, first) = if !thread && first.contains('/') {
                let i = first.rfind('/').unwrap();
                (if o.path { first[..=i].to_string() } else { String::new() }, first[i + 1..].to_string())
            } else {
                (String::new(), first)
            };
            let fc = if tagged {
                t.accent
            } else if thread && o.thread_color {
                t.info
            } else if o.basename {
                t.fg
            } else {
                t.fg_muted
            };
            let fw = if o.basename && !thread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
            let has_kids = v.has_kids;
            let pid = r.pid;
            div()
                .flex()
                .min_w_0()
                .px(px(3.))
                .font_family(t.font_mono.clone())
                .text_size(px(11.5))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(div().id(("fold", pid as u64)).flex_none().text_color(t.ctx).child(text::prefix(&v.rail, v.has_kids, v.has_kids && app.collapsed.contains(&pid))).on_click(cx.listener(move |app, _, _, cx| {
                    if has_kids {
                        if !app.collapsed.remove(&pid) {
                            app.collapsed.insert(pid);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                })))
                .when(tagged, |d| d.child(div().flex_none().text_color(t.accent).child("● ")))
                .when(!dir.is_empty(), |d| d.child(div().flex_none().text_color(t.fg_muted).child(dir)))
                .child(div().flex_none().text_color(fc).font_weight(fw).child(first))
                .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(if tagged { t.accent } else { t.fg_muted }).child(rest))
                .into_any_element()
        }
    }
}
