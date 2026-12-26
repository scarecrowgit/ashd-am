//! Process table columns and the tables (screens) made of them.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::model::ProcRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColId {
    Pid,
    Ppid,
    User,
    Pri,
    Ni,
    Virt,
    Res,
    Shr,
    S,
    Cpu,
    Graph,
    Mem,
    Time,
    Start,
    Thr,
    Gpu,
    Net,
    Iop,
    #[serde(rename = "iorate")]
    IoRate,
    /// Read now, MB/s.
    Rd,
    /// Written now, MB/s.
    Wr,
    #[serde(rename = "ior")]
    IoRead,
    #[serde(rename = "iow")]
    IoWrite,
    #[serde(rename = "iowait")]
    IoWait,
    /// The systemd unit.
    Unit,
    Cmd,
}

pub struct ColDef {
    pub header: &'static str,
    /// px; 0 = takes the rest (the name)
    pub width: f32,
    pub right: bool,
}

impl ColId {
    pub const ALL: [ColId; 26] = [
        ColId::Pid,
        ColId::Ppid,
        ColId::User,
        ColId::Pri,
        ColId::Ni,
        ColId::Virt,
        ColId::Res,
        ColId::Shr,
        ColId::S,
        ColId::Cpu,
        ColId::Graph,
        ColId::Mem,
        ColId::Time,
        ColId::Start,
        ColId::Thr,
        ColId::Gpu,
        ColId::Net,
        ColId::Iop,
        ColId::IoRate,
        ColId::Rd,
        ColId::Wr,
        ColId::IoRead,
        ColId::IoWrite,
        ColId::IoWait,
        ColId::Unit,
        ColId::Cmd,
    ];

    pub fn def(self) -> ColDef {
        let (header, width, right) = match self {
            ColId::Pid => ("PID", 44., true),
            ColId::Ppid => ("PPID", 44., true),
            ColId::User => ("USER", 74., false),
            ColId::Pri => ("PRI", 28., true),
            ColId::Ni => ("NI", 24., true),
            ColId::Virt => ("VIRT", 42., true),
            ColId::Res => ("RES", 38., true),
            ColId::Shr => ("SHR", 38., true),
            ColId::S => ("S", 8., true),
            ColId::Cpu => ("CPU%", 44., true),
            // the header says the range instead
            ColId::Graph => ("CURVE", 84., false),
            ColId::Mem => ("MEM%", 34., true),
            ColId::Time => ("TIME", 60., true),
            ColId::Start => ("START", 44., true),
            ColId::Thr => ("THR", 28., true),
            ColId::Gpu => ("GPU%", 36., true),
            ColId::Net => ("NET", 40., true),
            ColId::Iop => ("CLASS", 54., true),
            ColId::IoRate => ("DISK", 40., true),
            ColId::Rd => ("READ", 46., true),
            ColId::Wr => ("WRITE", 46., true),
            ColId::IoRead => ("READ ALL", 66., true),
            ColId::IoWrite => ("WRITE ALL", 66., true),
            ColId::IoWait => ("WAIT%", 44., true),
            ColId::Unit => ("UNIT", 150., false),
            ColId::Cmd => ("COMMAND", 0., false),
        };
        ColDef { header, width, right }
    }

    /// Its name in words, for the order button: the menu's for those it lists.
    pub fn word(self) -> &'static str {
        match self {
            ColId::Ppid => "Parent",
            ColId::Pri => "Priority",
            ColId::Ni => "Nice",
            ColId::Virt => "Virtual memory",
            // the menu orders by the same number
            ColId::Res => "Memory",
            ColId::Shr => "Shared memory",
            ColId::S => "State",
            ColId::Graph => "Curve",
            ColId::Net => "Network",
            ColId::Iop => "Disk class",
            ColId::Rd => "Reading",
            ColId::Wr => "Writing",
            ColId::IoRead => "Read in all",
            ColId::IoWrite => "Written in all",
            ColId::IoWait => "Waiting for the disk",
            ColId::Unit => "Unit",
            c => ORDERS.iter().find(|o| o.0 == c).map_or("", |o| o.1),
        }
    }
}

/// The order menu: column, name, key.
pub const ORDERS: [(ColId, &str, &str); 10] = [
    (ColId::Cpu, "Processor", "Shift+P"),
    (ColId::Mem, "Memory", "Shift+M"),
    (ColId::Time, "Time", "Shift+T"),
    (ColId::Gpu, "Graphics", ""),
    (ColId::IoRate, "Disk", ""),
    (ColId::Pid, "PID", ""),
    (ColId::User, "User", ""),
    (ColId::Start, "Started", ""),
    (ColId::Thr, "Threads", ""),
    (ColId::Cmd, "Name", ""),
];

/// Order of two rows by a column (before inversion); ties by pid.
pub fn compare(a: &ProcRow, b: &ProcRow, col: ColId) -> Ordering {
    let num = |x: f64, y: f64| y.partial_cmp(&x).unwrap_or(Ordering::Equal);
    let o = match col {
        ColId::Pid => num(a.pid as f64, b.pid as f64),
        ColId::Ppid => num(a.ppid as f64, b.ppid as f64),
        ColId::User => a.user.cmp(&b.user),
        ColId::Pri => num(a.prio as f64, b.prio as f64),
        ColId::Ni => num(a.nice as f64, b.nice as f64),
        ColId::Virt => num(a.virt_kb as f64, b.virt_kb as f64),
        ColId::Res | ColId::Mem => num(a.rss_kb as f64, b.rss_kb as f64),
        ColId::Shr => num(a.shr_kb as f64, b.shr_kb as f64),
        ColId::S => a.state.cmp(&b.state),
        ColId::Cpu | ColId::Graph => num(a.cpu as f64, b.cpu as f64),
        ColId::Time => num(a.time_s, b.time_s),
        ColId::Start => num(a.start_t, b.start_t),
        ColId::Thr => num(a.threads as f64, b.threads as f64),
        ColId::Gpu => num(a.gpu as f64, b.gpu as f64),
        ColId::Net => Ordering::Equal,
        ColId::Iop => a.ioprio.map(|p| p.short()).cmp(&b.ioprio.map(|p| p.short())),
        ColId::IoRate => num(a.io_rate as f64, b.io_rate as f64),
        ColId::Rd => num(a.rd_rate as f64, b.rd_rate as f64),
        ColId::Wr => num(a.wr_rate as f64, b.wr_rate as f64),
        ColId::IoRead => num(a.rd_bytes as f64, b.rd_bytes as f64),
        ColId::IoWrite => num(a.wr_bytes as f64, b.wr_bytes as f64),
        ColId::IoWait => num(a.iowait as f64, b.iowait as f64),
        // those in none come last
        ColId::Unit => (a.unit.is_none(), &a.unit).cmp(&(b.unit.is_none(), &b.unit)),
        ColId::Cmd => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    };
    o.then(a.pid.cmp(&b.pid))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub name: String,
    pub cols: Vec<ColId>,
}

pub fn default_screens() -> Vec<Screen> {
    use ColId::*;
    vec![
        Screen { name: "Main".into(), cols: vec![Cmd, Pid, User, Pri, Ni, Thr, Virt, Res, Shr, S, Cpu, Graph, Mem, Gpu, IoRate, Time, Start] },
        Screen { name: "Disk".into(), cols: vec![Cmd, Pid, User, Iop, Rd, Wr, Graph, IoRead, IoWrite, IoWait] },
    ]
}

/// Settings from before the name came first: a table the user never changed becomes today's
/// table, a changed one keeps its columns.
pub fn migrate_screens(screens: &mut [Screen]) {
    use ColId::*;
    let old: [(&str, &[ColId]); 2] =
        [("Main", &[Pid, User, Pri, Ni, Virt, Res, Shr, S, Cpu, Graph, Mem, Time, Cmd]), ("I/O", &[Pid, User, Iop, IoRate, IoRead, IoWrite, IoWait, Cmd])];
    for (sc, new) in old.iter().zip(default_screens()) {
        if let Some(s) = screens.iter_mut().find(|s| s.name == sc.0 && s.cols == sc.1) {
            *s = new;
        }
    }
}

/// The template for a new table.
pub fn new_screen(n: usize) -> Screen {
    use ColId::*;
    Screen { name: format!("Table {n}"), cols: vec![Cmd, Pid, User, Cpu, Mem, Gpu] }
}

/// Keep the name first and present; drop duplicates.
pub fn normalize(cols: &mut Vec<ColId>) {
    let mut seen = std::collections::HashSet::new();
    cols.retain(|c| *c != ColId::Cmd && seen.insert(*c));
    cols.insert(0, ColId::Cmd);
}

/// Table padding left + right, and the gap between columns.
pub const PAD: f32 = 20.;
pub const GAP: f32 = 12.;

/// What a crowded table does without, by its width.
const DROP_AT: [(f32, &[ColId]); 4] = [
    (1180., &[ColId::Start, ColId::Thr, ColId::Pri, ColId::Shr, ColId::Gpu, ColId::IoRate]),
    (780., &[ColId::Virt, ColId::Ni, ColId::User, ColId::IoRead, ColId::IoWrite]),
    (600., &[ColId::Graph, ColId::S]),
    (440., &[ColId::Pid, ColId::Time]),
];

/// The least important columns first: what still goes when the name has no room left.
const DROP_ORDER: [ColId; 25] = [
    ColId::Start,
    ColId::Thr,
    ColId::Pri,
    ColId::Shr,
    ColId::Ppid,
    ColId::Net,
    ColId::Unit,
    ColId::Virt,
    ColId::Ni,
    ColId::Iop,
    ColId::IoWait,
    ColId::IoRead,
    ColId::IoWrite,
    ColId::User,
    ColId::Gpu,
    ColId::Graph,
    ColId::S,
    ColId::Time,
    ColId::IoRate,
    ColId::Wr,
    ColId::Rd,
    ColId::Pid,
    ColId::Res,
    ColId::Mem,
    ColId::Cpu,
];

/// Room the name always keeps.
pub const NAME_MIN: f32 = 120.;

/// What is left for the name in a table `avail` px wide.
fn name_room(cols: &[ColId], avail: f32) -> f32 {
    avail - 2. * PAD - cols.iter().filter(|c| **c != ColId::Cmd).map(|c| c.def().width + GAP).sum::<f32>()
}

/// The columns of `cols` for a table `avail` px wide. While the name keeps a comfortable
/// share all of them stay; a crowded table loses groups of columns at fixed widths, and then
/// one at a time until the name has [`NAME_MIN`]. `avail <= 0` (not measured yet) keeps all.
pub fn fit(cols: &[ColId], avail: f32) -> Vec<ColId> {
    let mut out = cols.to_vec();
    if avail <= 0. || name_room(&out, avail) >= (avail * 0.275).min(250.) {
        return out;
    }
    for (_, drop) in DROP_AT.iter().filter(|(w, _)| avail <= *w) {
        out.retain(|c| !drop.contains(c));
    }
    for drop in DROP_ORDER {
        if name_room(&out, avail) >= NAME_MIN {
            break;
        }
        out.retain(|c| *c != drop);
    }
    out
}

/// The tables of the classic design, the command last.
pub fn classic_screens() -> Vec<Screen> {
    use ColId::*;
    vec![
        Screen { name: "Main".into(), cols: vec![Pid, User, Pri, Ni, Virt, Res, Shr, S, Cpu, Graph, Mem, Time, Cmd] },
        Screen { name: "I/O".into(), cols: vec![Pid, User, Iop, IoRate, IoRead, IoWrite, IoWait, Cmd] },
    ]
}

/// Lumen's tables for the classic design: its own two for those nobody changed, the others with
/// the command last.
pub fn to_classic(screens: &[Screen]) -> Vec<Screen> {
    let (new, old) = (default_screens(), classic_screens());
    screens
        .iter()
        .map(|s| match new.iter().position(|n| n == s) {
            Some(i) => old[i].clone(),
            None => {
                let mut s = s.clone();
                normalize_last(&mut s.cols);
                s
            }
        })
        .collect()
}

/// [`normalize`] for the classic design: the command is the last column.
pub fn normalize_last(cols: &mut Vec<ColId>) {
    normalize(cols);
    cols.rotate_left(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ColId::*;

    #[test]
    fn narrow_tables_drop_the_least_important_columns_first() {
        let [main, disk] = [0, 1].map(|i| default_screens()[i].cols.clone());
        assert_eq!(fit(&main, 0.), main, "not measured: all");
        assert_eq!(fit(&main, 1444.), main, "wide: all");
        // beside the panel at 1232, 914 and 606 px of window
        assert_eq!(fit(&main, 871.), [Cmd, Pid, User, Ni, Virt, Res, S, Cpu, Graph, Mem, Time]);
        assert_eq!(fit(&main, 610.), [Cmd, Pid, Res, S, Cpu, Graph, Mem, Time]);
        assert_eq!(fit(&main, 606.), [Cmd, Pid, Res, S, Cpu, Graph, Mem, Time]);
        assert_eq!(fit(&main, 590.), [Cmd, Pid, Res, Cpu, Mem, Time]);
        assert_eq!(fit(&main, 430.), [Cmd, Res, Cpu, Mem]);
        assert_eq!(fit(&disk, 871.), disk);
        assert_eq!(fit(&disk, 610.), [Cmd, Pid, Iop, Rd, Wr, Graph, IoWait]);
        // a small table of the user's own keeps what fits
        let own = vec![Cmd, Pid, Cpu, Gpu, Start];
        assert_eq!(fit(&own, 600.), own);
        assert_eq!(fit(&main, 10.), [Cmd], "never the name");
        // every column can go
        let mut all = ColId::ALL.to_vec();
        normalize(&mut all);
        assert_eq!(fit(&all, 10.), [Cmd]);
    }

    #[test]
    fn every_order_has_a_name_in_words() {
        for c in ColId::ALL {
            let w = c.word();
            assert!(!w.is_empty() && (w == "PID" || w[1..] == w[1..].to_lowercase()), "{c:?}: {w}");
        }
        assert!(ORDERS.iter().all(|o| o.0.word() == o.1));
    }

    #[test]
    fn serde_names_are_stable() {
        let s = serde_json::to_string(&[IoRate, IoRead, IoWrite, IoWait, Pid, S, Rd, Wr, Unit]).unwrap();
        assert_eq!(s, r#"["iorate","ior","iow","iowait","pid","s","rd","wr","unit"]"#);
    }

    #[test]
    fn units_in_order_the_kernel_last() {
        let row = |pid, unit: Option<&str>| ProcRow { pid, unit: unit.map(Into::into), ..Default::default() };
        let mut v = [row(1, None), row(2, Some("sshd.service")), row(3, Some("niri.service"))];
        v.sort_by(|a, b| compare(a, b, Unit));
        assert_eq!(v.map(|r| r.pid), [3, 2, 1]);
    }

    #[test]
    fn normalize_keeps_the_name_first() {
        let mut v = vec![Pid, Pid, Cpu, Cmd];
        normalize(&mut v);
        assert_eq!(v, [Cmd, Pid, Cpu]);
    }

    #[test]
    fn old_tables_migrate_unless_changed() {
        let old_main = vec![Pid, User, Pri, Ni, Virt, Res, Shr, S, Cpu, Graph, Mem, Time, Cmd];
        let mut v = vec![
            Screen { name: "Main".into(), cols: old_main },
            Screen { name: "I/O".into(), cols: vec![Pid, IoRate, Cmd] },
            Screen { name: "Mine".into(), cols: vec![Pid, Cmd] },
        ];
        migrate_screens(&mut v);
        assert_eq!(v[0], default_screens()[0]);
        assert_eq!((v[1].name.as_str(), v[1].cols.len()), ("I/O", 3), "a changed one stays");
        assert_eq!(v[2].cols, [Pid, Cmd]);
    }
}
