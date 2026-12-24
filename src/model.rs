//! Data types shared by the sampler, the history store and the views.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::sys::procfs::CpuSplit;

/// History identity of one process instance (a pid is reused; a key never is).
pub type Key = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// A userland process.
    #[default]
    Proc,
    /// A userland thread (live only, never in history).
    Thread,
    /// A kernel thread (`PidStat::is_kernel`).
    Kernel,
}

/// I/O scheduling priority (ioprio_get).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPrio {
    /// 0 none (follows nice → best-effort), 1 realtime, 2 best-effort, 3 idle.
    pub class: u8,
    pub level: u8,
}

impl IoPrio {
    /// `B4`, `R0`, `id`.
    pub fn short(&self) -> String {
        match self.class {
            1 => format!("R{}", self.level),
            3 => "id".into(),
            _ => format!("B{}", self.level),
        }
    }
    /// `best 4`, `real 0`, `idle`.
    pub fn words(&self) -> String {
        match self.class {
            1 => format!("real {}", self.level),
            3 => "idle".into(),
            _ => format!("best {}", self.level),
        }
    }
    /// The effective level of class 0 ("none"): (nice + 20) / 5, like the kernel.
    pub fn from_raw(raw: i32, nice: i32) -> Self {
        let class = ((raw >> 13) & 0x7) as u8;
        let level = (raw & 0xff) as u8;
        if class == 0 { IoPrio { class: 2, level: ((nice + 20) / 5).clamp(0, 7) as u8 } } else { IoPrio { class, level: level.min(7) } }
    }
}

/// One process (or thread) at one moment — a table row, live or from history.
#[derive(Clone, Debug, Default)]
pub struct ProcRow {
    pub key: Key,
    pub pid: u32,
    pub ppid: u32,
    pub kind: Kind,
    pub uid: u32,
    pub user: Arc<str>,
    pub name: Arc<str>,
    pub cmd: Arc<str>,
    pub state: char,
    pub prio: i32,
    pub nice: i32,
    pub threads: u32,
    /// % of one core (Irix mode).
    pub cpu: f32,
    pub rss_kb: u64,
    pub virt_kb: u64,
    pub shr_kb: u64,
    /// Cumulative cpu time, seconds.
    pub time_s: f64,
    /// Unix time the process started.
    pub start_t: f64,
    pub rd_bytes: u64,
    pub wr_bytes: u64,
    /// Disk read + write, MB/s.
    pub io_rate: f32,
    /// Its two halves.
    pub rd_rate: f32,
    pub wr_rate: f32,
    /// % of time blocked on I/O (delay accounting; 0 when the kernel does not count it).
    pub iowait: f32,
    /// GPU engine busy %, from DRM fdinfo (own processes only).
    pub gpu: f32,
    pub ioprio: Option<IoPrio>,
    /// The systemd unit it runs in.
    pub unit: Option<Arc<str>>,
}

impl ProcRow {
    /// The process a thread belongs to, or itself.
    pub fn owner_pid(&self) -> u32 {
        if self.kind == Kind::Thread { self.ppid } else { self.pid }
    }
}

/// Network interface rates in one frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetPoint {
    #[serde(rename = "i")]
    pub iface: String,
    /// MB/s
    #[serde(rename = "d")]
    pub down: f32,
    #[serde(rename = "u")]
    pub up: f32,
    /// Counters since boot, bytes.
    #[serde(rename = "rx")]
    pub rx_total: f64,
    #[serde(rename = "tx")]
    pub tx_total: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GpuPoint {
    #[serde(rename = "u")]
    pub util: f32,
    /// GiB
    #[serde(rename = "vu")]
    pub vram_used: f32,
    #[serde(rename = "vt")]
    pub vram_total: f32,
    /// W
    #[serde(rename = "p")]
    pub power: f32,
    #[serde(rename = "pc")]
    pub power_cap: f32,
    /// °C
    #[serde(rename = "c")]
    pub temp: f32,
    /// MHz
    #[serde(rename = "s")]
    pub sclk: f32,
    /// rpm
    #[serde(rename = "f")]
    pub fan: f32,
    // the other engines, % (None: this card does not tell)
    #[serde(rename = "v", default, skip_serializing_if = "Option::is_none")]
    pub video: Option<f32>,
    #[serde(rename = "cp", default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<f32>,
}

/// the busiest whole disk of a moment (the one with `/` unless another is clearly busier).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DiskPoint {
    #[serde(rename = "n")]
    pub name: String,
    /// % of the time it had work.
    #[serde(rename = "b")]
    pub busy: f32,
    /// ms per request (None: there were none).
    #[serde(rename = "w", default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<f32>,
    /// °C
    #[serde(rename = "c", default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<f32>,
}

/// mean of the values there are.
fn mean(v: impl Iterator<Item = Option<f32>>) -> Option<f32> {
    let (s, n) = v.flatten().fold((0.0, 0u32), |(s, n), x| (s + x, n + 1));
    (n > 0).then(|| s / n as f32)
}

/// System totals at one moment (history unit; also part of every live snapshot).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SysFrame {
    pub t: f64,
    /// Busy % of the whole machine.
    pub cpu: f32,
    #[serde(default)]
    pub cores: Vec<f32>,
    #[serde(default)]
    pub usr: f32,
    #[serde(default)]
    pub sys: f32,
    #[serde(default)]
    pub nice: f32,
    #[serde(default)]
    pub irq: f32,
    #[serde(default)]
    pub iow: f32,
    #[serde(default)]
    pub load: [f32; 3],
    /// GiB
    pub mem: f32,
    #[serde(default)]
    pub shm: f32,
    #[serde(default)]
    pub buf: f32,
    #[serde(default)]
    pub cache: f32,
    #[serde(default)]
    pub avail: f32,
    #[serde(default)]
    pub mtot: f32,
    #[serde(default)]
    pub swap: f32,
    #[serde(default)]
    pub stot: f32,
    /// MB/s
    #[serde(default)]
    pub dr: f32,
    #[serde(default)]
    pub dw: f32,
    #[serde(default)]
    pub net: Vec<NetPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctemp: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq: Option<f32>,
    /// processes, threads, kernel threads, running
    #[serde(default)]
    pub tasks: [u32; 4],
    /// °C per die ([`Machine::dies`]); empty when the sensors do not tell them apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dtemp: Vec<f32>,
    /// the busiest disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskPoint>,
}

impl SysFrame {
    pub fn net_of(&self, iface: &str) -> Option<&NetPoint> {
        self.net.iter().find(|n| n.iface == iface)
    }

    /// Average of frames (rollups). `t` is the caller's.
    pub fn average(frames: &[SysFrame], t: f64) -> SysFrame {
        let n = frames.len().max(1) as f32;
        let mut out = SysFrame { t, ..Default::default() };
        let ncores = frames.iter().map(|f| f.cores.len()).max().unwrap_or(0);
        out.cores = vec![0.0; ncores];
        let mut gpu_n = 0.0;
        let mut gpu = GpuPoint::default();
        let (mut ct_n, mut ct, mut fq_n, mut fq) = (0.0, 0.0, 0.0, 0.0);
        let mut tasks = [0f32; 4];
        for f in frames {
            out.cpu += f.cpu / n;
            for (i, c) in f.cores.iter().enumerate() {
                out.cores[i] += c / n;
            }
            out.usr += f.usr / n;
            out.sys += f.sys / n;
            out.nice += f.nice / n;
            out.irq += f.irq / n;
            out.iow += f.iow / n;
            for i in 0..3 {
                out.load[i] += f.load[i] / n;
            }
            out.mem += f.mem / n;
            out.shm += f.shm / n;
            out.buf += f.buf / n;
            out.cache += f.cache / n;
            out.avail += f.avail / n;
            out.mtot = out.mtot.max(f.mtot);
            out.swap += f.swap / n;
            out.stot = out.stot.max(f.stot);
            out.dr += f.dr / n;
            out.dw += f.dw / n;
            for p in &f.net {
                match out.net.iter_mut().find(|q| q.iface == p.iface) {
                    Some(q) => {
                        q.down += p.down / n;
                        q.up += p.up / n;
                        q.rx_total = q.rx_total.max(p.rx_total);
                        q.tx_total = q.tx_total.max(p.tx_total);
                    }
                    None => out.net.push(NetPoint { iface: p.iface.clone(), down: p.down / n, up: p.up / n, rx_total: p.rx_total, tx_total: p.tx_total }),
                }
            }
            if let Some(g) = &f.gpu {
                gpu_n += 1.0;
                gpu.util += g.util;
                gpu.vram_used += g.vram_used;
                gpu.vram_total = gpu.vram_total.max(g.vram_total);
                gpu.power += g.power;
                gpu.power_cap = gpu.power_cap.max(g.power_cap);
                gpu.temp += g.temp;
                gpu.sclk += g.sclk;
                gpu.fan += g.fan;
            }
            if let Some(c) = f.ctemp {
                ct_n += 1.0;
                ct += c;
            }
            if let Some(c) = f.freq {
                fq_n += 1.0;
                fq += c;
            }
            for (acc, v) in tasks.iter_mut().zip(f.tasks) {
                *acc += v as f32 / n;
            }
        }
        if gpu_n > 0.0 {
            gpu.util /= gpu_n;
            gpu.vram_used /= gpu_n;
            gpu.power /= gpu_n;
            gpu.temp /= gpu_n;
            gpu.sclk /= gpu_n;
            gpu.fan /= gpu_n;
            gpu.video = mean(frames.iter().map(|f| f.gpu.as_ref()?.video));
            gpu.copy = mean(frames.iter().map(|f| f.gpu.as_ref()?.copy));
            out.gpu = Some(gpu);
        }
        if ct_n > 0.0 {
            out.ctemp = Some(ct / ct_n);
        }
        if fq_n > 0.0 {
            out.freq = Some(fq / fq_n);
        }
        out.tasks = tasks.map(|v| v.round() as u32);
        let dies = frames.iter().map(|f| f.dtemp.len()).max().unwrap_or(0);
        out.dtemp = (0..dies).filter_map(|i| mean(frames.iter().map(|f| f.dtemp.get(i).copied()))).collect();
        if let Some(name) = frames.iter().rev().find_map(|f| f.disk.as_ref()).map(|d| d.name.clone()) {
            let same = || frames.iter().filter_map(|f| f.disk.as_ref()).filter(|d| d.name == name);
            out.disk = Some(DiskPoint {
                busy: mean(same().map(|d| Some(d.busy))).unwrap_or(0.0),
                wait: mean(same().map(|d| d.wait)),
                temp: mean(same().map(|d| d.temp)),
                name,
            });
        }
        out
    }
}

/// What the battery says it is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatStatus {
    #[serde(rename = "c")]
    Charging,
    #[serde(rename = "d")]
    Discharging,
    #[serde(rename = "f")]
    Full,
    /// On the charger but not charging ("Not charging" with mains online: a charge limit).
    #[serde(rename = "n")]
    Held,
    #[default]
    #[serde(rename = "u")]
    Unknown,
}

/// The system battery as read live (static facts included; not stored in history).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatteryInfo {
    /// sysfs name (`BAT1`).
    pub name: String,
    /// 0..=100.
    pub level: f32,
    pub status: BatStatus,
    /// |power| out of (discharging) or into (charging) the battery, W.
    pub watts: Option<f32>,
    /// Energy now / full / design, Wh.
    pub energy: Option<f32>,
    pub full: Option<f32>,
    pub design: Option<f32>,
    pub cycles: Option<u32>,
    /// V
    pub volts: Option<f32>,
    /// A Mains supply exists and is online (`None`: no mains supply reported).
    pub ac: Option<bool>,
}

impl BatteryInfo {
    /// Full capacity against the design capacity, %.
    pub fn health(&self) -> Option<f32> {
        let (f, d) = (self.full?, self.design?);
        (f > 0.0 && d > 0.0).then(|| f / d * 100.0)
    }
}

/// RAPL averages from the root helper (`/run/ashd-power/rapl.json`), W.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rapl {
    pub t_ms: u64,
    /// The whole CPU package (cores + integrated GPU + rest of the SoC).
    pub package: f32,
    pub cores: f32,
    pub gpu: f32,
    /// Platform total where the firmware has it. Reads about half the battery's draw on the
    /// Surface Laptop 4, so it is never shown as the machine's total.
    pub psys: Option<f32>,
}

/// One power sample: battery, mains, panel, RAPL and the clocks that tell sleep from a
/// missing sample. The unit of `power.jsonl`, written by the app and by `--record-power`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerFrame {
    /// Unix time (wall clock; may jump).
    pub t: f64,
    /// CLOCK_BOOTTIME, s: elapsed since boot including suspend (never jumps; resets on boot).
    #[serde(rename = "up")]
    pub up: f64,
    /// CLOCK_BOOTTIME − CLOCK_MONOTONIC, s: time spent suspended since boot.
    #[serde(rename = "sl")]
    pub slept: f64,
    /// %
    #[serde(rename = "l")]
    pub level: f32,
    #[serde(rename = "s")]
    pub status: BatStatus,
    #[serde(rename = "w", default, skip_serializing_if = "Option::is_none")]
    pub watts: Option<f32>,
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<f32>,
    #[serde(rename = "ef", default, skip_serializing_if = "Option::is_none")]
    pub full: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac: Option<bool>,
    /// Internal panel on (`None`: no internal panel found, unknown).
    #[serde(rename = "scr", default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<bool>,
    /// RAPL package / cores / GPU, W (only when the helper's file is fresh).
    #[serde(rename = "pk", default, skip_serializing_if = "Option::is_none")]
    pub pkg_w: Option<f32>,
    #[serde(rename = "co", default, skip_serializing_if = "Option::is_none")]
    pub cores_w: Option<f32>,
    #[serde(rename = "gp", default, skip_serializing_if = "Option::is_none")]
    pub gpu_w: Option<f32>,
}

impl PowerFrame {
    /// On the charger: mains online, or (no mains supply reported) the battery says so.
    pub fn plugged(&self) -> bool {
        self.ac.unwrap_or(matches!(self.status, BatStatus::Charging | BatStatus::Full | BatStatus::Held))
    }
    pub fn discharging(&self) -> bool {
        self.status == BatStatus::Discharging
    }
    /// The whole machine's draw: the battery's watts while it discharges, else unknown.
    pub fn draw(&self) -> Option<f32> {
        if self.discharging() { self.watts } else { None }
    }
    /// Watts going into the battery while charging.
    pub fn charge_rate(&self) -> Option<f32> {
        if self.status == BatStatus::Charging { self.watts } else { None }
    }
    /// Energy now, or level × full when only one of them is known.
    pub fn wh(&self) -> Option<f64> {
        self.energy.map(|e| e as f64).or_else(|| self.full.map(|f| f as f64 * self.level as f64 / 100.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    Run,
    Info,
    Warn,
    Err,
}

/// A mark on the event lane above the charts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub t: f64,
    pub kind: EventKind,
    pub text: String,
    // history: how long it lasted
    /// The last moment it was seen going on: moves with the clock while it does. `None` for a
    /// mark at one moment and for everything written before events had an end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

/// A mounted filesystem in the mem box.
#[derive(Clone, Debug, Default)]
pub struct DiskUse {
    pub dir: String,
    pub used: u64,
    pub size: u64,
    /// MB/s
    pub r: f32,
    pub w: f32,
}

#[derive(Clone, Debug, Default)]
pub struct IfaceInfo {
    pub name: String,
    pub addr: String,
    pub link: String,
    /// it has a carrier or an address.
    pub up: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub name: String,
    pub driver: String,
    /// Part of the processor: no memory, heat, fan or power readings of its own.
    pub integrated: bool,
    /// The highest clock, MHz (0: unknown).
    pub clock_max: f32,
    /// It has a fan, and that fan's top speed, rpm (0: unknown).
    pub fan_max: Option<f32>,
}

/// Facts that do not change while the app runs.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub host: String,
    pub me_uid: u32,
    pub cpu_model: String,
    pub ncpu: usize,
    /// The CPUs of each die (those that share an L3 cache), every one that is online in
    /// exactly one. The loads, the history and the Cores tab all go by it.
    pub dies: Vec<Vec<usize>>,
    /// The first thread of every physical core.
    pub first_threads: Vec<usize>,
    pub gpu: Option<GpuInfo>,
}

/// Everything one live sample produced.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub seq: u64,
    pub t: f64,
    pub frame: SysFrame,
    pub cores: Vec<CpuSplit>,
    pub procs: Arc<Vec<ProcRow>>,
    pub disks: Vec<DiskUse>,
    pub ifaces: Vec<IfaceInfo>,
    pub uptime: f64,
    pub machine: Arc<Machine>,
    /// The system battery (None on a machine without one).
    pub battery: Option<BatteryInfo>,
    /// This moment's power sample (None without a battery).
    pub power: Option<PowerFrame>,
    /// RAPL split when the helper's file is fresh.
    pub rapl: Option<Rapl>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioprio_decode() {
        // class 0 follows nice: nice 0 → B4, nice 19 → B7, nice -20 → B0
        assert_eq!(IoPrio::from_raw(0, 0).short(), "B4");
        assert_eq!(IoPrio::from_raw(0, 19).short(), "B7");
        assert_eq!(IoPrio::from_raw(0, -20).short(), "B0");
        assert_eq!(IoPrio::from_raw((1 << 13) | 3, 0).short(), "R3");
        assert_eq!(IoPrio::from_raw(3 << 13, 0).short(), "id");
    }

    #[test]
    fn average_frames() {
        let a = SysFrame {
            t: 0.0,
            cpu: 10.0,
            cores: vec![10.0, 20.0],
            mem: 4.0,
            net: vec![NetPoint { iface: "e".into(), down: 2.0, ..Default::default() }],
            tasks: [10, 0, 0, 1],
            ..Default::default()
        };
        let b = SysFrame {
            t: 1.0,
            cpu: 30.0,
            cores: vec![30.0, 40.0],
            mem: 6.0,
            net: vec![NetPoint { iface: "e".into(), down: 4.0, ..Default::default() }],
            tasks: [20, 0, 0, 3],
            ..Default::default()
        };
        let m = SysFrame::average(&[a, b], 5.0);
        assert_eq!(m.t, 5.0);
        assert_eq!(m.cpu, 20.0);
        assert_eq!(m.cores, vec![20.0, 30.0]);
        assert_eq!(m.mem, 5.0);
        assert_eq!(m.net[0].down, 3.0);
        assert_eq!(m.tasks, [15, 0, 0, 2]);
        assert!(m.gpu.is_none());
    }

    #[test]
    fn average_dies_and_disks() {
        let d = |n: &str, busy, wait| Some(DiskPoint { name: n.into(), busy, wait, temp: Some(40.0) });
        let f = |dtemp: Vec<f32>, disk| SysFrame { dtemp, disk, ..Default::default() };
        let m = SysFrame::average(&[f(vec![40.0, 50.0], d("a", 90.0, None)), f(vec![], d("b", 10.0, Some(2.0))), f(vec![44.0, 52.0], d("b", 20.0, None))], 1.0);
        assert_eq!(m.dtemp, [42.0, 51.0]);
        assert_eq!(m.disk, d("b", 15.0, Some(2.0)));
        // a frame stored before these fields existed
        let old: SysFrame = serde_json::from_str(r#"{"t":1,"cpu":2,"mem":3,"gpu":{"u":1,"vu":1,"vt":8,"p":9,"pc":99,"c":40,"s":500,"f":0}}"#).unwrap();
        assert!(old.disk.is_none() && old.dtemp.is_empty() && old.gpu.unwrap().video.is_none());
    }
}
