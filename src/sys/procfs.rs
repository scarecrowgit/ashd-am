//! Parsers for /proc and /sys text files. Every function takes the file contents, so the
//! whole module is tested without touching the live system.

use std::collections::HashMap;

/// The fields of `/proc/<pid>/stat` we use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PidStat {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub ppid: u32,
    pub tty_nr: i32,
    pub utime: u64,
    pub stime: u64,
    pub priority: i64,
    pub nice: i64,
    pub num_threads: u32,
    pub starttime: u64,
    pub vsize: u64,
    pub rss_pages: i64,
    pub processor: i32,
    pub policy: u32,
    pub blkio_ticks: u64,
}

/// `/proc/<pid>/stat`. The comm may contain spaces and parentheses, so split at the last `)`.
pub fn parse_pid_stat(s: &str) -> Option<PidStat> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    if close < open {
        return None;
    }
    let pid = s[..open].trim().parse().ok()?;
    let comm = s[open + 1..close].to_string();
    let rest: Vec<&str> = s[close + 1..].split_whitespace().collect();
    // rest[0] is field 3 (state).
    let f = |n: usize| rest.get(n - 3).copied().unwrap_or("0");
    let num = |n: usize| f(n).parse::<u64>().unwrap_or(0);
    let inum = |n: usize| f(n).parse::<i64>().unwrap_or(0);
    Some(PidStat {
        pid,
        comm,
        state: f(3).chars().next().unwrap_or('?'),
        ppid: num(4) as u32,
        tty_nr: inum(7) as i32,
        utime: num(14),
        stime: num(15),
        priority: inum(18),
        nice: inum(19),
        num_threads: num(20) as u32,
        starttime: num(22),
        vsize: num(23),
        rss_pages: inum(24),
        processor: inum(39) as i32,
        policy: num(41) as u32,
        blkio_ticks: num(42),
    })
}

/// `/proc/<pid>/statm` → (size, resident, shared) in pages.
pub fn parse_statm(s: &str) -> (u64, u64, u64) {
    let mut it = s.split_whitespace().map(|x| x.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// `/proc/<pid>/io` → (read_bytes, write_bytes) — bytes that reached the block layer.
pub fn parse_io(s: &str) -> (u64, u64) {
    let (mut r, mut w) = (0, 0);
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("read_bytes:") {
            r = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("write_bytes:") {
            w = v.trim().parse().unwrap_or(0);
        }
    }
    (r, w)
}

/// `/proc/<pid>/cmdline` (NUL-separated) → one line.
pub fn parse_cmdline(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let parts: Vec<&str> = s.split('\0').filter(|p| !p.is_empty()).collect();
    parts.join(" ")
}

/// `/proc/<pid>/environ` → pairs.
pub fn parse_environ(b: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(b)
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (p.to_string(), String::new()),
        })
        .collect()
}

/// One `cpu` line of /proc/stat, in clock ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTicks {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

impl CpuTicks {
    pub fn total(&self) -> u64 {
        self.user + self.nice + self.system + self.idle + self.iowait + self.irq + self.softirq + self.steal
    }
    pub fn idle_all(&self) -> u64 {
        self.idle + self.iowait
    }
}

/// Usage split between two samples, in percent of that cpu.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuSplit {
    pub total: f32,
    pub user: f32,
    pub system: f32,
    pub nice: f32,
    pub irq: f32,
    pub iowait: f32,
}

pub fn cpu_split(prev: &CpuTicks, cur: &CpuTicks) -> CpuSplit {
    let dt = cur.total().saturating_sub(prev.total());
    if dt == 0 {
        return CpuSplit::default();
    }
    let pct = |a: u64, b: u64| (a.saturating_sub(b)) as f32 * 100.0 / dt as f32;
    let idle = pct(cur.idle_all(), prev.idle_all());
    CpuSplit {
        total: (100.0 - idle).clamp(0.0, 100.0),
        user: pct(cur.user, prev.user),
        system: pct(cur.system, prev.system),
        nice: pct(cur.nice, prev.nice),
        irq: pct(cur.irq + cur.softirq + cur.steal, prev.irq + prev.softirq + prev.steal),
        iowait: pct(cur.iowait, prev.iowait),
    }
}

/// /proc/stat → (aggregate, per-core indexed by cpu number).
pub fn parse_proc_stat(s: &str) -> (CpuTicks, Vec<CpuTicks>) {
    let mut total = CpuTicks::default();
    let mut cores: Vec<(usize, CpuTicks)> = Vec::new();
    for line in s.lines() {
        if !line.starts_with("cpu") {
            continue;
        }
        let mut it = line.split_whitespace();
        let name = it.next().unwrap_or("");
        let v: Vec<u64> = it.map(|x| x.parse().unwrap_or(0)).collect();
        let g = |i: usize| v.get(i).copied().unwrap_or(0);
        let t = CpuTicks { user: g(0), nice: g(1), system: g(2), idle: g(3), iowait: g(4), irq: g(5), softirq: g(6), steal: g(7) };
        if name == "cpu" {
            total = t;
        } else if let Ok(n) = name[3..].parse::<usize>() {
            cores.push((n, t));
        }
    }
    let len = cores.iter().map(|c| c.0 + 1).max().unwrap_or(0);
    let mut out = vec![CpuTicks::default(); len];
    for (n, t) in cores {
        out[n] = t;
    }
    (total, out)
}

/// /proc/meminfo, kB.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemInfo {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub buffers: u64,
    pub cached: u64,
    pub sreclaimable: u64,
    pub shmem: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl MemInfo {
    /// htop's page cache: Cached + SReclaimable − Shmem.
    pub fn cache(&self) -> u64 {
        (self.cached + self.sreclaimable).saturating_sub(self.shmem)
    }
    /// htop's "used": total − free − buffers − cache (includes shared).
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free).saturating_sub(self.buffers).saturating_sub(self.cache())
    }
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn parse_meminfo(s: &str) -> MemInfo {
    let mut m = MemInfo::default();
    for line in s.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v: u64 = v.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
        match k {
            "MemTotal" => m.total = v,
            "MemFree" => m.free = v,
            "MemAvailable" => m.available = v,
            "Buffers" => m.buffers = v,
            "Cached" => m.cached = v,
            "SReclaimable" => m.sreclaimable = v,
            "Shmem" => m.shmem = v,
            "SwapTotal" => m.swap_total = v,
            "SwapFree" => m.swap_free = v,
            _ => {}
        }
    }
    m
}

/// /proc/loadavg → ([1, 5, 15], running, total).
pub fn parse_loadavg(s: &str) -> ([f32; 3], u32, u32) {
    let v: Vec<&str> = s.split_whitespace().collect();
    let f = |i: usize| v.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
    let (run, tot) = v.get(3).and_then(|x| x.split_once('/')).map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0))).unwrap_or((0, 0));
    ([f(0), f(1), f(2)], run, tot)
}

/// /proc/net/dev → (iface, rx_bytes, tx_bytes).
pub fn parse_net_dev(s: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for line in s.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        let v: Vec<u64> = rest.split_whitespace().map(|x| x.parse().unwrap_or(0)).collect();
        if v.len() >= 9 {
            out.push((name.trim().to_string(), v[0], v[8]));
        }
    }
    out
}

/// /proc/diskstats → (device, sectors read, sectors written). Sectors are 512 bytes.
pub fn parse_diskstats(s: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let v: Vec<&str> = line.split_whitespace().collect();
        if v.len() < 10 {
            continue;
        }
        let n = |i: usize| v[i].parse::<u64>().unwrap_or(0);
        out.push((v[2].to_string(), n(5), n(9)));
    }
    out
}

/// Whole physical disks only, so the total does not count a partition and its disk twice.
pub fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        // nvme0n1 yes, nvme0n1p2 no; mmcblk0 yes, mmcblk0p1 no.
        return !name.contains('p') || name.rfind('p').is_some_and(|i| name[..i].ends_with(|c: char| !c.is_ascii_digit()));
    }
    if ["sd", "vd", "hd", "xvd"].iter().any(|p| name.starts_with(p)) {
        return !name.ends_with(|c: char| c.is_ascii_digit());
    }
    false
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub dev: String,
    pub dir: String,
    pub fstype: String,
}

/// /proc/self/mounts → real block-device filesystems, one entry per device (the shortest
/// mount point wins, so bind mounts like /nix/store do not repeat the root filesystem).
pub fn parse_mounts(s: &str) -> Vec<Mount> {
    let mut by_dev: Vec<Mount> = Vec::new();
    for line in s.lines() {
        let v: Vec<&str> = line.split_whitespace().collect();
        if v.len() < 3 {
            continue;
        }
        let (dev, dir, fs) = (unescape(v[0]), unescape(v[1]), v[2].to_string());
        if !dev.starts_with("/dev/") || matches!(fs.as_str(), "squashfs" | "iso9660" | "udf") || dev.starts_with("/dev/loop") {
            continue;
        }
        match by_dev.iter_mut().find(|m| m.dev == dev) {
            Some(m) if dir.len() < m.dir.len() => m.dir = dir,
            Some(_) => {}
            None => by_dev.push(Mount { dev, dir, fstype: fs }),
        }
    }
    by_dev
}

fn unescape(s: &str) -> String {
    // mounts escapes space, tab, newline and backslash as \040 \011 \012 \134
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 4 <= b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 4]).ok().and_then(|d| u8::from_str_radix(d, 8).ok())
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Clone, Debug, PartialEq)]
pub struct LockEntry {
    pub kind: String,
    pub mode: String,
    pub pid: u32,
    pub major: u32,
    pub minor: u32,
    pub inode: u64,
}

/// /proc/locks. Waiters (`->` lines) are skipped.
pub fn parse_locks(s: &str) -> Vec<LockEntry> {
    let mut out = Vec::new();
    for line in s.lines() {
        let v: Vec<&str> = line.split_whitespace().collect();
        if v.len() < 6 || v[1] == "->" {
            continue;
        }
        // 1: POSIX  ADVISORY  WRITE 3310 00:1a:123456 0 EOF
        let Ok(pid) = v[4].parse::<u32>() else { continue };
        let parts: Vec<&str> = v[5].split(':').collect();
        if parts.len() != 3 {
            continue;
        }
        out.push(LockEntry {
            kind: v[1].to_string(),
            mode: v[3].to_string(),
            pid,
            major: u32::from_str_radix(parts[0], 16).unwrap_or(0),
            minor: u32::from_str_radix(parts[1], 16).unwrap_or(0),
            inode: parts[2].parse().unwrap_or(0),
        });
    }
    out
}

/// /proc/pressure/memory → "some avg10".
pub fn parse_pressure_some10(s: &str) -> f32 {
    s.lines()
        .find(|l| l.starts_with("some"))
        .and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix("avg10=")))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

/// A counter from /proc/vmstat.
pub fn parse_vmstat(s: &str, key: &str) -> u64 {
    s.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(' ')).and_then(|v| v.trim().parse().ok())).unwrap_or(0)
}

/// /etc/passwd → uid → name.
pub fn parse_passwd(s: &str) -> HashMap<u32, String> {
    let mut m = HashMap::new();
    for line in s.lines() {
        let v: Vec<&str> = line.split(':').collect();
        if v.len() >= 3
            && let Ok(uid) = v[2].parse()
        {
            m.entry(uid).or_insert_with(|| v[0].to_string());
        }
    }
    m
}

/// /proc/cpuinfo → (model name, physical cores).
pub fn parse_cpuinfo(s: &str) -> (String, usize) {
    let mut model = String::new();
    let mut cores: std::collections::HashSet<(String, String)> = Default::default();
    let mut phys = String::new();
    for line in s.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "model name" if model.is_empty() => model = v.to_string(),
            "physical id" => phys = v.to_string(),
            "core id" => {
                cores.insert((phys.clone(), v.to_string()));
            }
            _ => {}
        }
    }
    (model, cores.len())
}

/// `pp_dpm_sclk`: the line marked `*` → MHz.
pub fn parse_dpm_current(s: &str) -> Option<u32> {
    let line = s.lines().find(|l| l.trim_end().ends_with('*'))?;
    let v = line.split_whitespace().nth(1)?;
    v.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()
}

/// `/proc/<pid>/fdinfo/<n>` of a DRM fd → (client id, gfx engine busy ns).
pub fn parse_drm_fdinfo(s: &str) -> Option<(u64, u64)> {
    let mut id = None;
    let mut busy = 0u64;
    let mut any = false;
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("drm-client-id:") {
            id = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("drm-engine-")
            && let Some((_, val)) = v.split_once(':')
        {
            let ns: u64 = val.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
            if v.starts_with("gfx") || v.starts_with("compute") || v.starts_with("render") {
                busy += ns;
            }
            any = true;
        }
    }
    if any { Some((id.unwrap_or(0), busy)) } else { None }
}

/// /proc/<pid>/fdinfo/<n> "flags:" (octal) → lsof mode letter r / w / u.
pub fn fd_mode(fdinfo: &str) -> char {
    let flags = fdinfo.lines().find_map(|l| l.strip_prefix("flags:")).and_then(|v| u32::from_str_radix(v.trim(), 8).ok()).unwrap_or(0);
    match flags & 0o3 {
        0 => 'r',
        1 => 'w',
        _ => 'u',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &str = "9120 (rustc (my) crate) R 9101 9101 2290 34817 9101 4194304 82331 0 0 0 4210 377 0 0 20 0 18 0 175800 2147483648 131072 18446744073709551615 1 1 0 0 0 0 0 4096 0 0 0 0 17 5 0 0 12 0 0";

    #[test]
    fn pid_stat_with_parens_in_comm() {
        let p = parse_pid_stat(STAT).unwrap();
        assert_eq!(p.pid, 9120);
        assert_eq!(p.comm, "rustc (my) crate");
        assert_eq!(p.state, 'R');
        assert_eq!(p.ppid, 9101);
        assert_eq!(p.utime, 4210);
        assert_eq!(p.stime, 377);
        assert_eq!(p.priority, 20);
        assert_eq!(p.nice, 0);
        assert_eq!(p.num_threads, 18);
        assert_eq!(p.starttime, 175800);
        assert_eq!(p.vsize, 2147483648);
        assert_eq!(p.rss_pages, 131072);
        assert_eq!(p.processor, 5);
        assert_eq!(p.blkio_ticks, 12);
        assert!(parse_pid_stat("garbage").is_none());
    }

    #[test]
    fn statm_io_cmdline_environ() {
        assert_eq!(parse_statm("1000 200 30 1 0 100 0\n"), (1000, 200, 30));
        assert_eq!(parse_io("rchar: 5\nwchar: 6\nread_bytes: 4096\nwrite_bytes: 8192\n"), (4096, 8192));
        assert_eq!(parse_cmdline(b"nvim\0config.kdl\0"), "nvim config.kdl");
        assert_eq!(parse_environ(b"A=1\0B=x=y\0"), vec![("A".into(), "1".into()), ("B".into(), "x=y".into())]);
    }

    #[test]
    fn proc_stat_and_split() {
        let a = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 50 0 25 400 25 0 0 0 0 0\ncpu1 50 0 25 400 25 0 0 0 0 0\nintr 1\n";
        let b = "cpu  200 10 100 860 60 10 0 0 0 0\ncpu0 100 10 50 430 30 5 0 0 0 0\ncpu1 100 0 50 430 30 5 0 0 0 0\n";
        let (ta, ca) = parse_proc_stat(a);
        let (tb, cb) = parse_proc_stat(b);
        assert_eq!(ca.len(), 2);
        let s = cpu_split(&ta, &tb);
        // dt = 1240 - 1000 = 240; idle delta = 70 → 70.8 % busy
        assert!((s.total - (100.0 - 70.0 * 100.0 / 240.0)).abs() < 0.01);
        assert!((s.user - 100.0 * 100.0 / 240.0).abs() < 0.01);
        let c0 = cpu_split(&ca[0], &cb[0]);
        assert!(c0.total > 0.0 && c0.total <= 100.0);
        assert_eq!(cpu_split(&ta, &ta), CpuSplit::default());
    }

    #[test]
    fn meminfo_htop_math() {
        let s = "MemTotal: 32000000 kB\nMemFree: 2000000 kB\nMemAvailable: 20000000 kB\nBuffers: 300000 kB\nCached: 10000000 kB\nSReclaimable: 500000 kB\nShmem: 900000 kB\nSwapTotal: 8000000 kB\nSwapFree: 7000000 kB\n";
        let m = parse_meminfo(s);
        assert_eq!(m.cache(), 9_600_000);
        assert_eq!(m.used(), 32_000_000 - 2_000_000 - 300_000 - 9_600_000);
        assert_eq!(m.swap_used(), 1_000_000);
    }

    #[test]
    fn loadavg_net_disk() {
        assert_eq!(parse_loadavg("0.52 0.61 0.70 2/1234 5678"), ([0.52, 0.61, 0.70], 2, 1234));
        let net = "Inter-|   Receive\n face |bytes packets\n    lo: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\nenp5s0: 5000 10 0 0 0 0 0 0 7000 9 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(net), vec![("lo".into(), 100, 200), ("enp5s0".into(), 5000, 7000)]);
        let ds = " 259       0 nvme0n1 100 0 2000 0 50 0 4000 0 0 0 0\n 259       1 nvme0n1p1 1 0 20 0 0 0 0 0 0 0 0\n";
        assert_eq!(parse_diskstats(ds)[0], ("nvme0n1".into(), 2000, 4000));
    }

    #[test]
    fn whole_disks() {
        assert!(is_whole_disk("nvme0n1"));
        assert!(!is_whole_disk("nvme0n1p2"));
        assert!(is_whole_disk("sda"));
        assert!(!is_whole_disk("sda1"));
        assert!(is_whole_disk("mmcblk0"));
        assert!(!is_whole_disk("mmcblk0p1"));
        assert!(!is_whole_disk("loop0"));
        assert!(!is_whole_disk("dm-0"));
        assert!(!is_whole_disk("zram0"));
    }

    #[test]
    fn mounts_dedupe_and_unescape() {
        let s = "/dev/nvme0n1p2 / ext4 rw 0 0\n/dev/nvme0n1p2 /nix/store ext4 ro 0 0\nproc /proc proc rw 0 0\n/dev/sda1 /run/media/user/MY\\040DISK vfat rw 0 0\n/dev/loop0 /snap squashfs ro 0 0\n";
        let m = parse_mounts(s);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].dir, "/");
        assert_eq!(m[1].dir, "/run/media/user/MY DISK");
    }

    #[test]
    fn locks() {
        let s = "1: POSIX  ADVISORY  WRITE 3310 00:1a:123456 0 EOF\n1: -> POSIX  ADVISORY  WRITE 3311 00:1a:123456 0 EOF\n2: FLOCK  ADVISORY  WRITE 9101 103:02:777 0 EOF\n";
        let l = parse_locks(s);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], LockEntry { kind: "POSIX".into(), mode: "WRITE".into(), pid: 3310, major: 0, minor: 0x1a, inode: 123456 });
        assert_eq!(l[1].major, 0x103);
    }

    #[test]
    fn misc_parsers() {
        assert_eq!(parse_pressure_some10("some avg10=12.50 avg60=1 avg300=0 total=1\nfull avg10=0 avg60=0 avg300=0 total=0\n"), 12.5);
        assert_eq!(parse_vmstat("nr_free 1\noom_kill 3\noom_kill_x 9\n", "oom_kill"), 3);
        let pw = parse_passwd("root:x:0:0::/root:/bin/sh\nuser:x:1000:100::/home/user:/bin/zsh\n");
        assert_eq!(pw[&1000], "user");
        let (m, c) = parse_cpuinfo(
            "processor: 0\nmodel name\t: AMD Ryzen\nphysical id: 0\ncore id: 0\nprocessor: 1\nphysical id: 0\ncore id: 0\nprocessor: 2\nphysical id: 0\ncore id: 1\n",
        );
        assert_eq!((m.as_str(), c), ("AMD Ryzen", 2));
        assert_eq!(parse_dpm_current("0: 500Mhz\n1: 1200Mhz *\n2: 2600Mhz\n"), Some(1200));
        assert_eq!(
            parse_drm_fdinfo("pos: 0\ndrm-driver: amdgpu\ndrm-client-id: 42\ndrm-engine-gfx: 1000 ns\ndrm-engine-compute: 500 ns\ndrm-engine-dma: 7 ns\n"),
            Some((42, 1500))
        );
        assert_eq!(parse_drm_fdinfo("pos: 0\nflags: 02\n"), None);
        assert_eq!(fd_mode("pos:\t0\nflags:\t02100002\n"), 'u');
        assert_eq!(fd_mode("flags:\t0100000\n"), 'r');
        assert_eq!(fd_mode("flags:\t01\n"), 'w');
    }
}
