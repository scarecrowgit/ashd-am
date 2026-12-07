//! Which rows the process table shows, in which order, with which tree prefix:
//! hide kernel/user threads, one user, filter (substring or `!regex`), sort, tree with
//! folding. Pure; unit-tested.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::columns::{ColId, compare};
use crate::model::{Kind, ProcRow};

#[derive(Clone, Debug)]
pub struct Opts {
    pub tree: bool,
    pub hide_kernel: bool,
    pub hide_threads: bool,
    pub user: Option<u32>,
    pub sort: ColId,
    pub invert: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { tree: true, hide_kernel: true, hide_threads: true, user: None, sort: ColId::Cpu, invert: false }
    }
}

/// The F4 filter: plain text matches name + command case-insensitively; `!re` is a regex.
pub enum Filter {
    All,
    Text(String),
    Regex(Regex),
    /// `!` followed by an invalid regex: matches nothing.
    Bad,
}

impl Filter {
    pub fn parse(q: &str) -> Filter {
        let q = q.trim();
        if q.is_empty() {
            return Filter::All;
        }
        if let Some(re) = q.strip_prefix('!') {
            if re.is_empty() {
                return Filter::All;
            }
            return match regex::RegexBuilder::new(re).case_insensitive(true).size_limit(1 << 20).build() {
                Ok(r) => Filter::Regex(r),
                Err(_) => Filter::Bad,
            };
        }
        Filter::Text(q.to_lowercase())
    }

    pub fn is_regex(&self) -> bool {
        matches!(self, Filter::Regex(_) | Filter::Bad)
    }

    pub fn matches(&self, r: &ProcRow) -> bool {
        match self {
            Filter::All => true,
            Filter::Text(t) => contains_ci(&r.name, t) || contains_ci(&r.cmd, t),
            Filter::Regex(re) => re.is_match(&r.name) || re.is_match(&r.cmd),
            Filter::Bad => false,
        }
    }
}

fn contains_ci(hay: &str, lower_needle: &str) -> bool {
    if hay.is_ascii() && lower_needle.is_ascii() {
        let h = hay.as_bytes();
        let n = lower_needle.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b));
    }
    hay.to_lowercase().contains(lower_needle)
}

/// One visible line: an index into the rows plus its tree decoration.
#[derive(Clone, Debug, PartialEq)]
pub struct VisRow {
    pub ix: usize,
    pub prefix: String,
    pub has_kids: bool,
}

/// Rows that pass the hide/user switches (before the text filter).
fn base(r: &ProcRow, o: &Opts) -> bool {
    !(o.hide_kernel && r.kind == Kind::Kernel) && !(o.hide_threads && r.kind == Kind::Thread) && o.user.is_none_or(|u| r.uid == u)
}

pub fn build(rows: &[ProcRow], o: &Opts, filter: &Filter, collapsed: &HashSet<u32>) -> Vec<VisRow> {
    let cmp = |a: &usize, b: &usize| {
        let c = compare(&rows[*a], &rows[*b], o.sort);
        if o.invert { c.reverse() } else { c }
    };
    let by_pid: HashMap<u32, usize> = rows.iter().enumerate().filter(|(_, r)| base(r, o)).map(|(i, r)| (r.pid, i)).collect();
    let mut keep: HashSet<usize> = HashSet::new();
    for &i in by_pid.values() {
        if filter.matches(&rows[i]) {
            keep.insert(i);
            if o.tree {
                let mut p = rows[i].ppid;
                let mut guard = 0;
                while let Some(&pi) = by_pid.get(&p) {
                    if !keep.insert(pi) || guard > 4096 {
                        break;
                    }
                    p = rows[pi].ppid;
                    guard += 1;
                }
            }
        }
    }
    if !o.tree {
        let mut v: Vec<usize> = keep.into_iter().collect();
        v.sort_by(cmp);
        return v.into_iter().map(|ix| VisRow { ix, prefix: String::new(), has_kids: false }).collect();
    }
    // children lists; a row whose parent is not shown hangs off the root (0)
    let mut kids: HashMap<u32, Vec<usize>> = HashMap::new();
    for &i in &keep {
        let pp = rows[i].ppid;
        let parent = match by_pid.get(&pp) {
            Some(pi) if keep.contains(pi) && pp != rows[i].pid => pp,
            _ => 0,
        };
        kids.entry(parent).or_default().push(i);
    }
    for v in kids.values_mut() {
        v.sort_by(cmp);
    }
    let mut out = Vec::with_capacity(keep.len());
    #[allow(clippy::too_many_arguments)]
    fn push_children(
        kids: &HashMap<u32, Vec<usize>>,
        rows: &[ProcRow],
        parent: u32,
        prefix: &str,
        depth: usize,
        collapsed: &HashSet<u32>,
        out: &mut Vec<VisRow>,
        guard: usize,
    ) {
        let Some(ch) = kids.get(&parent) else { return };
        if guard > 512 {
            return;
        }
        let n = ch.len();
        for (k, &i) in ch.iter().enumerate() {
            let r = &rows[i];
            let last = k == n - 1;
            let has = kids.get(&r.pid).is_some_and(|c| !c.is_empty()) && r.pid != parent;
            let closed = collapsed.contains(&r.pid);
            let pre = if depth == 0 {
                if has { if closed { "+ ".to_string() } else { "− ".to_string() } } else { String::new() }
            } else {
                format!("{prefix}{}{}", if last { "└─" } else { "├─" }, if has && closed { "+ " } else { " " })
            };
            out.push(VisRow { ix: i, prefix: pre, has_kids: has });
            if has && !closed {
                let next = if depth == 0 { String::new() } else { format!("{prefix}{}", if last { "   " } else { "│  " }) };
                push_children(kids, rows, r.pid, &next, depth + 1, collapsed, out, guard + 1);
            }
        }
    }
    push_children(&kids, rows, 0, "", 0, collapsed, &mut out, 0);
    out
}

/// Next row (wrapping, starting at `from`) whose name or command contains `text`.
pub fn find(rows: &[ProcRow], vis: &[VisRow], from: usize, text: &str) -> Option<usize> {
    if text.is_empty() || vis.is_empty() {
        return None;
    }
    let t = text.to_lowercase();
    (0..vis.len()).map(|j| (from + j) % vis.len()).find(|&j| {
        let r = &rows[vis[j].ix];
        contains_ci(&r.name, &t) || contains_ci(&r.cmd, &t)
    })
}

/// `pid` and all its descendant processes (not threads) — the `c` key.
pub fn with_descendants(rows: &[ProcRow], pid: u32) -> Vec<u32> {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for r in rows.iter().filter(|r| r.kind != Kind::Thread) {
        kids.entry(r.ppid).or_default().push(r.pid);
    }
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() && out.len() < 100_000 {
        if let Some(c) = kids.get(&out[i]) {
            for k in c {
                if !out.contains(k) {
                    out.push(*k);
                }
            }
        }
        i += 1;
    }
    out
}

/// Pids that have children among `rows` (for `*` collapse-all).
pub fn parents(rows: &[ProcRow]) -> HashSet<u32> {
    let pids: HashSet<u32> = rows.iter().map(|r| r.pid).collect();
    rows.iter().filter(|r| pids.contains(&r.ppid) && r.ppid != r.pid).map(|r| r.ppid).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn r(pid: u32, ppid: u32, name: &str, cpu: f32, kind: Kind) -> ProcRow {
        ProcRow {
            key: pid,
            pid,
            ppid,
            kind,
            uid: if name == "sshd" { 0 } else { 1000 },
            user: Arc::from("u"),
            name: Arc::from(name),
            cmd: Arc::from(format!("/usr/bin/{name} --flag").as_str()),
            state: 'S',
            prio: 20,
            nice: 0,
            threads: 1,
            cpu,
            rss_kb: (pid as u64) * 10,
            virt_kb: 0,
            shr_kb: 0,
            time_s: 0.0,
            start_t: 0.0,
            rd_bytes: 0,
            wr_bytes: 0,
            io_rate: 0.0,
            iowait: 0.0,
            gpu: 0.0,
            ioprio: None,
        }
    }

    fn sample() -> Vec<ProcRow> {
        vec![
            r(1, 0, "systemd", 0.1, Kind::Proc),
            r(2, 0, "kthreadd", 0.0, Kind::Kernel),
            r(14, 2, "ksoftirqd/0", 0.0, Kind::Kernel),
            r(600, 1, "sshd", 0.0, Kind::Proc),
            r(760, 1, "systemd", 0.5, Kind::Proc),
            r(812, 760, "niri", 5.0, Kind::Proc),
            r(2201, 812, "kitty", 1.0, Kind::Proc),
            r(2240, 2201, "zsh", 0.0, Kind::Proc),
            r(3310, 2240, "nvim", 2.0, Kind::Proc),
            r(4821, 812, "zen", 30.0, Kind::Proc),
            r(4822, 4821, "Compositor", 3.0, Kind::Thread),
        ]
    }

    fn names(rows: &[ProcRow], v: &[VisRow]) -> Vec<String> {
        v.iter().map(|x| format!("{}{}", x.prefix, rows[x.ix].name)).collect()
    }

    #[test]
    fn tree_with_prefixes_sorted_by_cpu() {
        let rows = sample();
        let v = build(&rows, &Opts::default(), &Filter::All, &HashSet::new());
        assert_eq!(
            names(&rows, &v),
            vec!["− systemd", "├─ systemd", "│  └─ niri", "│     ├─ zen", "│     └─ kitty", "│        └─ zsh", "│           └─ nvim", "└─ sshd",]
        );
    }

    #[test]
    fn folding_and_threads_and_kernel() {
        let rows = sample();
        let o = Opts { hide_kernel: false, hide_threads: false, ..Default::default() };
        let collapsed: HashSet<u32> = [812].into();
        let v = build(&rows, &o, &Filter::All, &collapsed);
        let n = names(&rows, &v);
        assert!(n.contains(&"│  └─+ niri".to_string()), "{n:?}");
        assert!(!n.iter().any(|x| x.ends_with("zen")));
        assert!(n.contains(&"− kthreadd".to_string()));
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        let n = names(&rows, &v);
        assert!(n.iter().any(|x| x.ends_with("└─ Compositor")), "{n:?}");
    }

    #[test]
    fn filter_keeps_ancestors_in_tree_only() {
        let rows = sample();
        let f = Filter::parse("nvim");
        let v = build(&rows, &Opts::default(), &f, &HashSet::new());
        let n: Vec<&str> = v.iter().map(|x| &*rows[x.ix].name).collect();
        assert_eq!(n, vec!["systemd", "systemd", "niri", "kitty", "zsh", "nvim"]);
        let flat = Opts { tree: false, ..Default::default() };
        let v = build(&rows, &flat, &f, &HashSet::new());
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn regex_filter_and_bad_regex() {
        let rows = sample();
        let flat = Opts { tree: false, ..Default::default() };
        let v = build(&rows, &flat, &Filter::parse("!^(zen|kitty)$"), &HashSet::new());
        assert_eq!(v.len(), 2);
        assert!(Filter::parse("!(").is_regex());
        assert!(build(&rows, &flat, &Filter::parse("!("), &HashSet::new()).is_empty());
        assert!(matches!(Filter::parse("!"), Filter::All));
        // case-insensitive text
        assert_eq!(build(&rows, &flat, &Filter::parse("NIRI"), &HashSet::new()).len(), 1);
    }

    #[test]
    fn list_sorting_and_invert() {
        let rows = sample();
        let o = Opts { tree: false, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        assert_eq!(&*rows[v[0].ix].name, "zen");
        let o = Opts { tree: false, invert: true, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        assert_eq!(&*rows[v.last().unwrap().ix].name, "zen");
        let o = Opts { tree: false, sort: ColId::Cmd, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        assert_eq!(&*rows[v[0].ix].name, "kitty");
        let o = Opts { tree: false, sort: ColId::Pid, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        assert_eq!(rows[v[0].ix].pid, 4821, "numbers sort descending like htop");
    }

    #[test]
    fn user_filter() {
        let rows = sample();
        let o = Opts { tree: false, user: Some(0), ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        assert_eq!(v.len(), 1);
        assert_eq!(&*rows[v[0].ix].name, "sshd");
    }

    #[test]
    fn search_wraps() {
        let rows = sample();
        let o = Opts { tree: false, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        let first = find(&rows, &v, 0, "systemd").unwrap();
        let second = find(&rows, &v, first + 1, "systemd").unwrap();
        assert_ne!(first, second);
        assert_eq!(find(&rows, &v, second + 1, "systemd"), Some(first));
        assert_eq!(find(&rows, &v, 0, "nope"), None);
    }

    #[test]
    fn descendants_and_parents() {
        let rows = sample();
        let mut d = with_descendants(&rows, 2201);
        d.sort();
        assert_eq!(d, vec![2201, 2240, 3310]);
        let p = parents(&rows);
        assert!(p.contains(&812) && p.contains(&1) && !p.contains(&3310));
    }
}
