//! The classic design's panel of the selected process: info with cpu/memory over the range, open
//! files, environment, strace, file locks, cpu affinity, i/o priority, and the actions.

use gpui::{AnyElement, Context, Div, FontWeight, canvas, div, prelude::*, px, relative};

use super::super::detail::{go_to, name_of, waits};
use super::super::{AmApp, Moment};
use super::kit::{self, keycap, label, mono, sans};
use super::paint::{self, Plot};
use super::{knows, text};
use crate::format;
use crate::keymap::{Action, DetailTab};
use crate::model::{Kind, ProcRow};
use crate::sys::act;
use crate::theme::{alpha, theme};

const W: f32 = 384.;

fn small_button(
    id: impl Into<gpui::ElementId>,
    key: Option<&str>,
    text: impl Into<gpui::SharedString>,
    color: gpui::Hsla,
    cx: &Context<AmApp>,
) -> gpui::Stateful<Div> {
    let t = theme(cx);
    let s2 = t.surface_2;
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .border_1()
        .border_color(t.line)
        .text_color(color)
        .font_family(t.font_sans.clone())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.5))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(s2))
        .when_some(key, |d, k| d.child(keycap(k.to_string(), cx)))
        .child(text.into())
}

/// The name of a tab and its key.
fn tab_words(tab: DetailTab) -> (&'static str, &'static str) {
    match tab {
        DetailTab::Info => ("Info", "⏎"),
        DetailTab::Files => ("Files", "l"),
        DetailTab::Env => ("Env", "e"),
        DetailTab::Trace => ("strace", "s"),
        DetailTab::Locks => ("Locks", "x"),
        DetailTab::Affinity => ("Affinity", "a"),
        DetailTab::Io => ("I/O", "I"),
    }
}

pub fn render(app: &mut AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let Some(r) = m.sel_row().cloned() else {
        return div()
            .w(px(W))
            .flex_none()
            .border_l_1()
            .border_color(t.line)
            .p(px(14.))
            .child(
                div().font_family(t.font_sans.clone()).text_size(px(12.)).text_color(t.fg_muted).child(match app.sel.filter(|_| !m.live && m.have_rows) {
                    Some(pid) => format!("{} was not running at this moment.", name_of(app, m, pid)),
                    None => "No process selected.".into(),
                }),
            )
            .into_any_element();
    };
    let thread = r.kind == Kind::Thread;
    let owner = r.owner_pid();
    let cmd_line = if thread {
        let parent = m.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.name.to_string()).unwrap_or_default();
        format!("thread of {parent} (pid {})", r.ppid)
    } else {
        format::one_line(&r.cmd).into_owned()
    };

    let tabs = div().px(px(14.)).child(div().flex().justify_between().border_b_1().border_color(t.line).children(DetailTab::ALL.iter().map(|tab| {
        let on = app.dtab == *tab;
        let (name, key) = tab_words(*tab);
        let tab = *tab;
        div()
            .id(("dtab", tab as usize))
            .h(px(30.))
            .px(px(5.))
            .flex()
            .items_center()
            .gap(px(4.))
            .border_b_2()
            .border_color(if on { t.accent } else { gpui::transparent_black() })
            .text_color(if on { t.fg } else { t.fg_muted })
            .font_family(t.font_sans.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.))
            .cursor_pointer()
            .child(name)
            .child(mono(key, 9., cx).text_color(t.fg_muted))
            .on_click(cx.listener(move |app, _, window, cx| app.apply(Action::Tab(tab), window, cx)))
    })));

    let body: AnyElement = match app.dtab {
        DetailTab::Info => info(app, m, &r, cx),
        DetailTab::Files => files(app, owner, m.live, cx),
        DetailTab::Env => env(app, owner, r.kind == Kind::Kernel, cx),
        DetailTab::Trace => trace(app, owner, r.kind == Kind::Kernel, cx),
        DetailTab::Locks => locks(app, m, owner, cx),
        DetailTab::Affinity => affinity(app, m, owner, cx),
        DetailTab::Io => io(app, owner, cx),
    };

    let tagged = app.tags.contains(&owner);
    let following = app.follow == Some(r.pid);
    let actions = div().px(px(14.)).pb(px(12.)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .border_t_1()
            .border_color(t.line)
            .pt(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(small_button("nice-", Some("F7"), "nice −", t.fg, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Nice(-1), w, cx))))
                    .child(mono(r.nice.to_string(), 13., cx).font_weight(FontWeight::MEDIUM).min_w(px(28.)).flex().justify_center())
                    .child(small_button("nice+", Some("F8"), "nice +", t.fg, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Nice(1), w, cx))))
                    .child(kit::spacer())
                    .child(small_button("kill", Some("F9"), "signal…", t.err, cx).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Kill, w, cx)))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(small_button("tag", Some("Space"), if tagged { "untag" } else { "tag" }, t.fg, cx).on_click(cx.listener(move |app, _, _, cx| {
                        if !app.tags.remove(&owner) {
                            app.tags.insert(owner);
                        }
                        cx.notify();
                    })))
                    .child(
                        small_button("follow", Some("F"), if following { "unfollow" } else { "follow" }, t.fg, cx)
                            .on_click(cx.listener(|app, _, w, cx| app.apply(Action::Follow, w, cx))),
                    ),
            ),
    );

    div()
        .w(px(W))
        .flex_none()
        .border_l_1()
        .border_color(t.line)
        .flex()
        .flex_col()
        .min_h_0()
        .child(
            div()
                .pt(px(12.))
                .px(px(14.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(10.))
                        .child(mono(r.name.to_string(), 15., cx).font_weight(FontWeight::SEMIBOLD))
                        .child(mono(format!("{} {}", if thread { "tid" } else { "pid" }, r.pid), 11., cx).text_color(t.fg_muted)),
                )
                .child(
                    div()
                        .font_family(t.font_mono.clone())
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(t.fg_muted)
                        .max_h(px(46.))
                        .overflow_hidden()
                        .child(cmd_line),
                ),
        )
        .child(tabs)
        .child(div().id("detail-body").flex_1().min_h_0().overflow_y_scroll().px(px(14.)).py(px(12.)).child(body))
        .child(actions)
        .into_any_element()
}

fn info(app: &mut AmApp, m: &Moment, r: &ProcRow, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let key = if r.kind == Kind::Thread { m.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.key).unwrap_or(0) } else { r.key };
    let ps = app.proc_series(&m.win, &[key]).get(&key).cloned().unwrap_or_default();
    let cpu = ps.cpu.clone();
    let mem = ps.mem.clone();
    let cmax = paint::max_of(&cpu, 1.0);
    let mmax = paint::max_of(&mem, 0.0);
    let frac = m.frac();
    let (accent, line, fg) = (t.accent, t.line, t.fg);
    let cpu_chart = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let plot = Plot { top: 1.0, height: 52.0 };
            paint::hline(window, &b, 53.5, line, false);
            paint::area(window, &b, &cpu, cmax, plot, alpha(accent, 0.12));
            paint::line(window, &b, &cpu, cmax, plot, accent, 1.5);
            paint::vline(window, &b, frac, alpha(fg, 0.7));
        },
    )
    .w_full()
    .h(px(54.));
    let mem_chart = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let plot = Plot { top: 1.0, height: 28.0 };
            paint::hline(window, &b, 29.5, line, false);
            paint::line(window, &b, &mem, mmax.max(1e-6), plot, fg, 1.3);
            paint::vline(window, &b, frac, alpha(fg, 0.7));
        },
    )
    .w_full()
    .h(px(30.));

    let (sc, sn) = match r.state {
        'R' => (t.ok, "running"),
        'S' => (t.fg_muted, "sleeping"),
        'D' => (t.err, "disk sleep"),
        'T' | 't' => (t.warn, "stopped"),
        'I' => (t.fg_muted, "idle"),
        'Z' => (t.err, "zombie"),
        'X' => (t.err, "exited"),
        _ => (t.fg_muted, "?"),
    };
    let parent = m.rows.iter().find(|x| x.pid == r.ppid).map(|p| (p.pid, format!("{} · {}", p.name, p.pid)));
    let ncpu = m.snap.as_ref().map(|s| s.machine.ncpu).unwrap_or(1).max(1) as f32;
    let irix = app.s.display.irix;
    let mem_total_kb = (m.frame.mtot as f64 * 1_048_576.0).max(1.0);
    let el = (m.t - r.start_t).max(0.0);
    let start = text::started(r.start_t, m.t);
    // the kernel tells some things only about one's own processes
    let own = |v: String| if knows(m, r) { v } else { "—".into() };
    let kernel = r.kind == Kind::Kernel;
    let kvs: Vec<(&str, String)> = vec![
        ("user", r.user.to_string()),
        ("threads", r.threads.to_string()),
        ("started", start),
        ("elapsed", text::elapsed(el)),
        ("nice / pri", format!("{} / {}", r.nice, if r.prio < 0 { "RT".into() } else { r.prio.to_string() })),
        ("cpu", if irix { format!("{:.1}% of 1 core", r.cpu) } else { format!("{:.1}% of all", r.cpu / ncpu) }),
        ("time+", text::cputime(r.time_s)),
        ("res / virt", if kernel { "—".into() } else { format!("{} / {}", format::kib(r.rss_kb as f64), format::kib(r.virt_kb as f64)) }),
        ("mem", format!("{:.1}%", r.rss_kb as f64 / mem_total_kb * 100.0)),
        ("read / write", if knows(m, r) || r.rd_bytes + r.wr_bytes > 0 { format!("{} / {}", format::bytes(r.rd_bytes as f64), format::bytes(r.wr_bytes as f64)) } else { "—".into() }),
        ("disk now", own(format!("{} MB/s", text::rate(r.io_rate as f64)))),
        ("net now", "— (not tracked per process)".into()),
        ("gpu", own(format!("{:.1}%", r.gpu))),
        ("io prio", r.ioprio.map(|p| p.short()).unwrap_or_else(|| "—".into())),
        ("iowait", waits(r, app.panel.facts.as_ref().is_some_and(|f| f.counts_waits))),
    ];
    let row = |k: &str| div().w(px(96.)).flex_none().text_color(t.fg_muted).child(k.to_string());
    let mut grid = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .font_family(t.font_mono.clone())
        .text_size(px(11.5))
        .child(div().flex().child(row("state")).child(div().text_color(sc).child(format!("{} · {sn}", r.state))))
        .child(
            div().flex().child(row("parent")).child(match parent {
                Some((ppid, text)) => div()
                    .id("goparent")
                    .cursor_pointer()
                    .underline()
                    .child(text)
                    .on_click(cx.listener(move |app, _, _, cx| go_to(app, ppid, cx)))
                    .into_any_element(),
                None => div().child("—").into_any_element(),
            }),
        );
    for (k, v) in kvs {
        grid = grid.child(div().flex().child(row(k)).child(div().min_w_0().child(v)));
    }
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(label("cpu · this range", cx))
                .child(mono(format!("max {}%", cmax.round() as i32), 10., cx).text_color(t.fg_muted)),
        )
        .child(cpu_chart)
        .child(
            div()
                .flex()
                .justify_between()
                .child(label("resident memory", cx))
                .child(mono(format!("max {}", format::gib(mmax as f64)), 10., cx).text_color(t.fg_muted)),
        )
        .child(mem_chart)
        .child(grid)
        .into_any_element()
}

fn loading(app: &AmApp, pid: u32, cx: &Context<AmApp>) -> Option<AnyElement> {
    let t = theme(cx);
    match &app.inspect {
        Some(i) if i.pid == pid => None,
        _ => Some(sans("loading…", 11.5, cx).text_color(t.fg_muted).into_any_element()),
    }
}

fn note(text: impl Into<gpui::SharedString>, cx: &Context<AmApp>) -> Div {
    let t = theme(cx);
    div().font_family(t.font_sans.clone()).text_size(px(11.5)).text_color(t.fg_muted).py(px(4.)).child(text.into())
}

fn files(app: &AmApp, pid: u32, live: bool, cx: &Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let t = theme(cx);
    let i = app.inspect.as_ref().unwrap();
    let mut col = div().flex().flex_col().font_family(t.font_mono.clone()).text_size(px(11.));
    if !live {
        col = col.child(note("Open files are live data (now), not from the cursor's moment.", cx));
    }
    match &i.files {
        Err(e) => col.child(note(e.clone(), cx)).into_any_element(),
        Ok(fs) => col
            .children(text::files(fs).into_iter().map(|(fd, kind, name)| {
                div()
                    .flex()
                    .gap(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(t.line)
                    .min_w_0()
                    .child(div().w(px(34.)).flex_none().text_color(t.fg_muted).child(fd))
                    .child(div().w(px(40.)).flex_none().text_color(t.fg_muted).child(kind))
                    .child(div().min_w_0().flex_1().child(format::one_line(&name).into_owned()))
            }))
            .into_any_element(),
    }
}

fn env(app: &AmApp, pid: u32, kernel: bool, cx: &Context<AmApp>) -> AnyElement {
    if kernel {
        return note("(kernel thread has no environment)", cx).into_any_element();
    }
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let t = theme(cx);
    let i = app.inspect.as_ref().unwrap();
    match &i.env {
        Err(e) => note(e.clone(), cx).into_any_element(),
        Ok(v) => div()
            .flex()
            .flex_col()
            .font_family(t.font_mono.clone())
            .text_size(px(11.))
            .children(
                v.iter()
                    .map(|(k, x)| (format::one_line(k).into_owned(), format::one_line(x).into_owned()))
                    .map(|(k, x)| div().py(px(3.)).child(div().flex().flex_wrap().child(k).child(div().text_color(t.fg_muted).child(format!("={x}"))))),
            )
            .into_any_element(),
    }
}

fn trace(app: &mut AmApp, pid: u32, kernel: bool, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let attached = app.strace.as_mut().is_some_and(|s| s.pid == pid && s.running());
    if kernel {
        return note("(kernel thread makes no system calls)", cx).into_any_element();
    }
    let (lines, denied, said) = app
        .strace
        .as_ref()
        .filter(|s| s.pid == pid)
        .and_then(|s| {
            let l = s.log.lock().ok()?;
            let lines: Vec<String> = l.lines.iter().rev().take(200).rev().map(|l| l.raw.clone()).collect();
            Some((lines, l.denied, l.said.clone()))
        })
        .unwrap_or_default();
    let quiet = lines.is_empty() && !said.is_empty();
    let mut col = div().flex().flex_col().gap(px(8.)).child(
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(small_button("strace", None, if attached { "detach" } else { "attach strace" }, t.fg, cx).on_click(cx.listener(move |app, _, _, cx| {
                if app.strace.as_mut().is_some_and(|s| s.pid == pid && s.running()) {
                    app.detach_strace();
                } else {
                    app.attach_strace(pid, false);
                }
                cx.notify();
            })))
            .child(mono(format!("strace -p {pid} -tt"), 10.5, cx).text_color(t.fg_muted)),
    );
    if !attached && lines.is_empty() {
        col = col.child(note("Not attached. Attaching uses ptrace; the process keeps running.", cx));
    }
    if let Some(e) = app.strace_err.clone().or_else(|| quiet.then_some(said)) {
        col = col.child(note(format::one_line(&e).into_owned(), cx));
    }
    if denied && !attached {
        col =
            col.child(div().flex().items_center().gap(px(8.)).child(note("ptrace is limited to child processes here (kernel.yama.ptrace_scope).", cx)).child(
                small_button("strace-pk", None, "attach with pkexec", t.fg, cx).on_click(cx.listener(move |app, _, _, cx| {
                    app.attach_strace(pid, true);
                    cx.notify();
                })),
            ));
    }
    col.child(div().flex().flex_col().font_family(t.font_mono.clone()).text_size(px(10.5)).line_height(px(15.)).children(lines.into_iter().map(|l| {
        let (ts, rest) = match l.split_once(' ') {
            Some((a, b)) if a.contains(':') && a.contains('.') => (format!("{a} "), b.to_string()),
            _ => (String::new(), l),
        };
        div().flex().flex_wrap().child(div().text_color(t.fg_muted).child(ts)).child(rest)
    })))
    .into_any_element()
}

fn locks(app: &AmApp, m: &Moment, pid: u32, cx: &Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let t = theme(cx);
    let i = app.inspect.as_ref().unwrap();
    if i.locks.is_empty() {
        return note("No file locks held.", cx).into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .font_family(t.font_mono.clone())
        .text_size(px(11.))
        .children((!i.waiters.is_empty()).then(|| {
            let who: Vec<String> = i.waiters.iter().map(|p| format!("{} ({p})", name_of(app, m, *p))).collect();
            note(format!("Waiting for one of them: {}.", who.join(", ")), cx).text_color(t.warn)
        }))
        .children(i.locks.iter().map(text::lock).map(|(k, mode, f)| {
            div()
                .flex()
                .gap(px(10.))
                .py(px(4.))
                .border_b_1()
                .border_color(t.line)
                .child(div().w(px(44.)).flex_none().text_color(t.fg_muted).child(k))
                .child(div().w(px(44.)).flex_none().text_color(t.fg_muted).child(mode))
                .child(div().min_w_0().flex_1().child(format::one_line(&f).into_owned()))
        }))
        .into_any_element()
}

fn affinity(app: &AmApp, m: &Moment, pid: u32, cx: &mut Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let t = theme(cx).clone();
    let dies = m.snap.as_ref().map(|s| s.machine.dies.clone()).unwrap_or_default();
    // those that are online
    let mut cpus = dies.concat();
    cpus.sort_unstable();
    let cur: Vec<usize> = app.inspect.as_ref().and_then(|i| i.affinity.clone()).unwrap_or_else(|| cpus.clone());
    let from1 = app.s.display.from1;
    let set = move |cpus: Vec<usize>| {
        move |app: &mut AmApp, cx: &mut Context<AmApp>| {
            if cpus.is_empty() {
                app.toast("It needs at least one core".into());
            } else {
                let o = act::set_affinity(pid, &cpus);
                app.finish(format!("taskset -cp {} {pid}", format::cpu_list(&cpus)), o, cx);
                app.load_inspect(pid, cx);
            }
            cx.notify();
        }
    };
    let rows = cpus.len().div_ceil(8);
    let mut grid = div().flex().flex_col().gap(px(4.));
    for r in 0..rows {
        let mut row = div().flex().gap(px(4.));
        for i in r * 8..(r * 8 + 8) {
            let Some(&c) = cpus.get(i) else {
                row = row.child(div().flex_1());
                continue;
            };
            let on = cur.contains(&c);
            let mut next = cur.clone();
            if on {
                next.retain(|x| *x != c);
            } else {
                next.push(c);
            }
            let f = set(next);
            row = row.child(
                div()
                    .id(("aff", c))
                    .flex_1()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(if on { t.accent } else { t.line })
                    .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
                    .when(!on, |d| d.text_color(t.fg_muted))
                    .font_family(t.font_mono.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.))
                    .cursor_pointer()
                    .child(format!("{}", if from1 { c + 1 } else { c }))
                    .on_click(cx.listener(move |app, _, _, cx| f(app, cx))),
            );
        }
        grid = grid.child(row);
    }
    let half = set(match &dies[..] {
        [first, _, ..] => first.clone(),
        _ => cpus[..cpus.len().div_ceil(2)].to_vec(),
    });
    let all = set(cpus);
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(label("run on cpus", cx))
        .child(grid)
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(small_button("aff-all", None, "all", t.fg, cx).on_click(cx.listener(move |app, _, _, cx| all(app, cx))))
                .child(small_button("aff-ccd", None, "ccd 0 only", t.fg, cx).on_click(cx.listener(move |app, _, _, cx| half(app, cx)))),
        )
        .child(mono(format!("taskset -cp {} {pid}", format::cpu_list(&cur)), 11., cx).text_color(t.fg_muted))
        .into_any_element()
}

fn io(app: &AmApp, pid: u32, cx: &mut Context<AmApp>) -> AnyElement {
    if let Some(l) = loading(app, pid, cx) {
        return l;
    }
    let t = theme(cx).clone();
    let cur = app.inspect.as_ref().and_then(|i| i.ioprio).unwrap_or(crate::model::IoPrio { class: 2, level: 4 });
    let set = move |class: u8, level: u8| {
        move |app: &mut AmApp, cx: &mut Context<AmApp>| {
            let o = act::set_ioprio(pid, class, level);
            let what = if class == 3 { format!("ionice -c3 -p {pid}") } else { format!("ionice -c{class} -n{level} -p {pid}") };
            app.finish(what, o, cx);
            app.load_inspect(pid, cx);
            cx.notify();
        }
    };
    let classes = div().flex().gap(px(2.)).p(px(2.)).border_1().border_color(t.line).children(
        [(1u8, "realtime"), (2, "best-effort"), (3, "idle")].map(|(c, name)| {
            let on = cur.class == c;
            let f = set(c, cur.level);
            div()
                .id(("iocls", c as usize))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
                .when(!on, |d| d.text_color(t.fg_muted))
                .font_family(t.font_sans.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(11.5))
                .cursor_pointer()
                .child(name)
                .on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
        }),
    );
    let levels = div().flex().gap(px(4.)).children((0u8..8).map(|l| {
        let on = cur.level == l && cur.class != 3;
        let f = set(if cur.class == 3 { 2 } else { cur.class }, l);
        div()
            .id(("iolv", l as usize))
            .flex_1()
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(t.line)
            .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
            .when(!on, |d| d.text_color(t.fg_muted))
            .when(cur.class == 3, |d| d.opacity(0.35))
            .font_family(t.font_mono.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.))
            .cursor_pointer()
            .child(l.to_string())
            .on_click(cx.listener(move |app, _, _, cx| f(app, cx)))
    }));
    let cmd = if cur.class == 3 { format!("ionice -c3 -p {pid}") } else { format!("ionice -c{} -n{} -p {pid}", cur.class, cur.level) };
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(label("class", cx))
        .child(div().flex().child(classes))
        .child(label("level · 0 is highest", cx))
        .child(levels)
        .child(mono(cmd, 11., cx).text_color(t.fg_muted))
        .child(div().w(relative(1.0)))
        .into_any_element()
}
