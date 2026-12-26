//! The signal dialog (F9): six signals in plain words, all 31 by number, and "Also what it
//! started". Its targets are fixed when it opens: whatever the list does meanwhile, the
//! signal goes to those processes or to nobody.

use gpui::{AnyElement, ClickEvent, Context, Div, FontWeight, Stateful, div, prelude::*, px};

use super::kit::{self, mono};
use super::{AmApp, Moment};
use crate::keymap::Action;
use crate::model::{Key, Kind, ProcRow, Snapshot};
use crate::strict;
use crate::sys::act::{self, Outcome, SIGNALS};
use crate::table;
use crate::theme::theme;

/// The signals people send, in words.
const PLAIN: [(i32, &str); 6] =
    [(15, "Ask it to quit"), (9, "Stop it now, unsaved work is lost"), (2, "Interrupt, like Ctrl+C"), (19, "Pause"), (18, "Go on after a pause"), (1, "Reload its settings")];

/// The number of the plain choice `d` steps from `sig`; from any other signal the first
/// (going down) or the last.
pub fn plain_step(sig: i32, d: i32) -> i32 {
    let last = PLAIN.len() as i32 - 1;
    let i = match PLAIN.iter().position(|p| p.0 == sig) {
        Some(i) => (i as i32 + d).clamp(0, last),
        None if d > 0 => 0,
        None => last,
    };
    PLAIN[i as usize].0
}

/// What the dialog calls a signal (29 is IO here, POLL to `kill`).
fn shown(sig: i32) -> &'static str {
    if sig == 29 { "IO" } else { act::signal_name(sig) }
}

/// One process the dialog was opened for: a pid and the moment it started, so that a new
/// process that got the same number is never taken for it.
pub struct Target {
    pub pid: u32,
    pub(super) name: String,
    key: Key,
    /// Start time in clock ticks since boot, `None` when it had already ended.
    start: Option<u64>,
    kernel: bool,
}

impl Target {
    /// `shown` are the rows the user was looking at (maybe in the past), `snap` the newest.
    fn fix(pid: u32, shown: &[ProcRow], snap: Option<&Snapshot>) -> Target {
        let row = |rows: &[ProcRow]| rows.iter().find(|r| r.pid == pid && r.kind != Kind::Thread).cloned();
        let live = snap.and_then(|s| row(&s.procs));
        let seen = row(shown).or_else(|| live.clone());
        let same = live.is_some_and(|l| seen.as_ref().is_some_and(|r| r.key == l.key));
        // the snapshot knows this process; one that took the pid since then is younger than it
        let start = snap.filter(|_| same).and_then(|s| {
            let (ticks, secs) = act::started(pid)?;
            (secs <= s.uptime + 0.5).then_some(ticks)
        });
        Target {
            pid,
            name: seen.as_ref().map(|r| r.name.to_string()).unwrap_or_default(),
            key: seen.as_ref().map(|r| r.key).unwrap_or(0),
            start,
            kernel: seen.is_some_and(|r| r.kind == Kind::Kernel),
        }
    }

    fn alive(&self, snap: Option<&Snapshot>) -> bool {
        self.start.is_some() && snap.is_none_or(|s| s.procs.iter().any(|r| r.pid == self.pid && r.key == self.key))
    }

    fn label(&self) -> String {
        if self.name.is_empty() { format!("process {}", self.pid) } else { format!("{} {}", self.name, self.pid) }
    }

    fn send(&self, sig: i32) -> Outcome {
        match self.start {
            Some(start) => act::kill_exact(self.pid, start, sig),
            None => Outcome::Gone,
        }
    }
}

/// The open dialog.
#[derive(Default)]
pub struct Stop {
    pub targets: Vec<Target>,
    /// Everything a single target started, and what that started.
    pub(super) kids: Vec<Target>,
    /// "Also what it started".
    pub deep: bool,
}

/// What became of a signal.
#[derive(Default)]
struct Sent {
    ok: Vec<String>,
    /// How many of "what it started" got it.
    kids: usize,
    ended: Vec<String>,
    kernel: bool,
    denied: Vec<u32>,
    failed: Vec<String>,
}

impl Stop {
    pub fn open(pids: &[u32], shown: &[ProcRow], snap: Option<&Snapshot>) -> Stop {
        let targets: Vec<Target> = pids.iter().map(|p| Target::fix(*p, shown, snap)).collect();
        let kids = match (&targets[..], snap) {
            ([one], Some(s)) if one.start.is_some() && !one.kernel => {
                table::with_descendants(&s.procs, one.pid).into_iter().skip(1).map(|p| Target::fix(p, &s.procs, snap)).filter(|t| t.start.is_some()).collect()
            }
            _ => Vec::new(),
        };
        Stop { targets, kids, deep: false }
    }

    pub fn has_kids(&self) -> bool {
        !self.kids.is_empty()
    }

    fn title(&self) -> String {
        match &self.targets[..] {
            [one] if one.name.is_empty() => format!("Stop process {}?", one.pid),
            [one] => format!("Stop {}?", one.name),
            many => format!("Stop {} processes?", many.len()),
        }
    }

    /// How many of the targets are left that would take a signal.
    pub(super) fn left(&self, snap: Option<&Snapshot>) -> usize {
        self.targets.iter().filter(|t| !t.kernel && t.alive(snap)).count()
    }

    /// Something is left to stop: the button works, and so does Enter. What the target had
    /// started does not count, it is only signalled along with it.
    pub(super) fn any(&self, snap: Option<&Snapshot>) -> bool {
        self.left(snap) > 0
    }

    pub(super) fn text(&self, snap: Option<&Snapshot>) -> String {
        if let [one] = &self.targets[..] {
            return if !one.alive(snap) {
                let on = if self.kids.iter().any(|k| k.alive(snap)) { " What it started goes on." } else { "" };
                format!("Process {} has already ended, there is nothing to stop.{on}", one.pid)
            } else if one.kernel {
                format!("Process {} belongs to the kernel and takes no signals.", one.pid)
            } else {
                match self.kids.len() {
                    0 => format!("Process {} started nothing else.", one.pid),
                    1 => format!("Process {} started one other.", one.pid),
                    n => format!("Process {} started {n} others.", one.pid),
                }
            };
        }
        let names: Vec<String> = self.targets.iter().map(Target::label).collect();
        let mut s = names[..names.len().min(5)].join(", ");
        if names.len() > 5 {
            s += &format!(" and {} more", names.len() - 5);
        }
        let ended: Vec<String> = self.targets.iter().filter(|t| !t.alive(snap)).map(Target::label).collect();
        let ended = match ended.len() {
            0 => return s,
            n if n == names.len() => return format!("{s}. They have all already ended, there is nothing to stop."),
            1 => format!("{} has already ended", ended[0]),
            n => format!("{n} of them have already ended"),
        };
        match self.left(snap) {
            0 => format!("{s}. {ended}, the others belong to the kernel: there is nothing to stop."),
            1 => format!("{s}. {ended}, the signal goes to the one that is left."),
            n => format!("{s}. {ended}, the signal goes to the {n} that are left."),
        }
    }

    /// Enter and the button: nothing at all while the dialog says there is nothing to stop.
    fn send(&self, sig: i32, snap: Option<&Snapshot>) -> Option<Sent> {
        self.any(snap).then(|| self.send_now(sig))
    }

    fn send_now(&self, sig: i32) -> Sent {
        let mut r = Sent::default();
        for t in &self.targets {
            if t.kernel {
                r.kernel = true;
                continue;
            }
            match t.send(sig) {
                Outcome::Done => r.ok.push(if t.name.is_empty() { t.label() } else { t.name.clone() }),
                Outcome::Gone => r.ended.push(t.label()),
                Outcome::Denied(_) => r.denied.push(t.pid),
                Outcome::Failed(e) => r.failed.push(format!("{}: {e}", t.label())),
            }
        }
        // one of these that ended meanwhile (often because its parent did) is no news
        // (and with a target that ended since the last look they are left alone)
        for t in self.kids.iter().filter(|_| self.deep && r.ended.is_empty()) {
            match t.send(sig) {
                Outcome::Done => r.kids += 1,
                Outcome::Gone => {}
                Outcome::Denied(_) => r.denied.push(t.pid),
                Outcome::Failed(e) => r.failed.push(format!("{}: {e}", t.label())),
            }
        }
        r
    }
}

impl Sent {
    fn any(&self) -> bool {
        self.ok.len() + self.kids > 0
    }

    /// For the footer.
    fn words(&self, sig: i32) -> String {
        let mut out = Vec::new();
        match (self.ok.len() + self.kids, &self.ok[..]) {
            (0, _) => {}
            (1, [one]) => out.push(format!("Sent {} to {one}", shown(sig))),
            (1, _) => out.push(format!("Sent {} to one process", shown(sig))),
            (n, _) => out.push(format!("Sent {} to {n} processes", shown(sig))),
        }
        match (&self.ended[..], self.any()) {
            ([], _) => {}
            ([one], true) => out.push(format!("{one} had already ended")),
            ([one], false) => out.push(format!("{one} has already ended, nothing was sent")),
            (many, true) => out.push(format!("{} had already ended", many.len())),
            (_, false) => out.push("They have already ended, nothing was sent".into()),
        }
        if self.kernel {
            out.push("Kernel threads take no signals".into());
        }
        out.extend(self.failed.iter().cloned());
        out.join(", ")
    }
}

impl AmApp {
    pub(super) fn open_stop(&mut self, m: &Moment) {
        self.sig = 15;
        self.sig_buf.clear();
        self.stop = Stop::open(&self.targets(m), &m.rows, self.snap.as_deref());
        if self.stop.targets.is_empty() {
            self.toast(Self::nobody(m));
        } else {
            self.open_modal(crate::keymap::Modal::Kill);
        }
    }

    /// Send the chosen signal to the processes the dialog was opened for.
    pub(super) fn send_signal(&mut self, cx: &mut Context<Self>) {
        let Some(sent) = self.stop.send(self.sig, self.snap.as_deref()) else { return };
        self.modal = None;
        if sent.any() || !sent.denied.is_empty() {
            self.tags.clear();
            self.go_live();
        }
        if sent.denied.is_empty() {
            self.toast(sent.words(self.sig));
        } else {
            let name = act::signal_name(self.sig);
            let mut cmd = vec!["kill".to_string(), format!("-{name}")];
            cmd.extend(sent.denied.iter().map(|p| p.to_string()));
            self.finish(format!("Sent {name}"), Outcome::Denied(cmd), cx);
        }
    }

    fn pick_signal(&mut self, sig: i32, ev: &ClickEvent, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.sig = sig;
        self.sig_buf.clear();
        if ev.click_count() >= 2 {
            self.apply(Action::ModalPick, window, cx);
        }
        cx.notify();
    }
}

fn plain(i: usize, sig: i32, text: &'static str, on: bool, cx: &mut Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx).clone();
    let strong = t.strong;
    let dot = div().size(px(16.)).flex_none().rounded(px(8.)).map(|d| if on { d.border(px(5.)).border_color(t.strong) } else { d.border_1().border_color(t.line_3) });
    div()
        .id(("plain", i))
        .h(px(44.))
        .flex()
        .items_center()
        .gap(px(12.))
        .border_t_1()
        .border_color(t.line)
        .cursor_pointer()
        .whitespace_nowrap()
        .text_size(px(14.))
        .text_color(if on { t.strong } else { t.fg_muted })
        .hover(move |s| s.text_color(strong))
        .child(dot)
        .child(div().flex_1().min_w_0().overflow_hidden().child(text))
        .child(mono(format!("{} {sig}", shown(sig)), 12., cx).flex_none().text_color(t.subtle))
        .on_click(cx.listener(move |app, ev, w, cx| app.pick_signal(sig, ev, w, cx)))
}

fn numbered(sig: i32, on: bool, cx: &mut Context<AmApp>) -> Stateful<Div> {
    let t = theme(cx).clone();
    let (strong, s2) = (t.strong, t.surface_2);
    div()
        .id(("sig", sig as usize))
        .w(px(92.))
        .h(px(29.))
        .px(px(7.))
        .flex()
        .items_center()
        .border_1()
        .border_color(if on { t.subtle } else { gpui::transparent_black() })
        .rounded(strict::small())
        .cursor_pointer()
        .text_color(if on { t.strong } else { t.fg_muted })
        .when(on, |d| d.bg(t.line))
        .when(!on, |d| d.hover(move |s| s.bg(s2).text_color(strong)))
        .child(mono(sig.to_string(), 12., cx).w(px(24.)).flex_none().text_color(t.subtle))
        .child(mono(shown(sig), 12., cx))
        .on_click(cx.listener(move |app, ev, w, cx| app.pick_signal(sig, ev, w, cx)))
}

pub fn view(app: &AmApp, m: &Moment, cx: &mut Context<AmApp>) -> AnyElement {
    let t = theme(cx).clone();
    let snap = app.snap.as_deref();
    let stop = &app.stop;
    let ready = stop.any(snap);
    let mut text = stop.text(snap);
    if ready && !m.live {
        text += &format!(" You are looking at {}, the signal goes out now.", crate::format::clock(m.t, app.s.range.clock()));
    }
    let one_column = app.widths.narrow;

    let list = div().flex_1().min_w_0().children(PLAIN.iter().enumerate().map(|(i, (sig, words))| plain(i, *sig, words, app.sig == *sig, cx)));
    let caption = |s: &'static str| mono(s, 11., cx).line_height(px(16.)).text_color(t.subtle);
    let caption = div().flex().justify_between().h(px(18.)).mb(px(3.)).child(caption("All 31")).child(caption("type a number"));
    let all = div()
        .w(px(380.))
        .flex_none()
        .child(caption)
        .child(div().flex().flex_wrap().gap(px(4.)).children((1..=SIGNALS.len() as i32).map(|sig| numbered(sig, app.sig == sig, cx))));

    let deep = (ready && stop.has_kids()).then(|| {
        div()
            .id("deep")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .text_size(px(14.))
            .text_color(t.fg_muted)
            .child("Also what it started")
            .child(kit::toggle(stop.deep, cx))
            .on_click(cx.listener(|app, _, w, cx| app.apply(Action::SigDeep, w, cx)))
    });
    let big = |b: Stateful<Div>| b.h(px(40.)).px(px(16.)).rounded(strict::control()).text_size(px(14.));
    let send = big(kit::button("send", format!("Send {}", shown(app.sig)), true, cx));
    let send = if ready {
        send.on_click(cx.listener(|app, _, w, cx| app.apply(Action::ModalPick, w, cx)))
    } else {
        send.opacity(0.35).cursor_default()
    };
    let buttons = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .pt(px(20.))
        .px(px(24.))
        .pb(px(20.))
        .child(send)
        .child(big(kit::button("cancel", "Cancel", false, cx)).on_click(cx.listener(|app, _, w, cx| app.apply(Action::Close, w, cx))))
        .child(kit::spacer())
        .children(deep);

    kit::dialog_card(800., cx)
        .child(
            div()
                .id("signal")
                .w_full()
                .min_h_0()
                .overflow_y_scroll()
                .pt(px(22.))
                .px(px(24.))
                .child(div().text_size(px(26.)).line_height(px(31.)).font_weight(FontWeight::MEDIUM).text_color(t.strong).child(stop.title()))
                .child(div().mt(px(4.)).mb(px(16.)).text_size(px(14.)).line_height(px(21.)).text_color(t.fg_muted).child(text))
                .child(div().flex().gap(px(28.)).when(one_column, |d| d.flex_col().gap(px(16.))).child(list).child(all)),
        )
        // always in sight, whatever scrolls above them
        .child(buttons)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};
    use std::sync::Arc;

    fn sleeper() -> Child {
        Command::new("sleep").arg("60").spawn().expect("sleep")
    }

    fn row(key: Key, pid: u32, ppid: u32, name: &str) -> ProcRow {
        ProcRow {
            key,
            pid,
            ppid,
            kind: Kind::Proc,
            uid: 0,
            user: Arc::from("u"),
            name: Arc::from(name),
            cmd: Arc::from(name),
            state: 'S',
            prio: 20,
            nice: 0,
            threads: 1,
            cpu: 0.,
            rss_kb: 0,
            virt_kb: 0,
            shr_kb: 0,
            time_s: 0.,
            start_t: 0.,
            rd_bytes: 0,
            wr_bytes: 0,
            io_rate: 0.,
            rd_rate: 0.,
            wr_rate: 0.,
            iowait: 0.,
            gpu: 0.,
            ioprio: None,
            unit: None,
        }
    }

    fn snapshot(rows: Vec<ProcRow>) -> Snapshot {
        let up = std::fs::read_to_string("/proc/uptime").unwrap();
        Snapshot { uptime: up.split(' ').next().unwrap().parse().unwrap(), procs: Arc::new(rows), ..Default::default() }
    }

    fn running(c: &mut Child) -> bool {
        std::thread::sleep(std::time::Duration::from_millis(100));
        c.try_wait().unwrap().is_none()
    }

    /// The bug: the chosen process ended under the open dialog, the selection fell back to
    /// the first row, and Enter sent the signal there.
    #[test]
    fn a_signal_never_goes_to_another_process() {
        let (mut first, mut chosen) = (sleeper(), sleeper());
        let rows = vec![row(1, first.id(), 0, "first"), row(2, chosen.id(), 0, "chosen")];
        let snap = snapshot(rows);
        let stop = Stop::open(&[chosen.id()], &snap.procs, Some(&snap));
        assert_eq!(stop.title(), "Stop chosen?");
        assert!(stop.any(Some(&snap)));
        chosen.kill().unwrap();
        chosen.wait().unwrap();

        // the next snapshot no longer has it: the dialog says so
        let after = snapshot(vec![row(1, first.id(), 0, "first")]);
        assert!(!stop.any(Some(&after)));
        assert!(stop.text(Some(&after)).contains("has already ended"), "{}", stop.text(Some(&after)));
        assert!(stop.send(15, Some(&after)).is_none());
        // it ended after the last look
        let sent = stop.send_now(15);
        assert!(!sent.any());
        assert_eq!(sent.words(15), format!("chosen {} has already ended, nothing was sent", chosen.id()));
        assert!(running(&mut first), "the first row got the signal");

        // the same pid in other hands: a different start time, or a different key
        let mut reused = Stop::open(&[first.id()], &after.procs, Some(&after));
        reused.targets[0].start = reused.targets[0].start.map(|s| s - 1);
        assert!(!reused.send_now(15).any());
        let seen_long_ago = [row(7, first.id(), 0, "gone")];
        assert!(!Stop::open(&[first.id()], &seen_long_ago, Some(&after)).send_now(15).any());
        // one that started after the snapshot is not the one in it
        let old = Snapshot { uptime: 1.0, ..after.clone() };
        assert!(!Stop::open(&[first.id()], &old.procs, Some(&old)).send_now(15).any());
        assert!(running(&mut first));

        // and the right one does get it
        let sent = Stop::open(&[first.id()], &after.procs, Some(&after)).send_now(15);
        assert_eq!(sent.words(15), "Sent TERM to first");
        assert!(!running(&mut first));
    }

    #[test]
    fn what_it_started_only_when_asked() {
        let (mut parent, mut kid) = (sleeper(), sleeper());
        let snap = snapshot(vec![row(1, parent.id(), 0, "sh"), row(2, kid.id(), parent.id(), "job")]);
        let mut stop = Stop::open(&[parent.id()], &snap.procs, Some(&snap));
        assert_eq!(stop.text(Some(&snap)), format!("Process {} started one other.", parent.id()));
        assert!(stop.has_kids());
        assert!(stop.send_now(18).words(18) == "Sent CONT to sh" && running(&mut kid));
        stop.deep = true;
        assert_eq!(stop.send_now(9).words(9), "Sent KILL to 2 processes");
        assert!(!running(&mut parent) && !running(&mut kid));
    }

    /// The bug: the dialog said there was nothing to stop, Enter stopped the children.
    #[test]
    fn children_of_a_parent_that_ended_are_left_alone() {
        let (mut parent, mut kid) = (sleeper(), sleeper());
        let kid_row = row(2, kid.id(), parent.id(), "job");
        let snap = snapshot(vec![row(1, parent.id(), 0, "sh"), kid_row.clone()]);
        let mut stop = Stop::open(&[parent.id()], &snap.procs, Some(&snap));
        parent.kill().unwrap();
        parent.wait().unwrap();
        let after = snapshot(vec![ProcRow { ppid: 1, ..kid_row }]);
        for deep in [false, true] {
            stop.deep = deep;
            assert_eq!(stop.text(Some(&after)), format!("Process {} has already ended, there is nothing to stop. What it started goes on.", parent.id()));
            assert!(stop.send(9, Some(&after)).is_none());
            // the snapshot is older than the end of the parent
            let sent = stop.send(9, Some(&snap)).unwrap();
            assert!(!sent.any() && sent.denied.is_empty());
            assert!(running(&mut kid), "deep: {deep}");
        }
        kid.kill().unwrap();
        kid.wait().unwrap();
    }

    #[test]
    fn those_that_are_left_get_the_signal() {
        let mut all = [sleeper(), sleeper(), sleeper()];
        let pids = [0, 1, 2].map(|i: usize| all[i].id());
        let rows: Vec<ProcRow> = pids.iter().enumerate().map(|(i, p)| row(i as Key + 1, *p, 0, ["a", "b", "c"][i])).collect();
        let snap = snapshot(rows.clone());
        let stop = Stop::open(&pids, &rows, Some(&snap));
        all[1].kill().unwrap();
        all[1].wait().unwrap();
        let after = snapshot(vec![rows[0].clone(), rows[2].clone()]);
        let text = stop.text(Some(&after));
        assert!(text.ends_with(&format!(". b {} has already ended, the signal goes to the 2 that are left.", pids[1])), "{text}");
        let sent = stop.send(15, Some(&after)).unwrap();
        assert_eq!(sent.words(15), format!("Sent TERM to 2 processes, b {} had already ended", pids[1]));
        assert!(!running(&mut all[0]) && !running(&mut all[2]));
        // and when all of them are gone, nobody does
        let none = snapshot(Vec::new());
        assert!(stop.text(Some(&none)).ends_with("They have all already ended, there is nothing to stop."));
        assert!(stop.send(15, Some(&none)).is_none());
    }

    #[test]
    fn several_and_the_kernel() {
        let mut a = sleeper();
        let mut k = row(3, 1, 0, "ksoftirqd/0");
        k.kind = Kind::Kernel;
        let snap = snapshot(vec![row(1, a.id(), 0, "a"), k]);
        let stop = Stop::open(&[1, a.id(), 0x7fff_fff0], &snap.procs, Some(&snap));
        assert_eq!(stop.title(), "Stop 3 processes?");
        assert!(stop.text(Some(&snap)).ends_with("process 2147483632 has already ended, the signal goes to the one that is left."), "{}", stop.text(Some(&snap)));
        assert!(!stop.has_kids());
        assert_eq!(stop.send_now(9).words(9), "Sent KILL to a, process 2147483632 had already ended, Kernel threads take no signals");
        a.wait().unwrap();
    }

    #[test]
    fn arrows_walk_the_plain_words() {
        assert_eq!(plain_step(15, 1), 9);
        assert_eq!(plain_step(15, -1), 15);
        assert_eq!(plain_step(1, 1), 1);
        assert_eq!((plain_step(11, 1), plain_step(11, -1)), (15, 1));
        assert_eq!((shown(29), shown(9)), ("IO", "KILL"));
    }
}
