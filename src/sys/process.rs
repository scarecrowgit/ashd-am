//! Reading every process (and, on request, every thread) from /proc.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::inspect;
use super::procfs::{self, PidStat};
use crate::model::Kind;

/// Cumulative counters and gauges of one task, straight from /proc.
#[derive(Clone, Debug)]
pub struct RawProc {
    pub pid: u32,
    pub ppid: u32,
    pub kind: Kind,
    pub uid: u32,
    pub name: Arc<str>,
    pub cmd: Arc<str>,
    pub state: char,
    pub prio: i32,
    pub nice: i32,
    pub threads: u32,
    /// utime + stime, clock ticks.
    pub ticks: u64,
    pub starttime: u64,
    pub start_t: f64,
    pub virt_kb: u64,
    pub rss_kb: u64,
    pub shr_kb: u64,
    pub rd: u64,
    pub wr: u64,
    pub blkio: u64,
    /// The systemd unit, a thread's is that of its process.
    pub unit: Option<Arc<str>>,
}

/// The kernel moves a new process into its unit a moment after the start: until it is this
/// old (s) the unit is read again.
const SETTLED: f64 = 5.0;

pub struct ProcReader {
    pub clk_tck: f64,
    page_kb: u64,
    boot_t: f64,
    /// (pid, starttime) → (comm, cmdline).
    cmd_cache: HashMap<(u32, u64), (Arc<str>, Arc<str>)>,
    /// (pid, starttime) → its unit, read once.
    unit_cache: HashMap<(u32, u64), Option<Arc<str>>>,
}

pub fn clk_tck() -> f64 {
    // SAFETY: sysconf has no preconditions.
    let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if v > 0 { v as f64 } else { 100.0 }
}

pub fn page_kb() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let v = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if v > 0 { v as u64 / 1024 } else { 4 }
}

/// Unix time of boot (`btime` in /proc/stat).
pub fn boot_time() -> f64 {
    fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("btime ").and_then(|v| v.trim().parse::<f64>().ok())))
        .unwrap_or(0.0)
}

impl Default for ProcReader {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcReader {
    pub fn new() -> Self {
        ProcReader { clk_tck: clk_tck(), page_kb: page_kb(), boot_t: boot_time(), cmd_cache: HashMap::new(), unit_cache: HashMap::new() }
    }

    /// All processes; with `threads`, also every userland thread (kind Thread, ppid = tgid).
    pub fn read_all(&mut self, threads: bool) -> Vec<RawProc> {
        let mut out = Vec::with_capacity(512);
        let mut seen: HashSet<(u32, u64)> = HashSet::new();
        let Ok(dir) = fs::read_dir("/proc") else { return out };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        for ent in dir.flatten() {
            let name = ent.file_name();
            let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let base = format!("/proc/{pid}");
            let Some(mut p) = self.read_one(&base, pid, None) else { continue };
            seen.insert((p.pid, p.starttime));
            p.unit = self.unit(&p, now);
            let unit = p.unit.clone();
            let (is_user, nthreads) = (p.kind == Kind::Proc, p.threads);
            out.push(p);
            if threads
                && is_user
                && nthreads > 1
                && let Ok(tasks) = fs::read_dir(format!("{base}/task"))
            {
                for t in tasks.flatten() {
                    let Some(tid) = t.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
                    if tid == pid {
                        continue;
                    }
                    if let Some(th) = self.read_one(&format!("{base}/task/{tid}"), tid, Some(pid)) {
                        out.push(RawProc { unit: unit.clone(), ..th });
                    }
                }
            }
        }
        self.cmd_cache.retain(|k, _| seen.contains(k));
        self.unit_cache.retain(|k, _| seen.contains(k));
        out
    }

    fn unit(&mut self, p: &RawProc, now: f64) -> Option<Arc<str>> {
        if p.kind == Kind::Kernel {
            return None;
        }
        let key = (p.pid, p.starttime);
        if let Some(u) = self.unit_cache.get(&key) {
            return u.clone();
        }
        let u: Option<Arc<str>> = inspect::unit(p.pid).map(Arc::from);
        if now - p.start_t >= SETTLED {
            self.unit_cache.insert(key, u.clone());
        }
        u
    }

    fn read_one(&mut self, base: &str, pid: u32, thread_of: Option<u32>) -> Option<RawProc> {
        let stat = fs::read_to_string(format!("{base}/stat")).ok()?;
        let st: PidStat = procfs::parse_pid_stat(&stat)?;
        let uid = fs::metadata(base).map(|m| m.uid()).unwrap_or(0);
        let kernel = thread_of.is_none() && st.is_kernel();
        let kind = if thread_of.is_some() {
            Kind::Thread
        } else if kernel {
            Kind::Kernel
        } else {
            Kind::Proc
        };
        let (virt_kb, rss_kb, shr_kb) = if kind == Kind::Kernel {
            (0, 0, 0)
        } else {
            let (size, res, shr) = fs::read_to_string(format!("{base}/statm")).map(|s| procfs::parse_statm(&s)).unwrap_or((0, 0, 0));
            (size * self.page_kb, res * self.page_kb, shr * self.page_kb)
        };
        let (rd, wr) = if kind == Kind::Proc { fs::read_to_string(format!("{base}/io")).map(|s| procfs::parse_io(&s)).unwrap_or((0, 0)) } else { (0, 0) };
        let (name, cmd) = if kind == Kind::Thread {
            let n: Arc<str> = Arc::from(st.comm.as_str());
            (n.clone(), n)
        } else {
            let key = (pid, st.starttime);
            // exec keeps pid and start time but changes comm: re-read argv then.
            match self.cmd_cache.get(&key).filter(|v| *v.0 == *st.comm) {
                Some(v) => v.clone(),
                None => {
                    let cmd = if kind == Kind::Kernel {
                        String::new()
                    } else {
                        fs::read(format!("{base}/cmdline")).map(|b| procfs::parse_cmdline(&b)).unwrap_or_default()
                    };
                    let name: Arc<str> = Arc::from(st.comm.as_str());
                    let cmd: Arc<str> = if cmd.is_empty() { name.clone() } else { Arc::from(cmd.as_str()) };
                    // A freshly forked process may not have exec'd yet; only cache settled argv.
                    if st.state != 'Z' {
                        self.cmd_cache.insert(key, (name.clone(), cmd.clone()));
                    }
                    (name, cmd)
                }
            }
        };
        Some(RawProc {
            pid,
            ppid: thread_of.unwrap_or(st.ppid),
            kind,
            uid,
            name,
            cmd,
            state: st.state,
            prio: st.priority as i32,
            nice: st.nice as i32,
            threads: st.num_threads,
            ticks: st.utime + st.stime,
            starttime: st.starttime,
            start_t: self.boot_t + st.starttime as f64 / self.clk_tck,
            virt_kb,
            rss_kb,
            shr_kb,
            rd,
            wr,
            blkio: st.blkio_ticks,
            unit: None,
        })
    }
}
