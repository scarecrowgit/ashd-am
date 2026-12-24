//! What the detail panel shows for one process: open files, environment, file locks,
//! cpu affinity, io priority. Each read is small; the app runs them off the UI thread.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::OnceLock;

use super::procfs;
use crate::format::parse_cpu_list;
use crate::model::IoPrio;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenFile {
    /// `cwd`, `rtd`, `txt`, or the fd number with its mode (`3u`, `4r`).
    pub fd: String,
    /// `file`, `dir`, `char`, `pipe`, `unix`, `tcp`, `udp`, `epoll`, `mem` …
    pub kind: String,
    pub name: String,
    /// More about it than fits a line (both ends of a connection).
    pub more: Option<String>,
    pub socket: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lock {
    /// `write` or `read`.
    pub mode: String,
    pub path: String,
    /// POSIX, FLOCK …
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct Inspect {
    pub pid: u32,
    pub files: Result<Vec<OpenFile>, String>,
    pub env: Result<Vec<(String, String)>, String>,
    pub locks: Vec<Lock>,
    /// Who waits for a lock it holds.
    pub waiters: Vec<u32>,
    pub affinity: Option<Vec<usize>>,
    pub ioprio: Option<IoPrio>,
}

fn err_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "The kernel shows this only to its owner and to root.".into(),
        std::io::ErrorKind::NotFound => "It has ended.".into(),
        _ => e.to_string(),
    }
}

pub fn inspect(pid: u32, nice: i32) -> Inspect {
    let (locks, waiters) = locks(pid);
    Inspect { pid, files: open_files(pid), env: environ(pid), locks, waiters, affinity: affinity(pid), ioprio: ioprio(pid, nice) }
}

/// The few things the Info tab reads itself.
#[derive(Clone, Debug)]
pub struct Facts {
    pub pid: u32,
    /// The systemd unit it runs in.
    pub unit: Option<String>,
    /// The kernel counts how long processes wait for the disk (`kernel.task_delayacct`).
    pub counts_waits: bool,
}

pub fn facts(pid: u32) -> Facts {
    Facts {
        pid,
        unit: fs::read_to_string(format!("/proc/{pid}/cgroup")).ok().and_then(|s| unit_of(&s)),
        counts_waits: fs::read_to_string("/proc/sys/kernel/task_delayacct").is_ok_and(|s| s.trim() == "1"),
    }
}

/// `/proc/<pid>/cgroup` → the innermost service or scope of its path.
pub fn unit_of(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::").or_else(|| l.split_once(":name=systemd:").map(|x| x.1)))?;
    path.split('/').rev().find(|c| c.ends_with(".service") || c.ends_with(".scope")).map(str::to_string)
}

/// Which cores share a die (their last-level cache) and which share a physical core.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topology {
    /// The cores of each die, in order.
    pub dies: Vec<Vec<usize>>,
    /// The first thread of every physical core.
    pub first: Vec<usize>,
}

/// Read once; `ASHD_AM_CPU_ROOT` replaces `/sys/devices/system/cpu`.
pub fn topology() -> &'static Topology {
    static T: OnceLock<Topology> = OnceLock::new();
    T.get_or_init(|| {
        let root = std::env::var("ASHD_AM_CPU_ROOT").unwrap_or_else(|_| "/sys/devices/system/cpu".into());
        read_topology(|f| fs::read_to_string(format!("{root}/{f}")).ok())
    })
}

fn read_topology(read: impl Fn(&str) -> Option<String>) -> Topology {
    let online = read("online").map(|s| parse_cpu_list(&s)).unwrap_or_default();
    let mut t = Topology::default();
    for c in online {
        if !t.dies.iter().any(|d| d.contains(&c)) {
            // without a shared cache to go by, everything left is one die
            match read(&format!("cpu{c}/cache/index3/shared_cpu_list")).map(|s| parse_cpu_list(&s)).filter(|l| l.contains(&c)) {
                Some(l) => t.dies.push(l),
                None => match t.dies.last_mut() {
                    Some(d) => d.push(c),
                    None => t.dies.push(vec![c]),
                },
            }
        }
        let twins = read(&format!("cpu{c}/topology/thread_siblings_list")).map(|s| parse_cpu_list(&s)).unwrap_or_default();
        if twins.first().is_none_or(|f| *f == c) {
            t.first.push(c);
        }
    }
    t
}

pub fn environ(pid: u32) -> Result<Vec<(String, String)>, String> {
    let b = fs::read(format!("/proc/{pid}/environ")).map_err(|e| err_text(&e))?;
    let mut v = procfs::parse_environ(&b);
    v.sort();
    Ok(v)
}

/// (kind, name, more) of a socket.
type Sock = (String, String, Option<String>);

/// `/proc/<pid>/net/{tcp,udp,...}` by inode: who is at the other end.
fn sockets(pid: u32) -> HashMap<u64, Sock> {
    let mut m = HashMap::new();
    for (file, kind) in [("tcp", "tcp"), ("udp", "udp"), ("tcp6", "tcp"), ("udp6", "udp")] {
        let Ok(s) = fs::read_to_string(format!("/proc/{pid}/net/{file}")) else { continue };
        for line in s.lines().skip(1) {
            let v: Vec<&str> = line.split_whitespace().collect();
            if v.len() < 10 {
                continue;
            }
            let Ok(inode) = v[9].parse::<u64>() else { continue };
            let state = if file.starts_with("tcp") { tcp_state(v[3]) } else { "" };
            let l = hexaddr(v[1]);
            let r = hexaddr(v[2]);
            let nobody = r.ends_with(":0");
            let name = match (nobody, state) {
                (true, "LISTEN") => format!("{l}, listens"),
                (true, _) => l,
                (false, "" | "ESTABLISHED") => r.clone(),
                (false, _) => format!("{r}, {}", state.to_lowercase().replace('_', " ")),
            };
            let more = (!nobody).then(|| format!("{} to {r}", hexaddr(v[1])));
            m.insert(inode, (kind.to_string(), name, more));
        }
    }
    if let Ok(s) = fs::read_to_string(format!("/proc/{pid}/net/unix")) {
        for line in s.lines().skip(1) {
            let v: Vec<&str> = line.split_whitespace().collect();
            if v.len() < 7 {
                continue;
            }
            let Ok(inode) = v[6].parse::<u64>() else { continue };
            let path = v.get(7).map(|p| p.to_string()).unwrap_or_else(|| {
                let ty = match v[4] {
                    "0001" => "a stream",
                    "0002" => "datagrams",
                    "0005" => "packets",
                    _ => "a socket",
                };
                format!("{ty}{}", if v[5] == "03" { ", connected" } else { "" })
            });
            m.insert(inode, ("unix".into(), path, None));
        }
    }
    m
}

fn tcp_state(hex: &str) -> &'static str {
    match hex {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        _ => "",
    }
}

/// "0100007F:1F90" → "127.0.0.1:8080"; IPv6 in brackets.
pub fn hexaddr(s: &str) -> String {
    let Some((a, p)) = s.split_once(':') else { return s.to_string() };
    let port = u16::from_str_radix(p, 16).unwrap_or(0);
    if a.len() == 8 {
        let v = u32::from_str_radix(a, 16).unwrap_or(0);
        let ip = std::net::Ipv4Addr::from(v.swap_bytes());
        format!("{ip}:{port}")
    } else if a.len() == 32 {
        let mut b = [0u8; 16];
        for i in 0..4 {
            let w = u32::from_str_radix(&a[i * 8..i * 8 + 8], 16).unwrap_or(0).swap_bytes();
            b[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        format!("[{}]:{port}", std::net::Ipv6Addr::from(b))
    } else {
        s.to_string()
    }
}

/// The kind and the plain name of an `anon_inode:` link.
fn anon(target: &str) -> (&'static str, String) {
    let name = target.trim_start_matches("anon_inode:").trim_matches(|c| c == '[' || c == ']');
    let kind = match name {
        "eventpoll" => "epoll",
        "inotify" | "fanotify" => "inot",
        "eventfd" => "event",
        "timerfd" => "timer",
        "signalfd" => "sig",
        "pidfd" => "pid",
        "io_uring" => "uring",
        _ => "anon",
    };
    (kind, name.to_string())
}

pub fn open_files(pid: u32) -> Result<Vec<OpenFile>, String> {
    let base = format!("/proc/{pid}");
    let mut out = Vec::new();
    for (fd, link) in [("cwd", "cwd"), ("rtd", "root"), ("txt", "exe")] {
        if let Ok(p) = fs::read_link(format!("{base}/{link}")) {
            let name = p.to_string_lossy().into_owned();
            // its root is worth a line only when it is not everybody's
            if fd != "rtd" || name != "/" {
                out.push(OpenFile { fd: fd.into(), kind: if fd == "txt" { "file" } else { "dir" }.into(), name, more: None, socket: false });
            }
        }
    }
    let dir = fs::read_dir(format!("{base}/fd")).map_err(|e| err_text(&e))?;
    let mut fds: Vec<u32> = dir.flatten().filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok())).collect();
    fds.sort_unstable();
    let mut socks: Option<HashMap<u64, Sock>> = None;
    for fd in fds {
        let path = format!("{base}/fd/{fd}");
        let Ok(target) = fs::read_link(&path) else { continue };
        let target = target.to_string_lossy().into_owned();
        let mode = fs::read_to_string(format!("{base}/fdinfo/{fd}")).map(|s| procfs::fd_mode(&s)).unwrap_or('u');
        let socket = target.starts_with("socket:[");
        let (kind, name, more) = if let Some(rest) = target.strip_prefix("socket:[") {
            let inode: u64 = rest.trim_end_matches(']').parse().unwrap_or(0);
            let s = socks.get_or_insert_with(|| sockets(pid));
            s.get(&inode).cloned().unwrap_or_else(|| ("sock".into(), target.clone(), None))
        } else if target.starts_with("pipe:") {
            ("pipe".into(), target, None)
        } else if target.starts_with("anon_inode:") {
            let (kind, name) = anon(&target);
            (kind.into(), name, None)
        } else if target.starts_with("/memfd:") {
            ("mem".into(), target.trim_end_matches(" (deleted)").to_string(), None)
        } else {
            let kind = match fs::metadata(&path) {
                Ok(m) => {
                    use std::os::unix::fs::FileTypeExt;
                    let ft = m.file_type();
                    if ft.is_dir() {
                        "dir"
                    } else if ft.is_char_device() {
                        "char"
                    } else if ft.is_block_device() {
                        "block"
                    } else if ft.is_fifo() {
                        "pipe"
                    } else {
                        "file"
                    }
                }
                Err(_) => "?",
            };
            (kind.to_string(), target, None)
        };
        out.push(OpenFile { fd: format!("{fd}{mode}"), kind, name, more, socket });
    }
    Ok(out)
}

/// The pids waiting for a lock that `pid` holds. In /proc/locks a waiter (`->`) carries the
/// number of the lock it waits for.
pub fn lock_waiters(s: &str, pid: u32) -> Vec<u32> {
    let mut held: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for line in s.lines() {
        let v: Vec<&str> = line.split_whitespace().collect();
        if v.get(1) == Some(&"->") {
            if held.contains(v[0])
                && let Some(p) = v.get(5).and_then(|p| p.parse().ok())
                && !out.contains(&p)
            {
                out.push(p);
            }
        } else if v.get(4).and_then(|p| p.parse::<u32>().ok()) == Some(pid) {
            held.insert(v[0]);
        }
    }
    out
}

/// The locks `pid` holds (paths resolved through its fds) and who waits for them.
pub fn locks(pid: u32) -> (Vec<Lock>, Vec<u32>) {
    let Ok(s) = fs::read_to_string("/proc/locks") else { return Default::default() };
    let mine: Vec<procfs::LockEntry> = procfs::parse_locks(&s).into_iter().filter(|l| l.pid == pid).collect();
    if mine.is_empty() {
        return Default::default();
    }
    // inode → path among this process's fds
    let mut by_inode: HashMap<(u64, u32, u32), String> = HashMap::new();
    if let Ok(dir) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for e in dir.flatten() {
            let p = e.path();
            if let (Ok(m), Ok(t)) = (fs::metadata(&p), fs::read_link(&p)) {
                let dev = m.dev();
                let (maj, min) = (libc::major(dev), libc::minor(dev));
                by_inode.insert((m.ino(), maj, min), t.to_string_lossy().into_owned());
            }
        }
    }
    let held = mine
        .into_iter()
        .map(|l| {
            let path = by_inode
                .get(&(l.inode, l.major, l.minor))
                // btrfs gives stat another device number than /proc/locks
                .or_else(|| by_inode.iter().find(|(k, _)| k.0 == l.inode).map(|x| x.1))
                .cloned()
                .unwrap_or_else(|| format!("inode {} on {:x}:{:x}", l.inode, l.major, l.minor));
            Lock { mode: l.mode.to_lowercase(), path, kind: l.kind }
        })
        .collect();
    (held, lock_waiters(&s, pid))
}

pub fn affinity(pid: u32) -> Option<Vec<usize>> {
    // SAFETY: cpu_set_t is plain data; sched_getaffinity writes at most its size.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(pid as libc::pid_t, std::mem::size_of::<libc::cpu_set_t>(), &mut set) != 0 {
            return None;
        }
        Some((0..libc::CPU_SETSIZE as usize).filter(|c| libc::CPU_ISSET(*c, &set)).collect())
    }
}

pub fn ioprio(pid: u32, nice: i32) -> Option<IoPrio> {
    // SAFETY: ioprio_get(IOPRIO_WHO_PROCESS, pid) has no memory arguments.
    let r = unsafe { libc::syscall(libc::SYS_ioprio_get, 1, pid as libc::c_long) };
    if r < 0 { None } else { Some(IoPrio::from_raw(r as i32, nice)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_addresses() {
        assert_eq!(hexaddr("0100007F:1F90"), "127.0.0.1:8080");
        assert_eq!(hexaddr("00000000000000000000000001000000:0016"), "[::1]:22");
    }

    #[test]
    fn inspect_self() {
        let me = std::process::id();
        let i = inspect(me, 0);
        let files = i.files.expect("own fds are readable");
        assert!(files.iter().any(|f| f.fd == "cwd"));
        assert!(i.env.is_ok());
        assert!(i.affinity.is_some_and(|a| !a.is_empty()));
        assert!(i.ioprio.is_some());
    }

    #[test]
    fn units() {
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-niri-zen-4821.scope\n";
        assert_eq!(unit_of(app).as_deref(), Some("app-niri-zen-4821.scope"));
        // a unit that makes groups of its own inside
        assert_eq!(unit_of("0::/system.slice/nix-daemon.service/supervisor\n").as_deref(), Some("nix-daemon.service"));
        assert_eq!(unit_of("1:name=systemd:/init.scope\n0::/\n").as_deref(), Some("init.scope"));
        assert_eq!(unit_of("0::/\n"), None);
    }

    #[test]
    fn who_waits_for_a_lock() {
        let s = "1: FLOCK  ADVISORY  WRITE 3310 00:1a:12 0 EOF\n1: -> FLOCK  ADVISORY  WRITE 3311 00:1a:12 0 EOF\n1: -> FLOCK  ADVISORY  WRITE 3312 00:1a:12 0 EOF\n2: POSIX  ADVISORY  READ 9101 103:02:777 0 EOF\n";
        assert_eq!(lock_waiters(s, 3310), [3311, 3312]);
        assert!(lock_waiters(s, 9101).is_empty());
    }

    #[test]
    fn dies_and_cores() {
        // a 7900X: two dies of six cores, the second threads after all the first ones
        let two = |f: &str| {
            let c: usize = f.strip_prefix("cpu")?.split('/').next()?.parse().ok()?;
            let low = c % 12 < 6;
            Some(if f.ends_with("thread_siblings_list") {
                format!("{},{}\n", c % 12, c % 12 + 12)
            } else if low {
                "0-5,12-17\n".into()
            } else {
                "6-11,18-23\n".into()
            })
        };
        let t = read_topology(|f| if f == "online" { Some("0-23\n".into()) } else { two(f) });
        assert_eq!(t.dies, [vec![0, 1, 2, 3, 4, 5, 12, 13, 14, 15, 16, 17], vec![6, 7, 8, 9, 10, 11, 18, 19, 20, 21, 22, 23]]);
        assert_eq!(t.first, (0..12).collect::<Vec<_>>());
        // nothing known about caches: one die
        let t = read_topology(|f| (f == "online").then(|| "0-3".into()));
        assert_eq!((t.dies.len(), t.dies[0].len(), t.first.len()), (1, 4, 4));
    }

    #[test]
    fn unnamed_files() {
        assert_eq!(anon("anon_inode:[eventpoll]"), ("epoll", "eventpoll".into()));
        assert_eq!(anon("anon_inode:inotify"), ("inot", "inotify".into()));
    }
}
