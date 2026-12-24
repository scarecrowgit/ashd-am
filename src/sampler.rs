//! The background sampler: reads /proc and /sys on its own thread, turns counters into
//! rates, feeds the history (2 s and 10 s tiers, 10 s on disk) and hands each live
//! [`Snapshot`] to the UI. The UI thread never touches /proc for the table or meters.
//!
//! Power (battery, mains, panel, RAPL) is read every 2 s into a [`PowerFrame`]; every 10 s
//! one goes to `power.jsonl` while this process holds `power.lock`. [`record_power_forever`]
//! is the light recorder for laptops: power only, one aligned wake-up per interval.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::history::{ASLEEP, COARSE_STEP, FINE_STEP, History};
use crate::model::{BatteryInfo, DiskPoint, DiskUse, Event, EventKind, IfaceInfo, Key, Kind, Machine, NetPoint, PowerFrame, ProcRow, Rapl, Snapshot, SysFrame};
use crate::store::{self, PowerStore, Store};
use crate::sys::inspect;
use crate::sys::process::{ProcReader, RawProc};
use crate::sys::procfs::{self, CpuTicks};
use crate::sys::system::{self, Gpu, PowerSources, Sensors};

pub enum Cmd {
    Interval(Duration),
    Threads(bool),
}

pub fn now_unix() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Clone, Copy, Default)]
struct PCount {
    ticks: u64,
    rd: u64,
    wr: u64,
    blkio: u64,
    gpu_ns: u64,
}

/// Every cumulative counter read in one sample.
#[derive(Clone, Default)]
struct Counters {
    t: f64,
    cpu: CpuTicks,
    cores: Vec<CpuTicks>,
    disks: HashMap<String, (u64, u64)>,
    net: HashMap<String, (u64, u64)>,
    procs: HashMap<(u32, u64), PCount>,
    disk_ticks: HashMap<String, procfs::DiskTicks>,
    /// Client → busy ns of an integrated GPU's engines (3D, video, copy).
    engines: HashMap<u64, [u64; 3]>,
}

/// Point-in-time values of one sample.
#[derive(Clone, Default)]
struct Gauges {
    mem: procfs::MemInfo,
    load: [f32; 3],
    gpu: Option<crate::model::GpuPoint>,
    ctemp: Option<f32>,
    freq: Option<f32>,
    /// loads
    dtemp: Vec<f32>,
}

/// GPU time per process from DRM fdinfo (own processes; others' fdinfo is not readable).
#[derive(Default)]
struct GpuProcs {
    holders: HashMap<u32, Vec<u32>>,
    scanned: Option<Instant>,
}

impl GpuProcs {
    fn rescan(&mut self, me: u32, raws: &[RawProc]) {
        self.holders.clear();
        for p in raws.iter().filter(|p| p.kind == Kind::Proc && p.uid == me) {
            let Ok(dir) = fs::read_dir(format!("/proc/{}/fd", p.pid)) else { continue };
            let mut fds = Vec::new();
            for e in dir.flatten() {
                if let Ok(t) = fs::read_link(e.path())
                    && t.as_os_str().to_string_lossy().starts_with("/dev/dri/renderD")
                    && let Some(fd) = e.file_name().to_str().and_then(|s| s.parse().ok())
                {
                    fds.push(fd);
                }
            }
            if !fds.is_empty() {
                self.holders.insert(p.pid, fds);
            }
        }
        self.scanned = Some(Instant::now());
    }

    /// Its busy time; the engines of its clients go into `engines`.
    fn busy_ns(&self, pid: u32, engines: &mut HashMap<u64, [u64; 3]>) -> u64 {
        let Some(fds) = self.holders.get(&pid) else { return 0 };
        let mut by_client: HashMap<u64, u64> = HashMap::new();
        for fd in fds {
            let Ok(text) = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")) else { continue };
            if let Some((id, e)) = procfs::parse_i915_engines(&text) {
                engines.insert(id, e);
            }
            if let Some((id, ns)) = procfs::parse_drm_fdinfo(&text) {
                let e = by_client.entry(id).or_insert(0);
                *e = (*e).max(ns);
            }
        }
        by_client.values().sum()
    }
}

const SHELLS: [&str; 11] = ["bash", "zsh", "fish", "sh", "dash", "nu", "xonsh", "elvish", "ksh", "tcsh", "csh"];

// history: events that last
/// How often an event that goes on is written to the disk again.
const SAVE_EVERY: f64 = 60.0;
/// Memory is short again within this: still the same event.
const PRESSURE_CALM: f64 = 60.0;

/// An event that goes on, and when its end was last written down.
struct Going {
    ev: Event,
    saved: f64,
}

impl Going {
    fn new(t: f64, kind: EventKind, text: String, now: f64) -> Going {
        Going { ev: Event { t, kind, text, end: Some(now.max(t)) }, saved: f64::NEG_INFINITY }
    }

    /// Its line for the disk, when that is due (`over`: the last one).
    fn save(&mut self, now: f64, over: bool) -> Option<Event> {
        (over || now - self.saved >= SAVE_EVERY).then(|| {
            self.saved = now;
            self.ev.clone()
        })
    }
}

/// What one look at the machine changed: events for the history, and those due on the disk.
#[derive(Default)]
struct Changes {
    show: Vec<Event>,
    save: Vec<Event>,
}

impl Changes {
    fn once(&mut self, e: Event) {
        self.show.push(e.clone());
        self.save.push(e);
    }
}

/// A history frame: totals plus the process rows of that moment.
pub type HistFrame = (SysFrame, Vec<ProcRow>);

pub struct Sampler {
    reader: ProcReader,
    users: HashMap<u32, Arc<str>>,
    users_at: Instant,
    pub machine: Arc<Machine>,
    sensors: Sensors,
    gpu: Option<Gpu>,
    ifaces: Vec<IfaceInfo>,
    ifaces_at: Instant,
    mounts: Vec<procfs::Mount>,
    mounts_at: Instant,
    /// the disk `/` is on, and the last temperature read of a disk (every 10 s at most,
    /// reading one can wake it).
    root_disk: String,
    disk_temp: HashMap<String, (Instant, Option<f32>)>,
    keys: HashMap<(u32, u64), Key>,
    next_key: Key,
    prev: Option<Counters>,
    fine_prev: Option<Counters>,
    coarse_prev: Option<Counters>,
    gpu_procs: GpuProcs,
    seq: u64,
    pub threads: bool,
    started: f64,
    // event detectors
    oom_prev: Option<u64>,
    suspend_prev: Option<f64>,
    /// Memory running short: the event, and when that was last so.
    pressure: Option<Going>,
    /// Jobs that still run, by their root process.
    jobs: HashMap<Key, Going>,
    evented: HashSet<Key>,
    fine_rows_prev: HashMap<Key, (u32, Arc<str>, u64)>,
    // power
    power_src: PowerSources,
    power_read: Option<Instant>,
    power_coarse_t: f64,
    battery: Option<BatteryInfo>,
    power: Option<PowerFrame>,
    rapl: Option<Rapl>,
    /// A new power sample for the history (and whether it is a 10 s one).
    pending_power: Option<(PowerFrame, bool)>,
}

pub fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// One power sample from a battery reading, the panel state and RAPL, stamped with the
/// clocks that tell a suspend from a missing sample.
pub fn power_frame(t: f64, b: &BatteryInfo, screen: Option<bool>, rapl: Option<&Rapl>) -> PowerFrame {
    let up = clock(libc::CLOCK_BOOTTIME);
    PowerFrame {
        t,
        up,
        slept: (up - clock(libc::CLOCK_MONOTONIC)).max(0.0),
        level: b.level,
        status: b.status,
        watts: b.watts,
        energy: b.energy,
        full: b.full,
        ac: b.ac,
        screen,
        pkg_w: rapl.map(|r| r.package),
        cores_w: rapl.map(|r| r.cores),
        gpu_w: rapl.map(|r| r.gpu),
    }
}

fn clock(id: libc::clockid_t) -> f64 {
    // SAFETY: clock_gettime writes into the timespec we own.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(id, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

fn read(p: &str) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        let long_ago = Instant::now() - Duration::from_secs(3600);
        Sampler {
            reader: ProcReader::new(),
            users: HashMap::new(),
            users_at: long_ago,
            machine: Arc::new(system::machine()),
            sensors: Sensors::find(),
            gpu: system::find_gpu(),
            ifaces: Vec::new(),
            ifaces_at: long_ago,
            mounts: Vec::new(),
            mounts_at: long_ago,
            root_disk: String::new(),
            disk_temp: HashMap::new(),
            keys: HashMap::new(),
            next_key: 1,
            prev: None,
            fine_prev: None,
            coarse_prev: None,
            gpu_procs: GpuProcs::default(),
            seq: 0,
            threads: false,
            started: now_unix(),
            oom_prev: None,
            suspend_prev: None,
            pressure: None,
            jobs: HashMap::new(),
            evented: HashSet::new(),
            fine_rows_prev: HashMap::new(),
            power_src: PowerSources::find(),
            power_read: None,
            power_coarse_t: f64::NEG_INFINITY,
            battery: None,
            power: None,
            rapl: None,
            pending_power: None,
        }
    }

    fn user(&mut self, uid: u32) -> Arc<str> {
        if let Some(u) = self.users.get(&uid) {
            return u.clone();
        }
        if self.users_at.elapsed() > Duration::from_secs(30) {
            self.users = system::users().into_iter().map(|(k, v)| (k, Arc::from(v.as_str()))).collect();
            self.users_at = Instant::now();
        }
        let u: Arc<str> = self.users.get(&uid).cloned().unwrap_or_else(|| Arc::from(uid.to_string().as_str()));
        self.users.insert(uid, u.clone());
        u
    }

    /// One sample. Returns the live snapshot plus the frames due for history.
    pub fn sample(&mut self) -> (Snapshot, Option<HistFrame>, Option<HistFrame>) {
        let t = now_unix();
        let raws = self.reader.read_all(self.threads);
        if self.gpu_procs.scanned.is_none_or(|s| s.elapsed() > Duration::from_secs(5)) {
            self.gpu_procs.rescan(self.machine.me_uid, &raws);
        }

        // ── counters ──
        let (cpu, cores) = procfs::parse_proc_stat(&read("/proc/stat"));
        let diskstats = read("/proc/diskstats");
        let disks: HashMap<String, (u64, u64)> = procfs::parse_diskstats(&diskstats).into_iter().map(|(n, r, w)| (n, (r, w))).collect();
        let disk_ticks = procfs::parse_disk_ticks(&diskstats).into_iter().filter(|(n, _)| procfs::is_whole_disk(n)).collect();
        let mut engines = HashMap::new();
        let net: HashMap<String, (u64, u64)> = procfs::parse_net_dev(&read("/proc/net/dev")).into_iter().map(|(n, r, w)| (n, (r, w))).collect();
        let mut procs = HashMap::with_capacity(raws.len());
        for p in &raws {
            let gpu_ns = if p.kind == Kind::Proc { self.gpu_procs.busy_ns(p.pid, &mut engines) } else { 0 };
            procs.insert((p.pid, p.starttime), PCount { ticks: p.ticks, rd: p.rd, wr: p.wr, blkio: p.blkio, gpu_ns });
        }
        let cur = Counters { t, cpu, cores, disks, net, procs, disk_ticks, engines };

        // ── gauges ──
        let (load, _, _) = procfs::parse_loadavg(&read("/proc/loadavg"));
        let g = Gauges {
            mem: procfs::parse_meminfo(&read("/proc/meminfo")),
            load,
            gpu: self.gpu.as_ref().map(|g| g.read()),
            ctemp: self.sensors.cpu_temp(),
            freq: self.sensors.cpu_freq(),
            dtemp: self.sensors.die_temps(self.machine.dies.len()),
        };

        // ── keys ──
        let mut alive_keys: HashSet<(u32, u64)> = HashSet::new();
        for p in raws.iter().filter(|p| p.kind != Kind::Thread) {
            alive_keys.insert((p.pid, p.starttime));
            if !self.keys.contains_key(&(p.pid, p.starttime)) {
                self.keys.insert((p.pid, p.starttime), self.next_key);
                self.next_key = self.next_key.wrapping_add(1).max(1);
            }
        }
        self.keys.retain(|k, _| alive_keys.contains(k));

        if self.ifaces_at.elapsed() > Duration::from_secs(10) {
            self.ifaces = system::interfaces();
            self.ifaces_at = Instant::now();
        }
        if self.mounts_at.elapsed() > Duration::from_secs(10) {
            self.mounts = procfs::parse_mounts(&read("/proc/self/mounts"));
            self.mounts_at = Instant::now();
            self.root_disk = self.mounts.iter().find(|m| m.dir == "/").map(|m| system::whole_disk(&system::dev_name(&m.dev))).unwrap_or_default();
        }

        let prev = self.prev.take();
        let live_rows = self.rows(&raws, prev.as_ref(), &cur, true);
        let (mut frame, splits) = self.frame(prev.as_ref(), &cur, &g, &live_rows);
        frame.disk = self.disk_point(prev.as_ref(), &cur);
        let disks = self.disk_use(prev.as_ref(), &cur);
        let uptime = clock(libc::CLOCK_BOOTTIME);

        let fine = if self.fine_prev.as_ref().is_none_or(|p| t - p.t >= FINE_STEP - 0.25) {
            let prev = self.fine_prev.take();
            let rows = self.rows(&raws, prev.as_ref(), &cur, false);
            let (mut f, _) = self.frame(prev.as_ref(), &cur, &g, &rows);
            f.disk = self.disk_point(prev.as_ref(), &cur);
            self.fine_prev = Some(cur.clone());
            prev.map(|_| (f, rows))
        } else {
            None
        };
        let coarse = if self.coarse_prev.as_ref().is_none_or(|p| t - p.t >= COARSE_STEP - 0.25) {
            let prev = self.coarse_prev.take();
            let rows = self.rows(&raws, prev.as_ref(), &cur, false);
            let (mut f, _) = self.frame(prev.as_ref(), &cur, &g, &rows);
            f.disk = self.disk_point(prev.as_ref(), &cur);
            self.coarse_prev = Some(cur.clone());
            prev.map(|_| (f, rows))
        } else {
            None
        };
        self.prev = Some(cur);
        self.seq += 1;
        if self.power_read.is_none_or(|p| p.elapsed().as_secs_f64() >= FINE_STEP - 0.25) {
            self.power_read = Some(Instant::now());
            self.battery = self.power_src.battery();
            self.rapl = self.power_src.rapl(unix_ms());
            self.power = self.battery.as_ref().map(|b| power_frame(t, b, self.power_src.screen(), self.rapl.as_ref()));
            if let Some(p) = &self.power {
                let coarse = t - self.power_coarse_t >= COARSE_STEP - 0.25;
                if coarse {
                    self.power_coarse_t = t;
                }
                self.pending_power = Some((p.clone(), coarse));
            }
        }
        let snap = Snapshot {
            seq: self.seq,
            t,
            frame,
            cores: splits,
            procs: Arc::new(live_rows),
            disks,
            ifaces: self.ifaces.clone(),
            uptime,
            machine: self.machine.clone(),
            battery: self.battery.clone(),
            power: self.power.clone(),
            rapl: self.rapl,
        };
        (snap, fine, coarse)
    }

    fn rows(&mut self, raws: &[RawProc], prev: Option<&Counters>, cur: &Counters, live: bool) -> Vec<ProcRow> {
        let dt = prev.map(|p| (cur.t - p.t).max(1e-3)).unwrap_or(1.0);
        let clk = self.reader.clk_tck;
        let mut out = Vec::with_capacity(raws.len());
        for p in raws {
            if !live && p.kind == Kind::Thread {
                continue;
            }
            let c = cur.procs.get(&(p.pid, p.starttime)).copied().unwrap_or_default();
            let pc = prev.and_then(|pr| pr.procs.get(&(p.pid, p.starttime)).copied());
            let mb = |now: u64, was: u64| now.saturating_sub(was) as f64 / dt / 1_048_576.0;
            let (cpu, rd, wr, iow, gpu) = match pc {
                Some(pc) => (
                    c.ticks.saturating_sub(pc.ticks) as f64 / clk / dt * 100.0,
                    mb(c.rd, pc.rd),
                    mb(c.wr, pc.wr),
                    c.blkio.saturating_sub(pc.blkio) as f64 / clk / dt * 100.0,
                    c.gpu_ns.saturating_sub(pc.gpu_ns) as f64 / 1e9 / dt * 100.0,
                ),
                None => (0.0, 0.0, 0.0, 0.0, 0.0),
            };
            let key = if p.kind == Kind::Thread { 0 } else { self.keys.get(&(p.pid, p.starttime)).copied().unwrap_or(0) };
            let user = self.user(p.uid);
            out.push(ProcRow {
                key,
                pid: p.pid,
                ppid: p.ppid,
                kind: p.kind,
                uid: p.uid,
                user,
                name: p.name.clone(),
                cmd: p.cmd.clone(),
                state: p.state,
                prio: p.prio,
                nice: p.nice,
                threads: p.threads,
                cpu: cpu as f32,
                rss_kb: p.rss_kb,
                virt_kb: p.virt_kb,
                shr_kb: p.shr_kb,
                time_s: p.ticks as f64 / clk,
                start_t: p.start_t,
                rd_bytes: p.rd,
                wr_bytes: p.wr,
                io_rate: (rd + wr) as f32,
                rd_rate: rd as f32,
                wr_rate: wr as f32,
                iowait: (iow as f32).min(100.0),
                gpu: (gpu as f32).min(100.0),
                ioprio: if live && p.kind != Kind::Kernel { inspect::ioprio(p.pid, p.nice) } else { None },
                unit: p.unit.clone(),
            });
        }
        out
    }

    fn frame(&self, prev: Option<&Counters>, cur: &Counters, g: &Gauges, rows: &[ProcRow]) -> (SysFrame, Vec<procfs::CpuSplit>) {
        let dt = prev.map(|p| (cur.t - p.t).max(1e-3)).unwrap_or(1.0);
        let total = prev.map(|p| procfs::cpu_split(&p.cpu, &cur.cpu)).unwrap_or_default();
        let splits: Vec<procfs::CpuSplit> =
            cur.cores.iter().enumerate().map(|(i, c)| prev.and_then(|p| p.cores.get(i)).map(|p| procfs::cpu_split(p, c)).unwrap_or_default()).collect();
        let (mut dr, mut dw) = (0.0f64, 0.0f64);
        if let Some(p) = prev {
            for (name, (r, w)) in &cur.disks {
                if !procfs::is_whole_disk(name) {
                    continue;
                }
                if let Some((pr, pw)) = p.disks.get(name) {
                    dr += r.saturating_sub(*pr) as f64 * 512.0;
                    dw += w.saturating_sub(*pw) as f64 * 512.0;
                }
            }
        }
        let mut net: Vec<NetPoint> = Vec::new();
        for (name, (rx, tx)) in &cur.net {
            let (d, u) = prev
                .and_then(|p| p.net.get(name))
                .map(|(prx, ptx)| (rx.saturating_sub(*prx) as f64 / dt / 1e6, tx.saturating_sub(*ptx) as f64 / dt / 1e6))
                .unwrap_or((0.0, 0.0));
            net.push(NetPoint { iface: name.clone(), down: d as f32, up: u as f32, rx_total: *rx as f64, tx_total: *tx as f64 });
        }
        net.sort_by(|a, b| a.iface.cmp(&b.iface));
        let gib = |kb: u64| kb as f32 / 1_048_576.0;
        let m = &g.mem;
        let mut tasks = [0u32; 4];
        for r in rows {
            match r.kind {
                Kind::Proc => {
                    tasks[0] += 1;
                    tasks[1] += r.threads;
                }
                Kind::Kernel => tasks[2] += 1,
                Kind::Thread => {}
            }
            if r.state == 'R' && r.kind != Kind::Thread {
                tasks[3] += 1;
            }
        }
        let f = SysFrame {
            t: cur.t,
            cpu: total.total,
            cores: splits.iter().map(|s| s.total).collect(),
            usr: total.user,
            sys: total.system,
            nice: total.nice,
            irq: total.irq,
            iow: total.iowait,
            load: g.load,
            mem: gib(m.used()),
            shm: gib(m.shmem),
            buf: gib(m.buffers),
            cache: gib(m.cache()),
            avail: gib(m.available),
            mtot: gib(m.total),
            swap: gib(m.swap_used()),
            stot: gib(m.swap_total),
            dr: (dr / dt / 1_048_576.0) as f32,
            dw: (dw / dt / 1_048_576.0) as f32,
            net,
            gpu: self.gpu_point(prev, cur, g),
            ctemp: g.ctemp,
            freq: g.freq,
            tasks,
            dtemp: g.dtemp.clone(),
            disk: None,
        };
        (f, splits)
    }

    /// the GPU's readings; an integrated one has its load only as engine times.
    fn gpu_point(&self, prev: Option<&Counters>, cur: &Counters, g: &Gauges) -> Option<crate::model::GpuPoint> {
        let mut p = g.gpu.clone()?;
        if self.machine.gpu.as_ref().is_some_and(|i| i.integrated) {
            let mut busy = [0u64; 3];
            if let Some(prev) = prev {
                for (id, e) in &cur.engines {
                    if let Some(was) = prev.engines.get(id) {
                        for k in 0..3 {
                            busy[k] += e[k].saturating_sub(was[k]);
                        }
                    }
                }
            }
            let dt = prev.map(|p| (cur.t - p.t).max(1e-3)).unwrap_or(1.0);
            let [render, video, copy] = busy.map(|ns| (ns as f64 / 1e7 / dt).min(100.0) as f32);
            (p.util, p.video, p.copy) = (render, Some(video), Some(copy));
        }
        Some(p)
    }

    /// the disk under `/`, or another one that is clearly busier.
    fn disk_point(&mut self, prev: Option<&Counters>, cur: &Counters) -> Option<DiskPoint> {
        let prev = prev?;
        let ms = ((cur.t - prev.t) * 1000.0).max(1.0);
        let load = |name: &str| {
            let (a, b) = (prev.disk_ticks.get(name)?, cur.disk_ticks.get(name)?);
            let ios = b.ios.saturating_sub(a.ios);
            let wait = (ios > 0).then(|| (b.wait_ms.saturating_sub(a.wait_ms) as f64 / ios as f64) as f32);
            Some((((b.busy_ms.saturating_sub(a.busy_ms)) as f64 / ms * 100.0).min(100.0) as f32, wait))
        };
        let mut best = load(&self.root_disk).map(|(b, w)| (self.root_disk.clone(), b, w));
        let mut names: Vec<&String> = cur.disk_ticks.keys().collect();
        names.sort();
        for n in names {
            if let Some((b, w)) = load(n)
                && best.as_ref().is_none_or(|x| b > x.1 + 2.0)
            {
                best = Some((n.clone(), b, w));
            }
        }
        let (name, busy, wait) = best?;
        let temp = match self.disk_temp.get(&name) {
            Some((at, t)) if at.elapsed() < Duration::from_secs(10) => *t,
            _ => {
                let t = system::disk_temp(&name);
                self.disk_temp.insert(name.clone(), (Instant::now(), t));
                t
            }
        };
        Some(DiskPoint { name, busy, wait, temp })
    }

    fn disk_use(&self, prev: Option<&Counters>, cur: &Counters) -> Vec<DiskUse> {
        let dt = prev.map(|p| (cur.t - p.t).max(1e-3)).unwrap_or(1.0);
        self.mounts
            .iter()
            .filter_map(|m| {
                let (used, size) = system::fs_usage(&m.dir)?;
                if size == 0 {
                    return None;
                }
                let dev = system::dev_name(&m.dev);
                let (r, w) = match (cur.disks.get(&dev), prev.and_then(|p| p.disks.get(&dev))) {
                    (Some((r, w)), Some((pr, pw))) => {
                        ((r.saturating_sub(*pr) as f64 * 512.0 / dt / 1_048_576.0) as f32, (w.saturating_sub(*pw) as f64 * 512.0 / dt / 1_048_576.0) as f32)
                    }
                    _ => (0.0, 0.0),
                };
                Some(DiskUse { dir: m.dir.clone(), used, size, r, w })
            })
            .collect()
    }

    /// What went on, looked at once per fine frame.
    fn detect_events(&mut self, t: f64, rows: &[ProcRow], hist: &History) -> Changes {
        let mut ev = Changes::default();
        // a suspend: the boot clock runs on while the monotonic clock stops
        let gap = clock(libc::CLOCK_BOOTTIME) - clock(libc::CLOCK_MONOTONIC);
        if let Some(prev) = self.suspend_prev
            && gap - prev > 5.0
        {
            ev.once(Event { t: t - (gap - prev), kind: EventKind::Info, text: ASLEEP.into(), end: Some(t) });
        }
        self.suspend_prev = Some(gap);

        // OOM kills
        let oom = procfs::parse_vmstat(&read("/proc/vmstat"), "oom_kill");
        if let Some(prev) = self.oom_prev
            && oom > prev
        {
            let alive: HashSet<Key> = rows.iter().map(|r| r.key).collect();
            let victim = self.fine_rows_prev.iter().filter(|(k, _)| !alive.contains(k)).max_by_key(|(_, v)| v.2);
            let text = match victim {
                Some((_, (pid, name, _))) => format!("OOM killer: {name} (pid {pid})"),
                None => "OOM killer".to_string(),
            };
            ev.once(Event { t, kind: EventKind::Err, text, end: None });
        }
        self.oom_prev = Some(oom);

        // memory pressure
        let some10 = procfs::parse_pressure_some10(&read("/proc/pressure/memory"));
        self.memory_short(t, some10 >= 10.0, &mut ev);
        self.follow_jobs(t, rows, &mut ev);

        // notable jobs: a command that burned 15 cpu-seconds or moved 1 GiB, at its start
        let by_pid: HashMap<u32, &ProcRow> = rows.iter().map(|r| (r.pid, r)).collect();
        for r in rows {
            if r.kind != Kind::Proc || self.evented.contains(&r.key) {
                continue;
            }
            if r.time_s < 15.0 && r.rd_bytes + r.wr_bytes < (1 << 30) {
                continue;
            }
            // climb to the command the user started (stop at shells and old parents)
            let mut root = r;
            while let Some(p) = by_pid.get(&root.ppid) {
                if p.kind != Kind::Proc || p.pid <= 1 || SHELLS.contains(&&*p.name) || p.start_t < root.start_t - 600.0 {
                    break;
                }
                root = p;
            }
            let fresh = !self.evented.contains(&root.key);
            self.evented.insert(r.key);
            self.evented.insert(root.key);
            if !fresh {
                continue;
            }
            let text = job_label(&root.cmd);
            // one that was running before is only taken up again, never made up from its age
            let known = hist.events.iter().find(|e| e.kind == EventKind::Run && e.text == text && (e.t - root.start_t).abs() < 2.0).map(|e| e.t);
            if known.is_none() && root.start_t < self.started - 60.0 {
                continue;
            }
            let mut job = Going::new(known.unwrap_or(root.start_t), EventKind::Run, text, t);
            ev.show.push(job.ev.clone());
            ev.save.extend(job.save(t, false));
            self.jobs.insert(root.key, job);
        }
        self.fine_rows_prev = rows.iter().map(|r| (r.key, (r.pid, r.name.clone(), r.rss_kb))).collect();
        ev
    }

    /// Jobs last until their root process is gone; the end is the last moment it was seen.
    fn follow_jobs(&mut self, t: f64, rows: &[ProcRow], ev: &mut Changes) {
        if self.jobs.is_empty() {
            return;
        }
        let alive: HashSet<Key> = rows.iter().filter(|r| r.state != 'Z').map(|r| r.key).collect();
        self.jobs.retain(|key, job| {
            let runs = alive.contains(key);
            if runs {
                job.ev.end = Some(t);
                ev.show.push(job.ev.clone());
            }
            ev.save.extend(job.save(t, !runs));
            runs
        });
    }

    fn memory_short(&mut self, t: f64, short: bool, ev: &mut Changes) {
        if short {
            let p = self.pressure.get_or_insert_with(|| Going::new(t, EventKind::Warn, "memory was short".into(), t));
            p.ev.end = Some(t);
            ev.show.push(p.ev.clone());
            ev.save.extend(p.save(t, false));
        } else if let Some(p) = &mut self.pressure
            && t - p.ev.end.unwrap_or(p.ev.t) > PRESSURE_CALM
        {
            ev.save.extend(p.save(t, true));
            self.pressure = None;
        }
    }
}

/// When the machine was off, from the journal's list of boots: between the last entry of one
/// and the first of the next. `ASHD_AM_BOOTS` names a file to read instead (tests).
fn boots() -> Vec<(f64, f64)> {
    let json = match std::env::var_os("ASHD_AM_BOOTS") {
        Some(file) => fs::read_to_string(file).unwrap_or_default(),
        None => std::process::Command::new("journalctl")
            .args(["--list-boots", "--output=json", "--no-pager", "--quiet"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default(),
    };
    parse_boots(&json)
}

fn parse_boots(json: &str) -> Vec<(f64, f64)> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    let at = |b: &serde_json::Value, k: &str| b[k].as_f64().map(|us| us / 1e6);
    let mut on: Vec<(f64, f64)> = list.iter().filter_map(|b| Some((at(b, "first_entry")?, at(b, "last_entry")?))).collect();
    on.sort_by(|a, b| a.0.total_cmp(&b.0));
    on.windows(2).map(|w| (w[0].1, w[1].0)).filter(|o| o.1 > o.0).collect()
}

/// "/nix/store/…/bin/cargo build --release" → "cargo build --release" (≤ 48 chars).
pub fn job_label(cmd: &str) -> String {
    let mut parts = cmd.split_whitespace();
    let first = parts.next().unwrap_or("");
    let base = first.rsplit('/').next().unwrap_or(first);
    let mut s = base.to_string();
    for p in parts {
        let next = if p.contains('/') && p.len() > 20 { p.rsplit('/').find(|x| !x.is_empty()).unwrap_or(p) } else { p };
        if s.len() + 1 + next.len() > 48 {
            s.push_str(" …");
            break;
        }
        s.push(' ');
        s.push_str(next);
    }
    s
}

/// Spawn the sampler thread. Snapshots go to `out` (dropped when the UI is busy); the
/// history is updated in place. With `persist`, the 10 s log and rollups are written.
pub fn spawn(hist: Arc<RwLock<History>>, out: Option<smol::channel::Sender<Arc<Snapshot>>>, interval: Duration) -> mpsc::Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    if out.is_some() {
        // takes about a second; only a window has a use for it
        let hist = hist.clone();
        let _ = std::thread::Builder::new().name("ashd-am-boots".into()).spawn(move || {
            let off = boots();
            if let Ok(mut h) = hist.write() {
                h.set_off(off);
            }
        });
    }
    std::thread::Builder::new().name("ashd-am-sampler".into()).spawn(move || run(hist, out, rx, interval)).expect("spawn sampler");
    tx
}

/// Open the store, seed the history from disk.
pub fn load_history(hist: &Arc<RwLock<History>>) -> Option<Store> {
    let dir = store::state_dir();
    let (s10, s5, ev) = store::load(&dir);
    let power = store::load_power(&dir);
    let now = now_unix();
    let writer = Store::open(&dir);
    if let Ok(mut h) = hist.write() {
        h.load(s10, s5, ev, now);
        h.load_power(power, now);
        let rolled = h.age_out(now);
        if let Some(w) = &writer {
            w.append_rollups(&rolled);
        }
    }
    if let Some(w) = &writer {
        w.trim(now);
    }
    writer
}

fn run(hist: Arc<RwLock<History>>, out: Option<smol::channel::Sender<Arc<Snapshot>>>, rx: mpsc::Receiver<Cmd>, mut interval: Duration) {
    let writer = load_history(&hist);
    let dir = store::state_dir();
    let mut s = Sampler::new();
    let mut power_writer: Option<PowerStore> = None;
    let mut power_tried: Option<Instant> = None;
    let mut power_trimmed: Option<Instant> = None;
    let mut next = Instant::now();
    let mut trimmed = Instant::now();
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Cmd::Interval(d)) => {
                interval = d.max(Duration::from_millis(100));
                next = Instant::now();
                continue;
            }
            Ok(Cmd::Threads(on)) => {
                s.threads = on;
                next = Instant::now();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        next = Instant::now() + interval;
        let (snap, fine, coarse) = s.sample();
        let t = snap.t;
        let mut to_persist: Vec<Event> = Vec::new();
        let mut rolled = Vec::new();
        if fine.is_some() || coarse.is_some() {
            let events = match (&fine, hist.read()) {
                (Some((_, rows)), Ok(h)) => s.detect_events(t, rows, &h),
                _ => Changes::default(),
            };
            if let Ok(mut h) = hist.write() {
                if let Some((f, rows)) = &fine {
                    h.push_sys(f.clone());
                    h.push_procs(false, f.t, rows);
                }
                if let Some((f, rows)) = &coarse {
                    h.push_procs(true, f.t, rows);
                }
                for e in events.show {
                    h.put_event(e);
                }
                to_persist = events.save;
                rolled = h.age_out(t);
            }
        }
        if let Some((p, coarse)) = s.pending_power.take() {
            if let Ok(mut h) = hist.write() {
                h.push_power(p.clone(), coarse);
            }
            // whoever holds power.lock writes; the light recorder may hold it now
            if coarse && power_writer.is_none() && power_tried.is_none_or(|i| i.elapsed() > Duration::from_secs(30)) {
                power_tried = Some(Instant::now());
                power_writer = PowerStore::open(&dir);
            }
            if coarse && let Some(w) = &power_writer {
                w.append(&p);
                if power_trimmed.is_none_or(|i| i.elapsed() > Duration::from_secs(3600)) {
                    w.trim(t);
                    power_trimmed = Some(Instant::now());
                }
            }
        }
        if let Some(w) = &writer {
            if let Some((f, _)) = &coarse {
                w.append_sys10(f);
            }
            w.append_rollups(&rolled);
            for e in &to_persist {
                w.append_event(e);
            }
            if trimmed.elapsed() > Duration::from_secs(3600) {
                w.trim(t);
                trimmed = Instant::now();
            }
        }
        if let Some(out) = &out {
            match out.try_send(Arc::new(snap)) {
                Ok(()) | Err(smol::channel::TrySendError::Full(_)) => {}
                Err(smol::channel::TrySendError::Closed(_)) => break,
            }
        }
    }
}

/// Headless recorder (`ashd-am --record`): history without a window.
pub fn record_forever() {
    let hist = Arc::new(RwLock::new(History::new()));
    let _tx = spawn(hist, None, Duration::from_secs(2));
    loop {
        std::thread::park();
    }
}

/// The light recorder (`ashd-am --record-power [SECONDS]`): battery, mains, panel and RAPL
/// only, into `power.jsonl`, waking once per interval on a wall-clock multiple of it (so it
/// shares the wake-up with other aligned timers). Reads a dozen small sysfs files per
/// sample and nothing in /proc. Writes only while it holds `power.lock`; while the app (or
/// `--record`) holds it, it just keeps trying once per interval.
pub fn record_power_forever(interval: f64) {
    let interval = interval.clamp(5.0, 600.0);
    let dir = store::state_dir();
    let mut src = PowerSources::find();
    let mut writer: Option<PowerStore> = None;
    let mut trimmed: Option<Instant> = None;
    loop {
        let now = now_unix();
        let next = (now / interval).floor() * interval + interval;
        std::thread::sleep(Duration::from_secs_f64((next - now).max(0.05)));
        let Some(b) = src.battery() else { continue };
        if writer.is_none() {
            writer = PowerStore::open(&dir);
        }
        let Some(w) = &writer else { continue };
        let rapl = src.rapl(unix_ms());
        let t = now_unix();
        w.append(&power_frame(t, &b, src.screen(), rapl.as_ref()));
        if trimmed.is_none_or(|i| i.elapsed() > Duration::from_secs(3600)) {
            w.trim(t);
            trimmed = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_labels() {
        assert_eq!(job_label("/nix/store/abc-cargo/bin/cargo build --release"), "cargo build --release");
        assert_eq!(job_label("rsync -a /home/user/ /run/media/user/KINGSTON/backup/really/long/path"), "rsync -a /home/user/ path");
        assert!(job_label(&format!("x {}", "y ".repeat(60))).ends_with('…'));
    }

    fn job_row(key: Key, pid: u32, ppid: u32, cmd: &str, start_t: f64, time_s: f64) -> ProcRow {
        let mut s = Sampler::new();
        let (snap, _, _) = s.sample();
        let mut r = snap.procs[0].clone();
        (r.key, r.pid, r.ppid, r.kind, r.state) = (key, pid, ppid, Kind::Proc, 'R');
        (r.name, r.cmd) = (cmd.split(' ').next().unwrap_or("").into(), cmd.into());
        (r.start_t, r.time_s, r.rd_bytes, r.wr_bytes) = (start_t, time_s, 0, 0);
        r
    }

    #[test]
    fn a_job_begins_and_ends() {
        let mut s = Sampler::new();
        let mut h = History::new();
        let t0 = s.started;
        let cargo = job_row(7, 100, 50, "cargo test", t0 + 5.0, 1.0);
        let rustc = |cpu| job_row(8, 101, 100, "rustc x", t0 + 6.0, cpu);
        let saved = std::cell::RefCell::new(Vec::new());
        let step = |s: &mut Sampler, h: &mut History, t: f64, rows: &[ProcRow]| {
            let c = s.detect_events(t0 + t, rows, h);
            c.show.into_iter().for_each(|e| h.put_event(e));
            saved.borrow_mut().extend(c.save.into_iter().filter(|e| e.kind == EventKind::Run));
        };
        let runs = |h: &History| h.events.iter().filter(|e| e.kind == EventKind::Run).cloned().collect::<Vec<_>>();
        step(&mut s, &mut h, 10.0, &[cargo.clone(), rustc(4.0)]);
        assert!(runs(&h).is_empty(), "nothing notable yet");
        for i in 0..50 {
            step(&mut s, &mut h, 20.0 + i as f64 * 2.0, &[cargo.clone(), rustc(16.0)]);
        }
        // named after what the user started, from its own beginning, going on
        assert_eq!(runs(&h), vec![Event { t: t0 + 5.0, kind: EventKind::Run, text: "cargo test".into(), end: Some(t0 + 118.0) }]);
        step(&mut s, &mut h, 120.0, &[]);
        step(&mut s, &mut h, 122.0, &[]);
        assert_eq!(runs(&h)[0].end, Some(t0 + 118.0), "the last moment it was seen");
        assert!(s.jobs.is_empty());
        assert_eq!(saved.borrow().iter().map(|e| (e.end.unwrap_or(t0) - t0).round()).collect::<Vec<_>>(), [20.0, 80.0, 118.0]);

        // the app starts again while a job runs: only one it knew goes on
        let mut again = Sampler::new();
        again.started = t0 + 4000.0;
        let old = job_row(3, 200, 50, "nix build", t0 + 9.0, 900.0);
        step(&mut again, &mut h, 4000.0, &[cargo, rustc(60.0), old]);
        let now: Vec<_> = runs(&h);
        assert_eq!((now.len(), now[0].end), (1, Some(t0 + 4000.0)));
    }

    #[test]
    fn memory_short_is_one_stretch() {
        let mut s = Sampler::new();
        let mut c = Changes::default();
        for t in 0..200 {
            s.memory_short(t as f64, (10..20).contains(&t) || (50..60).contains(&t), &mut c);
        }
        assert!(s.pressure.is_none());
        let last = c.save.last().unwrap();
        assert_eq!((last.t, last.end, c.save.len()), (10.0, Some(59.0), 2));
    }

    #[test]
    fn off_between_boots() {
        let json = r#"[{"index":-1,"boot_id":"a","first_entry":1000000000,"last_entry":2000500000},{"index":0,"boot_id":"b","first_entry":5000000000,"last_entry":6000000000}]"#;
        assert_eq!(parse_boots(json), vec![(2000.5, 5000.0)]);
        assert!(parse_boots("No journal files were found.").is_empty());
    }

    #[test]
    fn sampler_reads_this_machine() {
        let mut s = Sampler::new();
        let (a, _, _) = s.sample();
        std::thread::sleep(Duration::from_millis(250));
        let (b, fine, coarse) = s.sample();
        assert!(b.seq > a.seq);
        assert!(b.procs.iter().any(|p| p.pid == std::process::id()));
        assert!(b.frame.mtot > 0.0);
        assert!(!b.frame.cores.is_empty());
        assert!(b.frame.cpu >= 0.0 && b.frame.cpu <= 100.0);
        assert!(b.procs.iter().filter(|p| p.kind != Kind::Thread).all(|p| p.key != 0));
        // the first sample opens the tiers; the second is too early for a new frame
        assert!(fine.is_none() && coarse.is_none());
    }
}
