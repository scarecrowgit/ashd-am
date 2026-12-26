//! The words, numbers and columns of the classic design, where they are not today's.

use crate::columns::ColId;
use crate::format::{self, clock, local};
use crate::sys::inspect::{Lock, OpenFile};

/// A rate or small quantity with 2–3 significant digits: `123`, `12.3`, `1.23`.
pub fn rate(x: f64) -> String {
    let x = if x.is_finite() { x.max(0.0) } else { 0.0 };
    if x >= 100.0 {
        format!("{}", x.round() as i64)
    } else if x >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

/// htop's TIME+: `1h02:03` above an hour, else `m:ss.cc`.
pub fn cputime(sec: f64) -> String {
    let sec = sec.max(0.0);
    let s = sec as u64;
    if sec >= 3600.0 { format!("{}h{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}.{:02}", s / 60, s % 60, ((sec * 100.0) as u64) % 100) }
}

/// `9d 02:00` (or `02:00` under a day).
pub fn uptime(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 { format!("{d}d {h:02}:{m:02}") } else { format!("{h:02}:{m:02}") }
}

/// `3d 04h`, `2h 05m`, `7m`.
pub fn elapsed(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 86400 {
        format!("{}d {:02}h", s / 86400, (s % 86400) / 3600)
    } else if s >= 3600 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}m", s / 60)
    }
}

/// "how long ago" under the clock in the toolbar.
pub fn ago(sec: f64) -> String {
    if sec < 1.0 {
        "now".into()
    } else if sec < 60.0 {
        format!("{} s ago", sec.round() as i64)
    } else if sec < 3600.0 {
        format!("{} min ago", (sec / 60.0).round() as i64)
    } else if sec < 86400.0 {
        format!("{:.1} h ago", sec / 3600.0)
    } else {
        format!("{:.1} d ago", sec / 86400.0)
    }
}

/// `Nov 23`.
pub fn date(t: f64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let l = local(t);
    format!("{} {:02}", MONTHS[l.month as usize % 12], l.day)
}

/// The clock on the day of `reference`, else the date.
pub fn start(t: f64, reference: f64) -> String {
    let s = format::start(t, reference);
    if s.contains(':') { s } else { date(t) }
}

/// The clock on the day of `reference`, else the date and the clock.
pub fn started(t: f64, reference: f64) -> String {
    let hm = clock(t, format::ClockFmt::Hm);
    if format::start(t, reference).contains(':') { hm } else { format!("{} {hm}", date(t)) }
}

/// The tree in front of a command: today's rails with two dashes, and a sign for what can be
/// folded (`−`, only at the roots) or is (`+`).
pub fn prefix(rail: &str, has_kids: bool, folded: bool) -> String {
    if rail.is_empty() {
        return match (has_kids, folded) {
            (false, _) => String::new(),
            (_, true) => "+ ".into(),
            _ => "− ".into(),
        };
    }
    let mut out = String::new();
    let mut c = rail.chars();
    while let Some(a) = c.next() {
        c.next();
        out.push_str(match a {
            '├' => "├─",
            '└' => "└─",
            '│' => "│  ",
            _ => "   ",
        });
    }
    out + if folded { "+ " } else { " " }
}

/// `2.5 Gb/s` → `2500 Mb/s`.
pub fn link(s: &str) -> String {
    match s.strip_suffix(" Gb/s").and_then(|n| n.parse::<f64>().ok()) {
        Some(g) => format!("{:.0} Mb/s", g * 1000.0),
        None => s.to_string(),
    }
}

/// The kind and name of an open file as `lsof` says them.
pub fn lsof(f: &OpenFile) -> (String, String) {
    let same = |k: &str| (k.to_string(), f.name.clone());
    match &f.kind[..] {
        "file" => same("REG"),
        "dir" => same("DIR"),
        "char" => same("CHR"),
        "block" => same("BLK"),
        "pipe" => same("FIFO"),
        "mem" => ("REG".into(), format!("{} (deleted)", f.name)),
        "inot" if f.name == "inotify" => same("a_inode"),
        "epoll" | "inot" | "event" | "timer" | "sig" | "pid" | "uring" | "anon" => ("a_inode".into(), format!("[{}]", f.name)),
        "tcp" | "udp" => {
            let (what, state) = match f.name.split_once(", ") {
                Some((_, "listens")) => (f.name.trim_end_matches(", listens").to_string(), Some("LISTEN".to_string())),
                Some((_, s)) => (String::new(), Some(s.to_uppercase().replace(' ', "_"))),
                None if f.more.is_some() && f.kind == "tcp" => (String::new(), Some("ESTABLISHED".into())),
                None => (f.name.clone(), None),
            };
            let what = f.more.as_ref().map(|m| m.replace(" to ", "→")).unwrap_or(what);
            let state = state.map(|s| format!(" ({s})")).unwrap_or_default();
            (if what.starts_with('[') { "IPv6" } else { "IPv4" }.into(), format!("{} {what}{state}", f.kind.to_uppercase()))
        }
        "unix" => {
            let (ty, on) = match f.name.strip_suffix(", connected") {
                Some(t) => (t, " (CONNECTED)"),
                None => (&f.name[..], ""),
            };
            let ty = match ty {
                "a stream" => "STREAM",
                "datagrams" => "DGRAM",
                "packets" => "SEQPACKET",
                "a socket" => "?",
                _ => return same("unix"),
            };
            ("unix".into(), format!("type={ty}{on}"))
        }
        k => same(k),
    }
}

/// The open files in lsof's words, with the root directory today's list leaves out when it is
/// everybody's.
pub fn files(fs: &[OpenFile]) -> Vec<(String, String, String)> {
    let mut out: Vec<_> = fs.iter().map(|f| (f.fd.clone(), lsof(f))).map(|(fd, (kind, name))| (fd, kind, name)).collect();
    if out.first().is_some_and(|f| f.0 == "cwd") && !out.iter().any(|f| f.0 == "rtd") {
        out.insert(1, ("rtd".into(), "DIR".into(), "/".into()));
    }
    out
}

/// (kind, mode, path) of a lock.
pub fn lock(l: &Lock) -> (String, String, String) {
    (l.kind.clone(), l.mode.to_uppercase(), l.path.clone())
}

pub struct ColDef {
    pub header: &'static str,
    /// px; 0 = takes the rest (the command)
    pub width: f32,
    pub right: bool,
}

pub fn def(c: ColId) -> ColDef {
    let (header, width, right) = match c {
        ColId::Pid => ("PID", 62., true),
        ColId::Ppid => ("PPID", 58., true),
        ColId::User => ("USER", 92., false),
        ColId::Pri => ("PRI", 36., true),
        ColId::Ni => ("NI", 34., true),
        ColId::Virt => ("VIRT", 58., true),
        ColId::Res => ("RES", 58., true),
        ColId::Shr => ("SHR", 54., true),
        ColId::S => ("S", 18., false),
        ColId::Cpu => ("CPU%", 52., true),
        ColId::Graph => ("CPU ·", 110., false),
        ColId::Mem => ("MEM%", 48., true),
        ColId::Time => ("TIME+", 78., true),
        ColId::Start => ("START", 54., true),
        ColId::Thr => ("THR", 40., true),
        ColId::Gpu => ("GPU%", 50., true),
        ColId::Net => ("NET MB/s", 70., true),
        ColId::Iop => ("IO", 34., false),
        ColId::IoRate => ("DISK R/W", 82., true),
        ColId::Rd => ("DISK R", 70., true),
        ColId::Wr => ("DISK W", 70., true),
        ColId::IoRead => ("DISK READ", 84., true),
        ColId::IoWrite => ("DISK WRITE", 88., true),
        ColId::IoWait => ("IOWAIT%", 64., true),
        ColId::Unit => ("UNIT", 150., false),
        ColId::Cmd => ("Command", 0., false),
    };
    ColDef { header, width, right }
}

/// The least important columns first: what [`fit`] drops when the table is too narrow.
const DROP_ORDER: [ColId; 25] = [
    ColId::Unit,
    ColId::Pri,
    ColId::Ni,
    ColId::Ppid,
    ColId::Shr,
    ColId::Virt,
    ColId::Thr,
    ColId::Start,
    ColId::Iop,
    ColId::IoWait,
    ColId::IoRead,
    ColId::IoWrite,
    ColId::Net,
    ColId::Gpu,
    ColId::Graph,
    ColId::Time,
    ColId::S,
    ColId::Rd,
    ColId::Wr,
    ColId::IoRate,
    ColId::User,
    ColId::Res,
    ColId::Mem,
    ColId::Cpu,
    ColId::Pid,
];

/// Room the command keeps when the table is narrow.
const CMD_MIN: f32 = 160.;
/// Of a row: the 2 px bar and the 8 px after it, 14 px at the right end; and between columns.
const EDGES: f32 = 24.;
pub const GAP: f32 = 10.;

/// The columns of `cols` that fit a table `avail` px wide. `avail <= 0` (not measured yet)
/// keeps them all.
pub fn fit(cols: &[ColId], avail: f32) -> Vec<ColId> {
    let mut out = cols.to_vec();
    if avail <= 0. {
        return out;
    }
    let need = |v: &[ColId]| EDGES + v.iter().map(|c| def(*c).width).map(|w| if w > 0. { w } else { CMD_MIN } + GAP).sum::<f32>();
    for drop in DROP_ORDER {
        if need(&out) <= avail {
            break;
        }
        out.retain(|c| *c != drop);
    }
    out
}

/// The checkboxes of "Display options": (field, label, key hint).
pub const DISPLAY_OPTS: [(&str, &str, &str); 18] = [
    ("tree", "Tree view", "t"),
    ("shadow", "Shadow other users' processes", ""),
    ("hide_kernel", "Hide kernel threads", "K"),
    ("hide_threads", "Hide userland process threads", "H"),
    ("thread_color", "Display threads in a different color", ""),
    ("path", "Show program path", "p"),
    ("basename", "Highlight program basename", ""),
    ("large", "Highlight large numbers in memory counters", ""),
    ("highlight", "Highlight new and old processes", ""),
    ("from1", "Count CPUs from 1 instead of 0", ""),
    ("irix", "Irix mode: CPU% relative to one core", ""),
    ("detail", "Detailed CPU time (user / system / nice / irq)", ""),
    ("freq", "Show CPU frequency", ""),
    ("temp", "Show CPU temperature", ""),
    ("net_fixed", "Fixed network scale (1 Gb/s) instead of auto", ""),
    ("mouse", "Enable mouse control", ""),
    // since then, and without a key
    ("sum", "A parent counts its children", ""),
    ("watts", "Show power in watts", ""),
];

/// The keys dialog: (section, [(keys, what)]). The keys are today's.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Navigation",
        &[
            ("↑ ↓ PgUp PgDn Home End", "select process"),
            ("← →  ⇧← ⇧→", "move time cursor (×10)"),
            ("{ }", "wider / narrower range"),
            ("Esc", "clear the search"),
            ("Tab ⇧Tab", "next / previous screen"),
        ],
    ),
    (
        "Views",
        &[
            ("F5 t", "tree / list"),
            ("+ − *", "expand / collapse / all"),
            ("H h", "userland threads"),
            ("K", "kernel threads"),
            ("p", "program path"),
            ("u", "only one user"),
            ("1–6", "toggle boxes"),
            ("^1–^4", "layout presets"),
            ("n N", "network interface"),
            ("g", "history of every core"),
            ("7 b", "battery box, battery view"),
        ],
    ),
    (
        "Sorting",
        &[("F6 < > , .", "pick sort column"), ("P M T", "cpu / memory / time"), ("i r", "invert order"), ("click header", "sort, click again inverts")],
    ),
    ("Find", &[("F3 / F4 \\ f", "search: shows only matching processes"), ("!regex", "regex search (btop)"), ("n", "next match"), ("Esc", "clear the search")]),
    (
        "Act",
        &[
            ("F9 k", "send signal"),
            ("Space in F9", "signal also what it started"),
            ("F7 ]  F8 [", "nice − / nice +"),
            ("Space", "tag and move down"),
            ("c", "tag with children"),
            ("U", "untag all"),
            ("F", "follow process"),
            ("Z z", "pause updates"),
        ],
    ),
    (
        "Inspect",
        &[
            ("Enter w", "info"),
            ("l", "open files (lsof)"),
            ("e", "environment"),
            ("s", "trace syscalls (strace)"),
            ("x", "file locks"),
            ("a", "cpu affinity"),
            ("I", "i/o priority"),
            ("F2 S o", "setup"),
            ("F10 q", "quit"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!((rate(123.4), rate(12.34), rate(1.234), rate(f64::NAN)), ("123".into(), "12.3".into(), "1.23".into(), "0.00".into()));
        assert_eq!((cputime(65.5), cputime(3723.0)), ("1:05.50".into(), "1h02:03".into()));
        assert_eq!((uptime(9.0 * 86400.0 + 7200.0), uptime(3660.0)), ("9d 02:00".into(), "01:01".into()));
        assert_eq!((elapsed(3.0 * 86400.0 + 4.0 * 3600.0), elapsed(7300.0), elapsed(420.0)), ("3d 04h".into(), "2h 01m".into(), "7m".into()));
        assert_eq!([0.2, 30.0, 600.0, 5400.0, 2.0 * 86400.0].map(ago), ["now", "30 s ago", "10 min ago", "1.5 h ago", "2.0 d ago"]);
        assert_eq!((link("2.5 Gb/s"), link("867 Mb/s"), link("loopback")), ("2500 Mb/s".into(), "867 Mb/s".into(), "loopback".into()));
    }

    #[test]
    fn tree_signs() {
        assert_eq!((prefix("", false, false), prefix("", true, false), prefix("", true, true)), ("".into(), "− ".into(), "+ ".into()));
        assert_eq!(prefix("├ ", true, false), "├─ ");
        assert_eq!(prefix("│   └ ", true, true), "│     └─+ ");
    }

    #[test]
    fn open_files_in_the_words_of_lsof() {
        let f = |kind: &str, name: &str, more: Option<&str>| lsof(&OpenFile { fd: "3u".into(), kind: kind.into(), name: name.into(), more: more.map(Into::into), socket: false });
        let is = |a: (String, String), k: &str, n: &str| assert_eq!((a.0.as_str(), a.1.as_str()), (k, n));
        is(f("file", "/tmp/x", None), "REG", "/tmp/x");
        is(f("epoll", "eventpoll", None), "a_inode", "[eventpoll]");
        is(f("tcp", "127.0.0.1:5173, listens", None), "IPv4", "TCP 127.0.0.1:5173 (LISTEN)");
        is(f("tcp", "[::1]:22", Some("[::1]:4040 to [::1]:22")), "IPv6", "TCP [::1]:4040→[::1]:22 (ESTABLISHED)");
        is(f("tcp", "10.0.0.1:443, time wait", Some("10.0.0.2:9 to 10.0.0.1:443")), "IPv4", "TCP 10.0.0.2:9→10.0.0.1:443 (TIME_WAIT)");
        is(f("udp", "0.0.0.0:68", None), "IPv4", "UDP 0.0.0.0:68");
        is(f("unix", "a stream, connected", None), "unix", "type=STREAM (CONNECTED)");
        is(f("unix", "/run/user/1000/bus", None), "unix", "/run/user/1000/bus");
    }

    #[test]
    fn narrow_tables_drop_the_least_important_columns_first() {
        use ColId::*;
        let main = crate::columns::classic_screens()[0].cols.clone();
        assert_eq!(fit(&main, 0.), main, "not measured: all");
        assert_eq!(fit(&main, 5000.), main);
        let v = fit(&main, 600.);
        assert!(v.contains(&Cmd) && v.contains(&Cpu) && v.contains(&Pid) && !v.contains(&Pri) && !v.contains(&Ni));
        assert_eq!(fit(&main, 10.), [Cmd], "never the command");
        let mut all = ColId::ALL.to_vec();
        crate::columns::normalize_last(&mut all);
        assert_eq!(fit(&all, 10.), [Cmd], "every other column can go");
    }

    #[test]
    fn every_option_is_offered() {
        let ids = |v: &[(&'static str, &str, &str)]| v.iter().map(|o| o.0).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids(&DISPLAY_OPTS), ids(&crate::settings::DISPLAY_OPTS));
    }
}
