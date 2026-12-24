//! Things the user does to processes: signals, nice, affinity, io priority, strace.
//! Each returns the shell equivalent for the toast. When the kernel says EPERM the caller
//! can retry the same command through `pkexec` ([`pkexec`]).

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

pub const SIGNALS: [&str; 31] = [
    "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "BUS", "FPE", "KILL", "USR1", "SEGV", "USR2", "PIPE", "ALRM", "TERM", "STKFLT", "CHLD", "CONT", "STOP",
    "TSTP", "TTIN", "TTOU", "URG", "XCPU", "XFSZ", "VTALRM", "PROF", "WINCH", "POLL", "PWR", "SYS",
];

pub fn signal_name(sig: i32) -> &'static str {
    SIGNALS.get((sig - 1).max(0) as usize).copied().unwrap_or("?")
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Done,
    /// EPERM: needs privileges; the string is the command to run with pkexec.
    Denied(Vec<String>),
    Gone,
    Failed(String),
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

pub fn kill(pid: u32, sig: i32) -> Outcome {
    // SAFETY: kill has no memory arguments.
    if unsafe { libc::kill(pid as libc::pid_t, sig) } == 0 {
        return Outcome::Done;
    }
    match errno() {
        libc::EPERM => Outcome::Denied(vec!["kill".into(), format!("-{}", signal_name(sig)), pid.to_string()]),
        libc::ESRCH => Outcome::Gone,
        e => Outcome::Failed(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

/// (dialogs) When a process started: clock ticks since boot, and the same in seconds.
pub fn started(pid: u32) -> Option<(u64, f64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let ticks = crate::sys::procfs::parse_pid_stat(&stat)?.starttime;
    // SAFETY: sysconf has no memory arguments.
    let per_sec = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1);
    Some((ticks, ticks as f64 / per_sec as f64))
}

/// (dialogs) [`kill`] for one certain process: the pid and the start time from [`started`].
/// If the pid is free or belongs to a newer process, nothing is sent (`Gone`). The pidfd is
/// taken before the check and used after it, so the pid cannot change hands in between.
pub fn kill_exact(pid: u32, start: u64, sig: i32) -> Outcome {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: pidfd_open has no memory arguments.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) } as i32;
    let no_pidfd = fd < 0 && errno() != libc::ESRCH;
    // SAFETY: a non-negative result is a new descriptor that nobody else owns.
    let fd = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
    if (fd.is_none() && !no_pidfd) || started(pid).is_none_or(|s| s.0 != start) {
        return Outcome::Gone;
    }
    let Some(fd) = fd else { return kill(pid, sig) };
    // SAFETY: the descriptor is open; a null siginfo means "like kill".
    if unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), 0) } == 0 {
        return Outcome::Done;
    }
    match errno() {
        libc::EPERM => Outcome::Denied(vec!["kill".into(), format!("-{}", signal_name(sig)), pid.to_string()]),
        libc::ESRCH => Outcome::Gone,
        e => Outcome::Failed(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

pub fn renice(pid: u32, nice: i32) -> Outcome {
    // SAFETY: setpriority has no memory arguments.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice) } == 0 {
        return Outcome::Done;
    }
    match errno() {
        libc::EPERM | libc::EACCES => Outcome::Denied(vec!["renice".into(), "-n".into(), nice.to_string(), "-p".into(), pid.to_string()]),
        libc::ESRCH => Outcome::Gone,
        e => Outcome::Failed(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

pub fn set_affinity(pid: u32, cpus: &[usize]) -> Outcome {
    // SAFETY: cpu_set_t is plain data; sched_setaffinity reads at most its size.
    let r = unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for c in cpus {
            libc::CPU_SET(*c, &mut set);
        }
        libc::sched_setaffinity(pid as libc::pid_t, std::mem::size_of::<libc::cpu_set_t>(), &set)
    };
    if r == 0 {
        return Outcome::Done;
    }
    match errno() {
        libc::EPERM => Outcome::Denied(vec!["taskset".into(), "-cp".into(), crate::format::cpu_list(cpus), pid.to_string()]),
        libc::ESRCH => Outcome::Gone,
        e => Outcome::Failed(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

/// class 1 realtime, 2 best-effort, 3 idle.
pub fn set_ioprio(pid: u32, class: u8, level: u8) -> Outcome {
    let data = if class == 3 { 0 } else { level.min(7) as i64 };
    let prio = ((class as i64) << 13) | data;
    // SAFETY: ioprio_set(IOPRIO_WHO_PROCESS, pid, prio) has no memory arguments.
    let r = unsafe { libc::syscall(libc::SYS_ioprio_set, 1, pid as libc::c_long, prio as libc::c_long) };
    if r == 0 {
        return Outcome::Done;
    }
    match errno() {
        libc::EPERM => {
            let mut cmd = vec!["ionice".to_string(), format!("-c{class}")];
            if class != 3 {
                cmd.push(format!("-n{level}"));
            }
            cmd.extend(["-p".to_string(), pid.to_string()]);
            Outcome::Denied(cmd)
        }
        libc::ESRCH => Outcome::Gone,
        e => Outcome::Failed(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

/// Run `pkexec <cmd…>` and wait (call off the UI thread). Ok when it exited 0.
pub fn pkexec(cmd: &[String]) -> Result<(), String> {
    let out = Command::new("pkexec").args(cmd).stdin(Stdio::null()).output().map_err(|e| format!("pkexec: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("pkexec exited with {}", out.status) } else { err })
    }
}

/// A running `strace -p PID -tt`: its lines arrive on a shared buffer.
pub struct Strace {
    pub pid: u32,
    pub lines: Arc<Mutex<Vec<String>>>,
    child: std::process::Child,
}

pub const STRACE_KEEP: usize = 400;

impl Strace {
    /// `privileged` runs it through pkexec (ptrace of non-children needs CAP_SYS_PTRACE
    /// when kernel.yama.ptrace_scope is 1). `notify` is told when new lines arrive.
    pub fn attach(pid: u32, privileged: bool, notify: mpsc::Sender<()>) -> Result<Strace, String> {
        // The Nix package bakes in its strace; otherwise the one on PATH.
        let strace = option_env!("ASHD_AM_STRACE").unwrap_or("strace");
        let mut cmd = if privileged {
            let mut c = Command::new("pkexec");
            c.arg(strace);
            c
        } else {
            Command::new(strace)
        };
        cmd.args(["-tt", "-f", "-s", "64", "-p", &pid.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("strace: {e}"))?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let lines = Arc::new(Mutex::new(Vec::new()));
        let buf = lines.clone();
        std::thread::Builder::new()
            .name("strace".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if let Ok(mut b) = buf.lock() {
                        b.push(line);
                        let excess = b.len().saturating_sub(STRACE_KEEP);
                        if excess > 0 {
                            b.drain(..excess);
                        }
                    }
                    let _ = notify.send(());
                }
                let _ = notify.send(());
            })
            .map_err(|e| e.to_string())?;
        Ok(Strace { pid, lines, child })
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn detach(&mut self) {
        // SIGINT makes strace detach cleanly from the tracee.
        // SAFETY: kill has no memory arguments.
        unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGINT) };
        let _ = self.child.try_wait();
    }
}

impl Drop for Strace {
    fn drop(&mut self) {
        if self.running() {
            self.detach();
            std::thread::sleep(std::time::Duration::from_millis(20));
            if self.running() {
                let _ = self.child.kill();
            }
        }
        let _ = self.child.try_wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_names() {
        assert_eq!(signal_name(15), "TERM");
        assert_eq!(signal_name(9), "KILL");
        assert_eq!(signal_name(1), "HUP");
        assert_eq!(signal_name(31), "SYS");
    }

    #[test]
    fn errors_map_to_outcomes() {
        // pid 0x7ffffff0 does not exist
        assert_eq!(kill(0x7fff_fff0, 0), Outcome::Gone);
        // pid 1 belongs to root: signal 0 is a permission probe (unless we are root)
        // SAFETY: getuid has no preconditions.
        if unsafe { libc::getuid() } != 0 {
            assert!(matches!(kill(1, 0), Outcome::Denied(_)));
            assert!(matches!(renice(1, 0), Outcome::Denied(_)));
        }
        // our own process: lowering priority (raising nice) is always allowed
        assert_eq!(renice(std::process::id(), 0), Outcome::Done);
    }
}
