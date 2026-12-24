//! Things the user does to processes: signals, nice, affinity, io priority, strace.
//! Each returns the shell equivalent for the toast. When the kernel says EPERM the caller
//! can retry the same command through `pkexec` ([`pkexec`]).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// When a process started: clock ticks since boot, and the same in seconds.
pub fn started(pid: u32) -> Option<(u64, f64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let ticks = crate::sys::procfs::parse_pid_stat(&stat)?.starttime;
    // SAFETY: sysconf has no memory arguments.
    let per_sec = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1);
    Some((ticks, ticks as f64 / per_sec as f64))
}

/// [`kill`] for one certain process: the pid and the start time from [`started`].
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

/// The nice value a process has right now.
pub fn nice(pid: u32) -> Option<i32> {
    // SAFETY: plain syscalls; -1 is a valid nice value, so errno tells an error.
    unsafe {
        *libc::__errno_location() = 0;
        let n = libc::getpriority(libc::PRIO_PROCESS, pid);
        (n != -1 || errno() == 0).then_some(n)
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

/// What to ask strace for: times, how long each call took, every thread, short strings.
fn strace_args(pid: u32) -> [String; 7] {
    ["-p".into(), pid.to_string(), "-tt".into(), "-T".into(), "-f".into(), "-s".into(), "64".into()]
}

/// The command a trace runs, as the panel shows it.
pub fn trace_command(pid: u32, privileged: bool) -> String {
    format!("{}strace {}", if privileged { "pkexec " } else { "" }, strace_args(pid).join(" "))
}

/// One line of a trace.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceLine {
    /// `51:06.201`: minutes, seconds, milliseconds.
    pub at: String,
    /// The call without thread, time and duration.
    pub text: String,
    /// The line as strace wrote it.
    pub raw: String,
}

/// What a line tells about the calls.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    line: TraceLine,
    /// The call's name (`None` for signals and exits).
    name: Option<String>,
    /// A call begins on this line (not the second half of one).
    starts: bool,
    /// How long the call took; only on the line where it returns.
    took: Option<f64>,
}

/// A line of `strace -tt -T -f`; `None` when it is strace itself talking.
fn parse_trace_line(raw: &str) -> Option<Seen> {
    let mut s = raw.trim_end();
    if let Some(rest) = s.strip_prefix("[pid") {
        s = rest.split_once(']')?.1.trim_start();
    }
    let (time, rest) = s.split_once(' ')?;
    let digits = |c: &str, n: usize| c.len() == n && c.bytes().all(|b| b.is_ascii_digit());
    let (hms, frac) = time.split_once('.')?;
    let v: Vec<&str> = hms.split(':').collect();
    if v.len() != 3 || !v.iter().all(|x| digits(x, 2)) || !digits(frac, 6) {
        return None;
    }
    let at = format!("{}:{}.{}", v[1], v[2], &frac[..3]);
    let mut text = rest.trim();
    let mut took = None;
    if let Some((head, t)) = text.strip_suffix('>').and_then(|h| h.rsplit_once('<'))
        && let Ok(t) = t.parse::<f64>()
    {
        (text, took) = (head.trim_end(), Some(t));
    }
    let ident = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let (name, starts, text) = if let Some((n, tail)) = text.strip_prefix("<... ").and_then(|r| r.split_once(" resumed>")) {
        (Some(n.to_string()), false, format!("{n}(…{tail}"))
    } else {
        let n = text.split_once('(').map(|x| x.0).filter(|n| ident(n));
        (n.map(str::to_string), n.is_some(), text.replace("<unfinished ...>", "…"))
    };
    // strace lines the results up in a column
    let text = match text.rsplit_once(" = ") {
        Some((call, result)) => format!("{} = {result}", call.trim_end()),
        None => text,
    };
    Some(Seen { line: TraceLine { at, text, raw: raw.to_string() }, name, starts, took })
}

/// Everything a trace has shown so far.
pub struct TraceLog {
    pub lines: VecDeque<TraceLine>,
    pub calls: u64,
    /// The kernel refused to attach.
    pub denied: bool,
    /// What strace (or pkexec) last said about itself.
    pub said: String,
    /// Seconds spent in each call, over all threads.
    spent: HashMap<String, f64>,
    /// (when, calls until then), a few times a second, for the rate.
    marks: VecDeque<(Instant, u64)>,
}

/// Lines kept.
pub const STRACE_KEEP: usize = 400;
/// The rate is counted over the last seconds.
const RATE_OVER: Duration = Duration::from_secs(3);

impl TraceLog {
    fn new(now: Instant) -> TraceLog {
        TraceLog { lines: VecDeque::new(), calls: 0, denied: false, said: String::new(), spent: HashMap::new(), marks: VecDeque::from([(now, 0)]) }
    }

    fn push(&mut self, raw: &str, now: Instant) {
        let Some(seen) = parse_trace_line(raw) else {
            self.denied |= raw.contains("Operation not permitted");
            if !raw.trim().is_empty() {
                self.said = raw.trim().to_string();
            }
            return;
        };
        self.lines.push_back(seen.line);
        if self.lines.len() > STRACE_KEEP {
            self.lines.pop_front();
        }
        if let (Some(name), Some(took)) = (&seen.name, seen.took) {
            *self.spent.entry(name.clone()).or_default() += took;
        }
        if seen.starts {
            self.calls += 1;
        }
        if self.marks.back().is_none_or(|m| now.duration_since(m.0) >= Duration::from_millis(200)) {
            self.marks.push_back((now, self.calls));
            while self.marks.len() > 2 && now.duration_since(self.marks[1].0) > RATE_OVER {
                self.marks.pop_front();
            }
        }
    }

    /// Calls a second over the last few seconds; `None` in the first moments.
    pub fn rate(&self, now: Instant) -> Option<f64> {
        let from = self.marks.iter().rev().find(|m| now.duration_since(m.0) >= RATE_OVER).or(self.marks.front())?;
        let over = now.duration_since(from.0).as_secs_f64();
        (over >= 0.8).then(|| (self.calls - from.1) as f64 / over)
    }

    /// The `n` calls that took the longest, each with its share (0…1) of the time spent in calls.
    pub fn slowest(&self, n: usize) -> Vec<(String, f32)> {
        let all: f64 = self.spent.values().sum();
        if all <= 0.0 {
            return Vec::new();
        }
        let mut v: Vec<(String, f32)> = self.spent.iter().map(|(k, t)| (k.clone(), (t / all) as f32)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.truncate(n);
        v.retain(|x| x.1 >= 0.005);
        v
    }
}

/// A running strace: what it writes arrives in a shared log.
pub struct Strace {
    pub pid: u32,
    pub privileged: bool,
    pub log: Arc<Mutex<TraceLog>>,
    /// The reader lets go of the pipe: a strace run by root cannot be signalled by us, but it
    /// ends when nobody reads it any more.
    let_go: Arc<AtomicBool>,
    child: Option<Child>,
}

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
        cmd.args(strace_args(pid)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        // SAFETY: prctl(PR_SET_PDEATHSIG) is async-signal-safe and touches no memory: the
        // trace ends with the app, however the app ends.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT as libc::c_ulong);
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{} is not installed.", if privileged { "pkexec" } else { "strace" }),
            _ => format!("strace did not start: {e}."),
        })?;
        let stderr = child.stderr.take().ok_or("strace did not start.")?;
        let log = Arc::new(Mutex::new(TraceLog::new(Instant::now())));
        let let_go = Arc::new(AtomicBool::new(false));
        let (buf, stop) = (log.clone(), let_go.clone());
        std::thread::Builder::new()
            .name("strace".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Ok(mut b) = buf.lock() {
                        b.push(&line, Instant::now());
                    }
                    let _ = notify.send(());
                }
                let _ = notify.send(());
            })
            .map_err(|e| e.to_string())?;
        Ok(Strace { pid, privileged, log, let_go, child: Some(child) })
    }

    pub fn running(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    pub fn detach(&mut self) {
        self.let_go.store(true, Ordering::Relaxed);
        if self.running()
            && let Some(c) = &self.child
        {
            // SIGINT makes strace detach cleanly from the tracee.
            // SAFETY: kill has no memory arguments; the child is not reaped yet.
            unsafe { libc::kill(c.id() as libc::pid_t, libc::SIGINT) };
        }
    }
}

impl Drop for Strace {
    fn drop(&mut self) {
        self.detach();
        let Some(mut child) = self.child.take() else { return };
        // reap it off the UI thread, and insist when it does not listen
        let _ = std::thread::Builder::new().name("strace-end".into()).spawn(move || {
            for _ in 0..50 {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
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

    #[test]
    fn trace_lines() {
        let s = parse_trace_line(r#"[pid  4821] 15:51:06.214321 read(24, "x = 1", 4096)      = 512 <0.000040>"#).unwrap();
        assert_eq!((s.line.at.as_str(), s.line.text.as_str()), ("51:06.214", r#"read(24, "x = 1", 4096) = 512"#));
        assert_eq!((s.name.as_deref(), s.starts, s.took), (Some("read"), true, Some(0.000040)));
        // one call on two lines: counted where it starts, timed where it returns
        let a = parse_trace_line("15:51:06.200000 futex(0x7f1c, FUTEX_WAIT, 2 <unfinished ...>").unwrap();
        assert_eq!((a.name.as_deref(), a.starts, a.took), (Some("futex"), true, None));
        assert_eq!(a.line.text, "futex(0x7f1c, FUTEX_WAIT, 2 …");
        let b = parse_trace_line("15:51:06.300000 <... futex resumed>)      = 0 <0.100000>").unwrap();
        assert_eq!((b.name.as_deref(), b.starts, b.took), (Some("futex"), false, Some(0.1)));
        assert_eq!(b.line.text, "futex(…) = 0");
        // not calls
        let e = parse_trace_line("15:51:06.300000 +++ exited with 0 +++").unwrap();
        assert_eq!((e.name, e.starts), (None, false));
        assert_eq!(parse_trace_line("strace: Process 4821 attached"), None);
        assert_eq!(parse_trace_line("strace: attach: ptrace(PTRACE_SEIZE, 1): Operation not permitted"), None);
    }

    #[test]
    fn trace_log_counts_and_times() {
        let t0 = Instant::now();
        let mut l = TraceLog::new(t0);
        for i in 0..40u64 {
            let now = t0 + Duration::from_millis(i * 100);
            l.push("10:00:00.000000 read(3, \"\", 1) = 0 <0.030000>", now);
            l.push("10:00:00.000000 futex(0x1, FUTEX_WAIT) = 0 <0.010000>", now);
        }
        assert_eq!(l.calls, 80);
        let r = l.rate(t0 + Duration::from_millis(3900)).unwrap();
        assert!((18.0..22.0).contains(&r), "{r}");
        // nothing more: the rate falls
        assert!(l.rate(t0 + Duration::from_secs(60)).unwrap() < 0.1);
        let top = l.slowest(4);
        assert_eq!(top[0].0, "read");
        assert!((top[0].1 - 0.75).abs() < 0.001 && (top[1].1 - 0.25).abs() < 0.001);
        l.push("strace: attach: ptrace(PTRACE_SEIZE, 1): Operation not permitted", t0);
        assert!(l.denied);
        assert_eq!(trace_command(7, true), "pkexec strace -p 7 -tt -T -f -s 64");
    }
}
