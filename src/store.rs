//! On-disk history in `$XDG_STATE_HOME/ashd-am/` (default `~/.local/state/ashd-am/`):
//!
//! - `sys-10s.jsonl` — one [`SysFrame`] every 10 s, trimmed to the last 24 h
//! - `sys-5m.jsonl`  — 5-minute rollups of what aged out of the 10 s log, 7 days
//! - `events.jsonl`  — the event lane, 7 days
//!
//! Only one process writes (an `flock` on `lock`); a second instance reads and does not
//! persist. Appends are a line each; trimming rewrites a file through a temp + rename.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::history::{DAY, WEEK};
use crate::model::{Event, SysFrame};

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

impl Store {
    /// The writer, or None when another instance holds the lock (or the dir is unusable).
    pub fn open(dir: &Path) -> Option<Store> {
        fs::create_dir_all(dir).ok()?;
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock")).ok()?;
        // SAFETY: plain flock on a descriptor we own.
        let r = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if r != 0 {
            return None;
        }
        Some(Store { dir: dir.to_path_buf(), _lock: lock })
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
        trim_file::<Event>(&self.dir.join(EVENTS), now - WEEK, |e| e.t);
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

    #[test]
    fn append_load_trim_and_lock() {
        let d = tmpdir("store");
        let s = Store::open(&d).expect("writer");
        assert!(Store::open(&d).is_none(), "second writer must be refused");
        for i in 0..10 {
            s.append_sys10(&SysFrame { t: i as f64 * 10_000.0, cpu: i as f32, ..Default::default() });
        }
        s.append_rollups(&[SysFrame { t: 5.0, ..Default::default() }]);
        s.append_event(&Event { t: 1.0, kind: EventKind::Warn, text: "x".into() });
        let (a, b, c) = load(&d);
        assert_eq!((a.len(), b.len(), c.len()), (10, 1, 1));
        assert_eq!(a[3].cpu, 3.0);
        s.trim(90_000.0 + 1.0);
        let (a, b, c) = load(&d);
        // keeps t >= 90001 - 86400 = 3601 → frames 1..9
        assert_eq!(a.len(), 9);
        assert_eq!((b.len(), c.len()), (1, 1));
        drop(s);
        assert!(Store::open(&d).is_some(), "lock released on drop");
        let _ = fs::remove_dir_all(&d);
    }
}
