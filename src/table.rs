//! Which rows the process table shows, in which order, with which tree prefix:
//! hide kernel/user threads, one user, search (substring or `!regex`, a flat list of the
//! matches), sort, tree with folding (a folded branch carries the sum of what is inside).
//! Pure; unit-tested.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use regex::Regex;

use crate::columns::{ColId, compare};
use crate::format::one_line;
use crate::model::{Kind, ProcRow};

#[derive(Clone, Debug)]
pub struct Opts {
    pub tree: bool,
    /// Every parent counts its children, not only a folded one.
    pub sum: bool,
    pub hide_kernel: bool,
    pub hide_threads: bool,
    pub user: Option<u32>,
    pub sort: ColId,
    pub invert: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { tree: true, sum: false, hide_kernel: true, hide_threads: true, user: None, sort: ColId::Cpu, invert: false }
    }
}

/// The search: plain text matches what a row shows (its name, its command on one line, the
/// name with the arguments after it) case-insensitively; `!re` is a regex.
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

    /// Where it matches in a shown name, to mark it.
    pub fn hit(&self, name: &str) -> Option<Range<usize>> {
        let range = match self {
            Filter::All | Filter::Bad => return None,
            Filter::Text(t) => {
                let low = name.to_lowercase();
                // lowercasing may change lengths outside ASCII; then there is nothing to point at
                if low.len() != name.len() {
                    return None;
                }
                let i = low.find(t.as_str())?;
                i..i + t.len()
            }
            Filter::Regex(re) => re.find(name)?.range(),
        };
        (!range.is_empty() && name.get(range.clone()).is_some()).then_some(range)
    }

    pub fn matches(&self, r: &ProcRow) -> bool {
        let any = |hit: &dyn Fn(&str) -> bool| {
            let cmd = one_line(&r.cmd);
            hit(&r.name) || hit(&cmd) || (r.kind == Kind::Proc && cmd.split_once(' ').is_some_and(|(_, args)| hit(&format!("{} {}", r.name, args.trim()))))
        };
        match self {
            Filter::All => true,
            Filter::Text(t) => any(&|s| contains_ci(s, t)),
            Filter::Regex(re) => any(&|s| re.is_match(s)),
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

/// One visible line: an index into the rows plus its place in the tree.
#[derive(Clone, Debug)]
pub struct VisRow {
    pub ix: usize,
    /// Two characters per level: `├ `, `└ `, `│ `; empty at the root and in a list.
    pub rail: String,
    pub has_kids: bool,
    /// How many rows a folded branch hides.
    pub inside: usize,
    /// The row with its branch added up (cpu, memory, gpu, disk), where that is what to show.
    pub sum: Option<Rc<ProcRow>>,
}

impl VisRow {
    /// The row whose load figures to show.
    pub fn load<'a>(&'a self, rows: &'a [ProcRow]) -> &'a ProcRow {
        self.sum.as_deref().unwrap_or(&rows[self.ix])
    }
}

/// Rows that pass the hide/user switches (before the search).
fn base(r: &ProcRow, o: &Opts) -> bool {
    !(o.hide_kernel && r.kind == Kind::Kernel) && !(o.hide_threads && r.kind == Kind::Thread) && o.user.is_none_or(|u| r.uid == u)
}

/// How many rows the list would have for each user, and in all, whoever's it shows now; what
/// has just ended is not counted.
pub fn by_user(rows: &[ProcRow], o: &Opts, filter: &Filter) -> (usize, HashMap<u32, usize>) {
    let all = Opts { user: None, ..o.clone() };
    let mut by: HashMap<u32, usize> = HashMap::new();
    for r in rows.iter().filter(|r| r.state != 'X' && base(r, &all) && filter.matches(r)) {
        *by.entry(r.uid).or_default() += 1;
    }
    (by.values().sum(), by)
}

struct Tree<'a> {
    rows: &'a [ProcRow],
    kids: HashMap<u32, Vec<usize>>,
    collapsed: &'a HashSet<u32>,
    /// Whole branches: (sum, rows below).
    sums: HashMap<usize, (Rc<ProcRow>, usize)>,
}

/// Deeper than any real process tree: a guard against a cycle of parents.
const MAX_DEPTH: usize = 512;

impl Tree<'_> {
    fn kids(&self, i: usize) -> &[usize] {
        self.kids.get(&self.rows[i].pid).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Adds up the branch under `i`. A thread is counted as a line, but its load is already
    /// in its process.
    fn add_up(&mut self, i: usize, depth: usize) -> (Rc<ProcRow>, usize) {
        let mut sum = self.rows[i].clone();
        let mut below = 0;
        if depth < MAX_DEPTH {
            for k in self.kids(i).to_vec() {
                let (r, n) = self.add_up(k, depth + 1);
                below += n + 1;
                if r.kind != Kind::Thread {
                    sum.cpu += r.cpu;
                    sum.rss_kb += r.rss_kb;
                    sum.gpu += r.gpu;
                    sum.io_rate += r.io_rate;
                    sum.rd_rate += r.rd_rate;
                    sum.wr_rate += r.wr_rate;
                }
            }
        }
        let out = (Rc::new(sum), below);
        if below > 0 {
            self.sums.insert(i, out.clone());
        }
        out
    }

    fn push(&self, list: &[usize], rail: &str, depth: usize, out: &mut Vec<VisRow>) {
        for (k, &i) in list.iter().enumerate() {
            let last = k + 1 == list.len();
            let kids = self.kids(i);
            let closed = !kids.is_empty() && self.collapsed.contains(&self.rows[i].pid);
            let own = if depth == 0 { String::new() } else { format!("{rail}{}", if last { "└ " } else { "├ " }) };
            let sum = self.sums.get(&i);
            out.push(VisRow {
                ix: i,
                rail: own,
                has_kids: !kids.is_empty(),
                inside: if closed { sum.map(|s| s.1).unwrap_or(0) } else { 0 },
                sum: sum.map(|s| s.0.clone()),
            });
            if !closed && depth < MAX_DEPTH {
                let next = if depth == 0 { String::new() } else { format!("{rail}{}", if last { "  " } else { "│ " }) };
                self.push(kids, &next, depth + 1, out);
            }
        }
    }
}

pub fn build(rows: &[ProcRow], o: &Opts, filter: &Filter, collapsed: &HashSet<u32>) -> Vec<VisRow> {
    let order = |a: &ProcRow, b: &ProcRow| {
        let c = compare(a, b, o.sort);
        if o.invert { c.reverse() } else { c }
    };
    let mut shown: Vec<usize> = (0..rows.len()).filter(|&i| base(&rows[i], o) && filter.matches(&rows[i])).collect();
    // a search answers with a plain list of what it found; the tree of one user's processes
    // would have holes
    if !o.tree || o.user.is_some() || !matches!(filter, Filter::All) {
        shown.sort_by(|a, b| order(&rows[*a], &rows[*b]));
        return shown.into_iter().map(|ix| VisRow { ix, rail: String::new(), has_kids: false, inside: 0, sum: None }).collect();
    }
    // a row whose parent is not shown hangs off the root (0)
    let pids: HashSet<u32> = shown.iter().map(|&i| rows[i].pid).collect();
    let mut kids: HashMap<u32, Vec<usize>> = HashMap::new();
    for &i in &shown {
        let (pid, pp) = (rows[i].pid, rows[i].ppid);
        kids.entry(if pp != pid && pids.contains(&pp) { pp } else { 0 }).or_default().push(i);
    }
    let mut tree = Tree { rows, kids, collapsed, sums: HashMap::new() };
    if o.sum || !collapsed.is_empty() {
        for i in tree.kids.get(&0).cloned().unwrap_or_default() {
            tree.add_up(i, 0);
        }
        if !o.sum {
            tree.sums.retain(|i, _| collapsed.contains(&rows[*i].pid));
        }
    }
    let sums = &tree.sums;
    let load = |i: &usize| sums.get(i).map(|s| &*s.0).unwrap_or(&rows[*i]);
    for v in tree.kids.values_mut() {
        v.sort_by(|a, b| order(load(a), load(b)));
    }
    let mut out = Vec::with_capacity(shown.len());
    tree.push(tree.kids.get(&0).map(Vec::as_slice).unwrap_or(&[]), "", 0, &mut out);
    out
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

/// The processes above `pid`, its parent first.
pub fn ancestors(rows: &[ProcRow], pid: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut at = pid;
    while let Some(r) = rows.iter().find(|r| r.pid == at) {
        at = r.ppid;
        if at == 0 || at == pid || out.contains(&at) {
            break;
        }
        out.push(at);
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
            rd_rate: 0.0,
            wr_rate: 0.0,
            iowait: 0.0,
            gpu: 0.0,
            ioprio: None,
            unit: None,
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
        v.iter().map(|x| format!("{}{}", x.rail, rows[x.ix].name)).collect()
    }

    #[test]
    fn tree_with_prefixes_sorted_by_cpu() {
        let rows = sample();
        let v = build(&rows, &Opts::default(), &Filter::All, &HashSet::new());
        assert_eq!(
            names(&rows, &v),
            vec!["systemd", "├ systemd", "│ └ niri", "│   ├ zen", "│   └ kitty", "│     └ zsh", "│       └ nvim", "└ sshd"]
        );
    }

    #[test]
    fn folding_and_threads_and_kernel() {
        let rows = sample();
        let o = Opts { hide_kernel: false, hide_threads: false, ..Default::default() };
        let collapsed: HashSet<u32> = [812].into();
        let v = build(&rows, &o, &Filter::All, &collapsed);
        let n = names(&rows, &v);
        assert!(n.contains(&"│ └ niri".to_string()), "{n:?}");
        assert!(!n.iter().any(|x| x.ends_with("zen")));
        assert!(n.contains(&"kthreadd".to_string()));
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        let n = names(&rows, &v);
        assert!(n.iter().any(|x| x.ends_with("└ Compositor")), "{n:?}");
    }

    #[test]
    fn a_folded_branch_shows_what_is_inside() {
        let mut rows = sample();
        rows[7].rd_rate = 2.0;
        let collapsed: HashSet<u32> = [2201].into();
        let v = build(&rows, &Opts::default(), &Filter::All, &collapsed);
        let kitty = v.iter().find(|x| rows[x.ix].pid == 2201).unwrap();
        assert_eq!(kitty.inside, 2);
        let sum = kitty.load(&rows);
        assert_eq!((sum.cpu, sum.rss_kb, sum.rd_rate), (3.0, 22010 + 22400 + 33100, 2.0));
        // nothing else is added up
        assert!(v.iter().filter(|x| x.sum.is_some()).count() == 1);
        // the sum decides the order: kitty with its 31% inside goes over zen
        rows[8].cpu = 31.0;
        let v = build(&rows, &Opts::default(), &Filter::All, &collapsed);
        let pids: Vec<u32> = v.iter().map(|x| rows[x.ix].pid).collect();
        assert!(pids.iter().position(|p| *p == 2201) < pids.iter().position(|p| *p == 4821), "{pids:?}");
        // the option: every parent counts its children; threads are in their process already
        let o = Opts { sum: true, hide_threads: false, ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &HashSet::new());
        let zen = v.iter().find(|x| rows[x.ix].pid == 4821).unwrap();
        assert_eq!((zen.load(&rows).cpu, zen.inside), (30.0, 0));
        assert!((v[0].load(&rows).cpu - 67.6).abs() < 0.01);
    }

    #[test]
    fn a_parent_cycle_ends() {
        let rows = vec![r(1, 0, "init", 0.0, Kind::Proc), r(5, 6, "a", 0.0, Kind::Proc), r(6, 5, "b", 0.0, Kind::Proc)];
        let o = Opts { sum: true, ..Default::default() };
        assert_eq!(build(&rows, &o, &Filter::All, &HashSet::new()).len(), 1);
    }

    #[test]
    fn a_search_gives_a_flat_list() {
        let rows = sample();
        let v = build(&rows, &Opts::default(), &Filter::parse("systemd"), &HashSet::new());
        assert_eq!(names(&rows, &v), vec!["systemd", "systemd"]);
        assert_eq!(rows[v[0].ix].pid, 760, "in the table's order");
    }

    #[test]
    fn a_search_finds_what_the_row_shows() {
        let mut rows = vec![r(1, 0, "python3.14", 0.0, Kind::Proc)];
        rows[0].cmd = "/bin/python3 -c import time\ntime.sleep(600)".into();
        let finds = |q: &str| !build(&rows, &Opts::default(), &Filter::parse(q), &HashSet::new()).is_empty();
        assert!(finds("import time time.sleep"), "a line break is shown as a space");
        assert!(finds("!import.*sleep"));
        assert!(finds("python3.14 -C import"), "the name with the arguments after it");
        assert!(finds("/bin/python3 -c"));
        assert!(!finds("timetime"));
    }

    #[test]
    fn hits_in_a_name() {
        assert_eq!(Filter::parse("web").hit("Isolated Web Co"), Some(9..12));
        assert_eq!(Filter::parse("!b.*n").hit("WebExtensions"), Some(2..12));
        assert_eq!(Filter::parse("--flag").hit("zen"), None);
        assert_eq!(Filter::parse("").hit("zen"), None);
        assert_eq!(Filter::parse("!z*").hit("aaa"), None, "an empty match marks nothing");
    }

    #[test]
    fn regex_filter_and_bad_regex() {
        let rows = sample();
        let flat = Opts { tree: false, ..Default::default() };
        let v = build(&rows, &flat, &Filter::parse("!^(zen|kitty)$"), &HashSet::new());
        assert_eq!(v.len(), 2);
        assert!(matches!(Filter::parse("!("), Filter::Bad));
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
        // a list, whatever the tree switch says
        let o = Opts { user: Some(1000), ..Default::default() };
        let v = build(&rows, &o, &Filter::All, &[812].into());
        assert!(v.len() == 7 && v.iter().all(|x| x.rail.is_empty() && x.inside == 0));
    }

    #[test]
    fn users_are_counted_as_they_are_listed() {
        let mut rows = sample();
        rows[1].uid = 0;
        rows[2].uid = 0;
        rows.push(ProcRow { state: 'X', ..r(5000, 1, "sleep", 0.0, Kind::Proc) });
        for hide in [true, false] {
            for q in ["", "s"] {
                let (f, o) = (Filter::parse(q), Opts { hide_kernel: hide, hide_threads: hide, user: Some(0), ..Default::default() });
                let (all, by) = by_user(&rows, &o, &f);
                let lines = |user| build(&rows, &Opts { user, ..o.clone() }, &f, &HashSet::new()).iter().filter(|v| rows[v.ix].state != 'X').count();
                assert_eq!(all, lines(None));
                assert_eq!((by[&0], by[&1000]), (lines(Some(0)), lines(Some(1000))), "{hide} {q}");
            }
        }
        assert_eq!(by_user(&rows, &Opts::default(), &Filter::All).1[&0], 1, "without the kernel threads it hides");
    }

    #[test]
    fn descendants_and_parents() {
        let rows = sample();
        let mut d = with_descendants(&rows, 2201);
        d.sort();
        assert_eq!(d, vec![2201, 2240, 3310]);
        assert_eq!(ancestors(&rows, 2240), vec![2201, 812, 760, 1]);
        assert!(ancestors(&rows, 1).is_empty() && ancestors(&rows, 9).is_empty());
        let p = parents(&rows);
        assert!(p.contains(&812) && p.contains(&1) && !p.contains(&3310));
    }
}
