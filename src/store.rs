//! On-disk history in `$XDG_STATE_HOME/ashd-am/` (default `~/.local/state/ashd-am/`):
//!
//! - `sys-10s.jsonl` — one [`SysFrame`] every 10 s, trimmed to the last 24 h
//! - `sys-5m.jsonl`  — 5-minute rollups of what aged out of the 10 s log, 7 days
//! - `events.jsonl`  — jobs and other events, 7 days. A job that goes on is written again with
//!   its new end (`end`, once a minute and when it is over); reading keeps the latest line, and
//!   lines from before there was an `end` load as they are.
//! - `power.jsonl`   — battery samples ([`PowerFrame`]), 8 days; only on a machine with a
//!   battery. Added later than the others: a store without it simply has no battery history,
//!   and the sys / event lines did not change.
//!
//! Only one process writes the sys / event files (an `flock` on `lock`); a second instance
//! reads and does not persist. `power.jsonl` has its own lock (`power.lock`) because the
//! light recorder (`--record-power`) writes it alone: whoever holds `power.lock` appends,
//! the other keeps its samples in memory and retries the lock, so nothing is written twice
//! and the recorder takes over when the app quits (and back). Appends are a line each;
//! trimming rewrites a file through a temp + rename.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::history::{DAY, POWER_SPAN, WEEK, event_t, merge_events};
use crate::model::{Event, PowerFrame, SysFrame};

pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local/state"));
    base.join("ashd-am")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

pub struct Store {
    dir: PathBuf,
    _lock: File,
}

pub const SYS10: &str = "sys-10s.jsonl";
pub const SYS5M: &str = "sys-5m.jsonl";
pub const EVENTS: &str = "events.jsonl";
pub const POWER: &str = "power.jsonl";

fn lock_file(dir: &Path, name: &str) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(name)).ok()?;
    // SAFETY: plain flock on a descriptor we own.
    let r = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (r == 0).then_some(lock)
}

/// The writer of `power.jsonl` (holds `power.lock`).
pub struct PowerStore {
    dir: PathBuf,
    _lock: File,
}

impl PowerStore {
    /// None while another process (app or recorder) writes the power samples.
    pub fn open(dir: &Path) -> Option<PowerStore> {
        Some(PowerStore { dir: dir.to_path_buf(), _lock: lock_file(dir, "power.lock")? })
    }

    pub fn append(&self, f: &PowerFrame) {
        append(&self.dir.join(POWER), f);
    }

    pub fn trim(&self, now: f64) {
        trim_file::<PowerFrame>(&self.dir.join(POWER), now - POWER_SPAN, |f| f.t);
    }
}

/// The power samples on disk (works without the lock).
pub fn load_power(dir: &Path) -> Vec<PowerFrame> {
    read_lines(&dir.join(POWER))
}

impl Store {
    /// The writer, or None when another instance holds the lock (or the dir is unusable).
    pub fn open(dir: &Path) -> Option<Store> {
        Some(Store { dir: dir.to_path_buf(), _lock: lock_file(dir, "lock")? })
    }

    pub fn append_sys10(&self, f: &SysFrame) {
        append(&self.dir.join(SYS10), f);
    }

    pub fn append_rollups(&self, fs: &[SysFrame]) {
        for f in fs {
            append(&self.dir.join(SYS5M), f);
        }
    }

    pub fn append_event(&self, e: &Event) {
        append(&self.dir.join(EVENTS), e);
    }

    /// Drop lines older than the retention of each file.
    pub fn trim(&self, now: f64) {
        trim_file::<SysFrame>(&self.dir.join(SYS10), now - DAY, |f| f.t);
        trim_file::<SysFrame>(&self.dir.join(SYS5M), now - WEEK, |f| f.t);
        trim_events(&self.dir.join(EVENTS), now - WEEK);
    }
}

/// Everything on disk: (10 s frames, rollups, events). Works without the lock.
pub fn load(dir: &Path) -> (Vec<SysFrame>, Vec<SysFrame>, Vec<Event>) {
    (read_lines(&dir.join(SYS10)), read_lines(&dir.join(SYS5M)), read_lines(&dir.join(EVENTS)))
}

fn append<T: Serialize>(path: &Path, v: &T) {
    let Ok(mut line) = serde_json::to_string(v) else { return };
    line.push('\n');
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

pub fn read_lines<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    let Ok(f) = File::open(path) else { return Vec::new() };
    BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect()
}

fn trim_file<T: DeserializeOwned + Serialize>(path: &Path, min_t: f64, t_of: impl Fn(&T) -> f64) {
    let all: Vec<T> = read_lines(path);
    let keep: Vec<&T> = all.iter().filter(|v| t_of(v) >= min_t).collect();
    if keep.len() == all.len() && path.exists() {
        return;
    }
    rewrite(path, &keep);
}

/// Old events go, and of the lines of one job only its latest end stays.
fn trim_events(path: &Path, min_t: f64) {
    let all: Vec<Event> = read_lines(path);
    let lines = all.len();
    let mut keep = merge_events(all);
    keep.retain(|e| event_t(e) >= min_t);
    if keep.len() < lines {
        rewrite(path, &keep.iter().collect::<Vec<_>>());
    }
}

fn rewrite<T: Serialize>(path: &Path, keep: &[&T]) {
    let tmp = path.with_extension("jsonl.tmp");
    let Ok(mut f) = File::create(&tmp) else { return };
    let mut ok = true;
    for v in keep {
        if let Ok(mut l) = serde_json::to_string(v) {
            l.push('\n');
            ok &= f.write_all(l.as_bytes()).is_ok();
        }
    }
    if ok {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EventKind;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ashd-am-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// Another test may be starting a program: until that has run `exec` it holds a copy of
    /// every open file, and with it the lock.
    fn soon(f: impl Fn() -> bool) -> bool {
        (0..100).any(|_| {
            let ok = f();
            if !ok {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            ok
        })
    }

    #[test]
    fn append_load_trim_and_lock() {
        let d = tmpdir("store");
        let s = Store::open(&d).expect("writer");
        assert!(Store::open(&d).is_none(), "second writer must be refused");
        for i in 0..10 {
            s.append_sys10(&SysFrame { t: i as f64 * 10_000.0, cpu: i as f32, ..Default::default() });
        }
        s.append_rollups(&[SysFrame { t: 5.0, ..Default::default() }]);
        s.append_event(&Event { t: 1.0, kind: EventKind::Warn, text: "x".into(), end: None });
        let (a, b, c) = load(&d);
        assert_eq!((a.len(), b.len(), c.len()), (10, 1, 1));
        assert_eq!(a[3].cpu, 3.0);
        s.trim(90_000.0 + 1.0);
        let (a, b, c) = load(&d);
        // keeps t >= 90001 - 86400 = 3601 → frames 1..9
        assert_eq!(a.len(), 9);
        assert_eq!((b.len(), c.len()), (1, 1));
        drop(s);
        assert!(soon(|| Store::open(&d).is_some()), "lock released on drop");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn old_store_without_power_still_loads() {
        let d = tmpdir("old");
        fs::create_dir_all(&d).unwrap();
        // a 10 s line as written before battery support (and before several optional fields)
        fs::write(d.join(SYS10), "{\"t\":1797500000.0,\"cpu\":12.5,\"mem\":7.25,\"net\":[{\"i\":\"enp5s0\",\"d\":0.1,\"u\":0.0,\"rx\":1.0,\"tx\":2.0}]}\n")
            .unwrap();
        fs::write(d.join(EVENTS), "{\"t\":1797500001.0,\"kind\":\"Info\",\"text\":\"resume from suspend\"}\n").unwrap();
        let (a, b, c) = load(&d);
        assert_eq!((a.len(), b.len(), c.len()), (1, 0, 1));
        assert_eq!(a[0].cpu, 12.5);
        assert_eq!(c[0].end, None, "events had no end then");
        assert!(load_power(&d).is_empty(), "no power.jsonl: no battery history, no error");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_job_is_one_line_after_a_trim() {
        let d = tmpdir("jobs");
        let s = Store::open(&d).expect("writer");
        let job = |end| Event { t: 100.0, kind: EventKind::Run, text: "cargo test".into(), end };
        for end in [100.0, 160.0, 200.0] {
            s.append_event(&job(Some(end)));
        }
        s.append_event(&Event { t: 50.0, ..job(None) });
        assert_eq!(load(&d).2.len(), 4);
        s.trim(WEEK + 150.0);
        assert_eq!(load(&d).2, vec![job(Some(200.0))]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn power_file_lock_and_minimal_lines() {
        let d = tmpdir("power");
        let p = PowerStore::open(&d).expect("power writer");
        assert!(PowerStore::open(&d).is_none(), "one power writer at a time");
        let s = Store::open(&d).expect("the sys lock is separate");
        p.append(&PowerFrame { t: 5.0, up: 1.0, level: 47.0, watts: Some(6.2), screen: Some(true), ..Default::default() });
        // a line with only the required fields (a desktop never writes one, a laptop may lack many)
        let mut f = OpenOptions::new().append(true).open(d.join(POWER)).unwrap();
        f.write_all(b"{\"t\":6.0,\"up\":2.0,\"sl\":0.0,\"l\":46.0,\"s\":\"d\"}\n").unwrap();
        let v = load_power(&d);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].watts, v[0].screen), (Some(6.2), Some(true)));
        assert_eq!((v[1].watts, v[1].status), (None, crate::model::BatStatus::Discharging));
        p.trim(POWER_SPAN + 5.5);
        assert_eq!(load_power(&d).len(), 1);
        drop(p);
        assert!(soon(|| PowerStore::open(&d).is_some()), "the recorder takes over when the app quits");
        drop(s);
        let _ = fs::remove_dir_all(&d);
    }
}
