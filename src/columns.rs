//! Process table columns and screens (htop's "Screens & columns").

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
    #[serde(rename = "ior")]
    IoRead,
    #[serde(rename = "iow")]
    IoWrite,
    #[serde(rename = "iowait")]
    IoWait,
    Cmd,
}

pub struct ColDef {
    pub header: &'static str,
    /// px; 0 = takes the rest (Command)
    pub width: f32,
    pub right: bool,
}

impl ColId {
    pub const ALL: [ColId; 23] = [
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
        ColId::IoRead,
        ColId::IoWrite,
        ColId::IoWait,
        ColId::Cmd,
    ];

    pub fn def(self) -> ColDef {
        let (header, width, right) = match self {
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
            ColId::IoRead => ("DISK READ", 84., true),
            ColId::IoWrite => ("DISK WRITE", 88., true),
            ColId::IoWait => ("IOWAIT%", 64., true),
            ColId::Cmd => ("Command", 0., false),
        };
        ColDef { header, width, right }
    }
}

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
        ColId::IoRead => num(a.rd_bytes as f64, b.rd_bytes as f64),
        ColId::IoWrite => num(a.wr_bytes as f64, b.wr_bytes as f64),
        ColId::IoWait => num(a.iowait as f64, b.iowait as f64),
        ColId::Cmd => a.cmd.to_lowercase().cmp(&b.cmd.to_lowercase()),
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
        Screen { name: "Main".into(), cols: vec![Pid, User, Pri, Ni, Virt, Res, Shr, S, Cpu, Graph, Mem, Time, Cmd] },
        Screen { name: "I/O".into(), cols: vec![Pid, User, Iop, IoRate, IoRead, IoWrite, IoWait, Cmd] },
    ]
}

/// The template for "+ new screen".
pub fn new_screen(n: usize) -> Screen {
    use ColId::*;
    Screen { name: format!("Screen {n}"), cols: vec![Pid, User, Cpu, Mem, Gpu, Net, Cmd] }
}

/// Keep Command last and present; drop duplicates.
pub fn normalize(cols: &mut Vec<ColId>) {
    let mut seen = std::collections::HashSet::new();
    cols.retain(|c| *c != ColId::Cmd && seen.insert(*c));
    cols.push(ColId::Cmd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_names_match_mock_ids() {
        let s = serde_json::to_string(&[ColId::IoRate, ColId::IoRead, ColId::IoWrite, ColId::IoWait, ColId::Pid, ColId::S]).unwrap();
        assert_eq!(s, r#"["iorate","ior","iow","iowait","pid","s"]"#);
    }

    #[test]
    fn normalize_keeps_cmd_last() {
        let mut v = vec![ColId::Cmd, ColId::Pid, ColId::Pid, ColId::Cpu];
        normalize(&mut v);
        assert_eq!(v, vec![ColId::Pid, ColId::Cpu, ColId::Cmd]);
    }
}
