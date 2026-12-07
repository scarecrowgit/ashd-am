//! What the detail panel shows for one process: open files, environment, file locks,
//! cpu affinity, io priority. Each read is small; the app runs them off the UI thread.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;

use super::procfs;
use crate::model::IoPrio;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenFile {
    /// `cwd`, `rtd`, `txt`, or the fd number with its mode (`3u`, `4r`).
    pub fd: String,
    /// REG DIR CHR FIFO unix IPv4 sock …
    pub kind: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Inspect {
    pub pid: u32,
    pub files: Result<Vec<OpenFile>, String>,
    pub env: Result<Vec<(String, String)>, String>,
    pub locks: Vec<(String, String, String)>,
    pub affinity: Option<Vec<usize>>,
    pub ioprio: Option<IoPrio>,
}

fn err_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "permission denied (another user's process)".into(),
        std::io::ErrorKind::NotFound => "process has exited".into(),
        _ => e.to_string(),
    }
}

pub fn inspect(pid: u32, nice: i32) -> Inspect {
    Inspect { pid, files: open_files(pid), env: environ(pid), locks: locks(pid), affinity: affinity(pid), ioprio: ioprio(pid, nice) }
}

pub fn environ(pid: u32) -> Result<Vec<(String, String)>, String> {
    let b = fs::read(format!("/proc/{pid}/environ")).map_err(|e| err_text(&e))?;
    let mut v = procfs::parse_environ(&b);
    v.sort();
    Ok(v)
}

/// `/proc/<pid>/net/{tcp,udp,...}` inode → "local→remote (STATE)".
fn sockets(pid: u32) -> HashMap<u64, (String, String)> {
    let mut m = HashMap::new();
    for (file, kind) in [("tcp", "IPv4"), ("udp", "IPv4"), ("tcp6", "IPv6"), ("udp6", "IPv6")] {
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
            let name = if r.ends_with(":0") && (r.starts_with("0.0.0.0") || r.starts_with("[::]")) {
                format!("{l}{}", if state.is_empty() { String::new() } else { format!(" ({state})") })
            } else {
                format!("{l}→{r}{}", if state.is_empty() { String::new() } else { format!(" ({state})") })
            };
            m.insert(inode, (kind.to_string(), format!("{} {name}", if file.starts_with("udp") { "UDP" } else { "TCP" })));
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
                    "0001" => "STREAM",
                    "0002" => "DGRAM",
                    "0005" => "SEQPACKET",
                    _ => "?",
                };
                format!("type={ty}{}", if v[5] == "03" { " (CONNECTED)" } else { "" })
            });
            m.insert(inode, ("unix".into(), path));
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

pub fn open_files(pid: u32) -> Result<Vec<OpenFile>, String> {
    let base = format!("/proc/{pid}");
    let mut out = Vec::new();
    for (fd, link) in [("cwd", "cwd"), ("rtd", "root"), ("txt", "exe")] {
        if let Ok(p) = fs::read_link(format!("{base}/{link}")) {
            out.push(OpenFile { fd: fd.into(), kind: if fd == "txt" { "REG".into() } else { "DIR".into() }, name: p.to_string_lossy().into_owned() });
        }
    }
    let dir = fs::read_dir(format!("{base}/fd")).map_err(|e| err_text(&e))?;
    let mut fds: Vec<u32> = dir.flatten().filter_map(|e| e.file_name().to_str().and_then(|s| s.parse().ok())).collect();
    fds.sort_unstable();
    let mut socks: Option<HashMap<u64, (String, String)>> = None;
    for fd in fds {
        let path = format!("{base}/fd/{fd}");
        let Ok(target) = fs::read_link(&path) else { continue };
        let target = target.to_string_lossy().into_owned();
        let mode = fs::read_to_string(format!("{base}/fdinfo/{fd}")).map(|s| procfs::fd_mode(&s)).unwrap_or('u');
        let (kind, name) = if let Some(rest) = target.strip_prefix("socket:[") {
            let inode: u64 = rest.trim_end_matches(']').parse().unwrap_or(0);
            let s = socks.get_or_insert_with(|| sockets(pid));
            s.get(&inode).cloned().unwrap_or_else(|| ("sock".into(), target.clone()))
        } else if target.starts_with("pipe:") {
            ("FIFO".into(), target.clone())
        } else if target.starts_with("anon_inode:") {
            ("a_inode".into(), target.trim_start_matches("anon_inode:").to_string())
        } else {
            let kind = match fs::metadata(&path) {
                Ok(m) => {
                    use std::os::unix::fs::FileTypeExt;
                    let ft = m.file_type();
                    if ft.is_dir() {
                        "DIR"
                    } else if ft.is_char_device() {
                        "CHR"
                    } else if ft.is_block_device() {
                        "BLK"
                    } else if ft.is_fifo() {
                        "FIFO"
                    } else {
                        "REG"
                    }
                }
                Err(_) => "?",
            };
            (kind.to_string(), target.clone())
        };
        out.push(OpenFile { fd: format!("{fd}{mode}"), kind, name });
    }
    Ok(out)
}

/// (kind, mode, path) of the locks `pid` holds; paths resolved through its fds.
pub fn locks(pid: u32) -> Vec<(String, String, String)> {
    let Ok(s) = fs::read_to_string("/proc/locks") else { return Vec::new() };
    let mine: Vec<procfs::LockEntry> = procfs::parse_locks(&s).into_iter().filter(|l| l.pid == pid).collect();
    if mine.is_empty() {
        return Vec::new();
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
    mine.into_iter()
        .map(|l| {
            let path = by_inode.get(&(l.inode, l.major, l.minor)).cloned().unwrap_or_else(|| format!("inode {} on {:x}:{:x}", l.inode, l.major, l.minor));
            (l.kind, l.mode, path)
        })
        .collect()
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
}
