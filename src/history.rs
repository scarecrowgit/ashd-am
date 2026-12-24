//! The time machine: system totals and per-process samples, bounded in memory.
//!
//! - `sys`: one [`SysFrame`] every [`FINE_STEP`] for the last 24 h (frames loaded from the
//!   on-disk 10 s log at start-up sit in the same deque, just sparser).
//! - `rollup`: 5-minute averages for 7 days (what ages out of `sys`, see [`History::age_out`]).
//! - `fine` / `coarse`: per-process samples, 2 s for one hour and 10 s for 24 h. Each tier is
//!   keyframe + delta encoded (most processes are idle, so a delta frame is small).
//! - `metas`: who each [`Key`] is (pid, command, start time, lifetime).
//! - `events`: the event lane.
//! - `power_fine` / `power`: battery samples ([`PowerFrame`]), every 2 s for the last hour
//!   and every 10 s (30 s from `--record-power`) for [`POWER_SPAN`]; empty without a battery.
//!
//! Pure memory: no I/O here (see `store.rs`), no locking (the sampler wraps it in a RwLock).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::model::{Event, Key, Kind, PowerFrame, ProcRow, SysFrame};

pub const FINE_STEP: f64 = 2.0;
pub const COARSE_STEP: f64 = 10.0;
pub const ROLLUP_STEP: f64 = 300.0;
pub const FINE_SPAN: f64 = 3600.0;
pub const DAY: f64 = 86400.0;
pub const WEEK: f64 = 7.0 * DAY;
/// Power samples are kept a day longer than a week, so "the last 7 days" are whole days.
pub const POWER_SPAN: f64 = 8.0 * DAY;
/// Keyframe every this many frames.
const GROUP_LEN: usize = 30;
/// Hard cap on remembered process instances (short-lived builds can spawn thousands).
const MAX_METAS: usize = 40_000;
const MAX_CMD: usize = 600;

/// One process in one history frame. Quantised to keep deltas small and frames compact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PEnt {
    pub key: Key,
    /// ‰ of one core (cpu% × 10).
    pub cpu: u16,
    pub state: u8,
    pub nice: i8,
    pub thr: u16,
    pub rss_kb: u32,
    /// Cumulative cpu time, centiseconds.
    pub time_cs: u32,
    pub rd_kb: u32,
    pub wr_kb: u32,
    /// Read + write, KB/s.
    pub io_kbs: u32,
    /// The read half of it.
    pub rd_kbs: u32,
    /// GPU ‰.
    pub gpu: u16,
    /// iowait ‰.
    pub iowait: u16,
}

impl PEnt {
    pub fn from_row(r: &ProcRow) -> PEnt {
        PEnt {
            key: r.key,
            cpu: (r.cpu * 10.0).round().clamp(0.0, u16::MAX as f32) as u16,
            state: r.state as u8,
            nice: r.nice.clamp(-128, 127) as i8,
            thr: r.threads.min(u16::MAX as u32) as u16,
            rss_kb: r.rss_kb.min(u32::MAX as u64) as u32,
            time_cs: (r.time_s * 100.0).clamp(0.0, u32::MAX as f64) as u32,
            rd_kb: (r.rd_bytes / 1024).min(u32::MAX as u64) as u32,
            wr_kb: (r.wr_bytes / 1024).min(u32::MAX as u64) as u32,
            io_kbs: (r.io_rate * 1024.0).round().clamp(0.0, u32::MAX as f32) as u32,
            rd_kbs: (r.rd_rate * 1024.0).round().clamp(0.0, u32::MAX as f32) as u32,
            gpu: (r.gpu * 10.0).round().clamp(0.0, u16::MAX as f32) as u16,
            iowait: (r.iowait * 10.0).round().clamp(0.0, u16::MAX as f32) as u16,
        }
    }
}

/// Who a key is.
#[derive(Clone, Debug)]
pub struct ProcMeta {
    pub key: Key,
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub kind: Kind,
    pub user: Arc<str>,
    pub name: Arc<str>,
    pub cmd: Arc<str>,
    pub prio: i32,
    pub start_t: f64,
    /// First and last history frame it was seen in.
    pub first_t: f64,
    pub last_t: f64,
    pub alive: bool,
    pub virt_kb: u64,
    pub shr_kb: u64,
}

impl ProcMeta {
    pub fn from_row(r: &ProcRow, t: f64) -> ProcMeta {
        let cmd: Arc<str> = if r.cmd.len() > MAX_CMD {
            let mut end = MAX_CMD;
            while !r.cmd.is_char_boundary(end) {
                end -= 1;
            }
            Arc::from(&r.cmd[..end])
        } else {
            r.cmd.clone()
        };
        ProcMeta {
            key: r.key,
            pid: r.pid,
            ppid: r.ppid,
            uid: r.uid,
            kind: r.kind,
            user: r.user.clone(),
            name: r.name.clone(),
            cmd,
            prio: r.prio,
            start_t: r.start_t,
            first_t: t,
            last_t: t,
            alive: true,
            virt_kb: r.virt_kb,
            shr_kb: r.shr_kb,
        }
    }

    /// A table row from this meta and one history sample.
    pub fn row(&self, e: &PEnt) -> ProcRow {
        ProcRow {
            key: self.key,
            pid: self.pid,
            ppid: self.ppid,
            kind: self.kind,
            uid: self.uid,
            user: self.user.clone(),
            name: self.name.clone(),
            cmd: self.cmd.clone(),
            state: e.state as char,
            prio: if self.prio < 0 { self.prio } else { 20 + e.nice as i32 },
            nice: e.nice as i32,
            threads: e.thr as u32,
            cpu: e.cpu as f32 / 10.0,
            rss_kb: e.rss_kb as u64,
            virt_kb: self.virt_kb.max(e.rss_kb as u64),
            shr_kb: self.shr_kb.min(e.rss_kb as u64),
            time_s: e.time_cs as f64 / 100.0,
            start_t: self.start_t,
            rd_bytes: e.rd_kb as u64 * 1024,
            wr_bytes: e.wr_kb as u64 * 1024,
            io_rate: e.io_kbs as f32 / 1024.0,
            rd_rate: e.rd_kbs as f32 / 1024.0,
            wr_rate: e.io_kbs.saturating_sub(e.rd_kbs) as f32 / 1024.0,
            iowait: e.iowait as f32 / 10.0,
            gpu: e.gpu as f32 / 10.0,
            ioprio: None,
        }
    }
}

struct Frame {
    t: f64,
    changed: Vec<PEnt>,
    gone: Vec<Key>,
}

/// frames[0] is a keyframe (everything alive, `gone` empty); the rest are deltas.
struct Group {
    frames: Vec<Frame>,
}

/// Per-process samples at one resolution, keyframe + delta encoded.
pub struct ProcTier {
    pub step: f64,
    pub span: f64,
    groups: VecDeque<Group>,
    last: HashMap<Key, PEnt>,
}

impl ProcTier {
    pub fn new(step: f64, span: f64) -> Self {
        ProcTier { step, span, groups: VecDeque::new(), last: HashMap::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn first_t(&self) -> Option<f64> {
        self.groups.front().and_then(|g| g.frames.first()).map(|f| f.t)
    }

    /// Entries stored (a rough memory measure).
    #[cfg(test)]
    pub fn stored_entries(&self) -> usize {
        self.groups.iter().flat_map(|g| g.frames.iter()).map(|f| f.changed.len() + f.gone.len()).sum()
    }

    pub fn push(&mut self, t: f64, ents: &[PEnt]) {
        let new_group = self.groups.back().is_none_or(|g| g.frames.len() >= GROUP_LEN);
        let frame = if new_group {
            let mut all = ents.to_vec();
            all.sort_by_key(|e| e.key);
            Frame { t, changed: all, gone: Vec::new() }
        } else {
            let mut changed = Vec::new();
            for e in ents {
                if self.last.get(&e.key) != Some(e) {
                    changed.push(*e);
                }
            }
            let alive: std::collections::HashSet<Key> = ents.iter().map(|e| e.key).collect();
            let mut gone: Vec<Key> = self.last.keys().filter(|k| !alive.contains(k)).copied().collect();
            gone.sort_unstable();
            Frame { t, changed, gone }
        };
        self.last.clear();
        self.last.extend(ents.iter().map(|e| (e.key, *e)));
        if new_group {
            self.groups.push_back(Group { frames: vec![frame] });
        } else if let Some(g) = self.groups.back_mut() {
            g.frames.push(frame);
        }
        // Drop whole groups that are entirely older than the span.
        let min_t = t - self.span;
        while self.groups.len() > 1 && self.groups[1].frames[0].t <= min_t {
            self.groups.pop_front();
        }
    }

    /// The state at the last frame at or before `t` (within two steps), with that frame's time.
    pub fn state_at(&self, t: f64) -> Option<(f64, HashMap<Key, PEnt>)> {
        let first = self.first_t()?;
        if t < first - self.step {
            return None;
        }
        // last group whose keyframe is <= t
        let gi = self.groups.iter().rposition(|g| g.frames[0].t <= t).unwrap_or(0);
        let g = &self.groups[gi];
        let mut state: HashMap<Key, PEnt> = HashMap::new();
        let mut at = g.frames[0].t;
        for (i, f) in g.frames.iter().enumerate() {
            if i > 0 && f.t > t {
                break;
            }
            apply(&mut state, f);
            at = f.t;
        }
        Some((at, state))
    }

    /// Calls `f(frame_t, state)` for every frame with `t0 <= frame_t <= t1`, in order.
    pub fn for_each(&self, t0: f64, t1: f64, mut f: impl FnMut(f64, &HashMap<Key, PEnt>)) {
        let start = self.groups.iter().rposition(|g| g.frames[0].t <= t0).unwrap_or(0);
        let mut state: HashMap<Key, PEnt> = HashMap::new();
        for g in self.groups.iter().skip(start) {
            if g.frames[0].t > t1 {
                break;
            }
            state.clear();
            for fr in &g.frames {
                if fr.t > t1 {
                    return;
                }
                apply(&mut state, fr);
                if fr.t >= t0 {
                    f(fr.t, &state);
                }
            }
        }
    }
}

fn apply(state: &mut HashMap<Key, PEnt>, f: &Frame) {
    for k in &f.gone {
        state.remove(k);
    }
    for e in &f.changed {
        state.insert(e.key, *e);
    }
}

/// A chart window: `n` buckets of `step` seconds, the last one ending at `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub n: usize,
    pub step: f64,
    pub end: f64,
}

impl Window {
    /// Aligned to the step so the buckets do not shimmer as time passes.
    pub fn ending(now: f64, n: usize, step: f64) -> Window {
        Window { n, step, end: (now / step).ceil() * step }
    }
    pub fn span(&self) -> f64 {
        self.n as f64 * self.step
    }
    pub fn start(&self) -> f64 {
        self.end - self.span()
    }
    /// The time bucket `i` stands for (its end).
    pub fn t_of(&self, i: usize) -> f64 {
        self.end - (self.n.saturating_sub(1) - i.min(self.n.saturating_sub(1))) as f64 * self.step
    }
    /// Bucket of time `t`, if inside.
    pub fn index(&self, t: f64) -> Option<usize> {
        if t > self.end + 1e-6 || t <= self.start() {
            return None;
        }
        let from_end = ((self.end - t) / self.step).floor() as usize;
        Some(self.n - 1 - from_end.min(self.n - 1))
    }
    /// Nearest bucket, clamped.
    pub fn clamp_index(&self, t: f64) -> usize {
        let from_end = ((self.end - t) / self.step).round().max(0.0) as usize;
        self.n - 1 - from_end.min(self.n - 1)
    }
}

/// Bucketed system series for the charts and meters. Buckets without data are NaN.
#[derive(Clone, Debug, Default)]
pub struct SysSeries {
    pub cpu: Vec<f32>,
    pub mem: Vec<f32>,
    pub gpu: Vec<f32>,
    pub disk: Vec<f32>,
    pub cores: Vec<Vec<f32>>,
    /// iface → (down, up), MB/s
    pub net: Vec<(String, Vec<f32>, Vec<f32>)>,
}

impl SysSeries {
    pub fn net_of(&self, iface: &str) -> Option<(&[f32], &[f32])> {
        self.net.iter().find(|n| n.0 == iface).map(|n| (n.1.as_slice(), n.2.as_slice()))
    }
}

/// Bucketed series of one process.
#[derive(Clone, Debug, Default)]
pub struct ProcSeries {
    /// % of one core
    pub cpu: Vec<f32>,
    /// GiB
    pub mem: Vec<f32>,
    /// MB/s
    pub disk: Vec<f32>,
    /// %
    pub gpu: Vec<f32>,
}

#[derive(Default)]
struct Acc {
    sum: Vec<f32>,
    n: Vec<u32>,
}

impl Acc {
    fn new(n: usize) -> Self {
        Acc { sum: vec![0.0; n], n: vec![0; n] }
    }
    fn add(&mut self, i: usize, v: f32) {
        if v.is_finite() {
            self.sum[i] += v;
            self.n[i] += 1;
        }
    }
    fn done(self) -> Vec<f32> {
        self.sum.iter().zip(&self.n).map(|(s, n)| if *n > 0 { s / *n as f32 } else { f32::NAN }).collect()
    }
}

pub struct History {
    pub sys: VecDeque<SysFrame>,
    pub rollup: VecDeque<SysFrame>,
    pub fine: ProcTier,
    pub coarse: ProcTier,
    pub metas: HashMap<Key, ProcMeta>,
    pub events: VecDeque<Event>,
    /// Kept contiguous (see [`History::power`]).
    power_fine: VecDeque<PowerFrame>,
    power: VecDeque<PowerFrame>,
    /// Bumped on every change (views cache on it).
    pub version: u64,
    /// Everything before this is already in `rollup` (so it is never rolled up twice).
    pub rolled_until: f64,
    roll_acc: Vec<SysFrame>,
    roll_bucket: Option<i64>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        History {
            sys: VecDeque::new(),
            rollup: VecDeque::new(),
            fine: ProcTier::new(FINE_STEP, FINE_SPAN),
            coarse: ProcTier::new(COARSE_STEP, DAY),
            metas: HashMap::new(),
            events: VecDeque::new(),
            power_fine: VecDeque::new(),
            power: VecDeque::new(),
            version: 0,
            rolled_until: f64::NEG_INFINITY,
            roll_acc: Vec::new(),
            roll_bucket: None,
        }
    }

    /// Seed from disk: 10 s frames of the last day, 5 min rollups, events.
    pub fn load(&mut self, mut sys10: Vec<SysFrame>, mut roll: Vec<SysFrame>, events: Vec<Event>, now: f64) {
        roll.sort_by(|a, b| a.t.total_cmp(&b.t));
        roll.retain(|f| f.t >= now - WEEK);
        self.rolled_until = roll.last().map(|f| f.t + ROLLUP_STEP).unwrap_or(f64::NEG_INFINITY);
        self.rollup = roll.into();
        sys10.sort_by(|a, b| a.t.total_cmp(&b.t));
        let newest = self.sys.front().map(|f| f.t).unwrap_or(f64::INFINITY);
        let mut old: VecDeque<SysFrame> = sys10.into_iter().filter(|f| f.t < newest).collect();
        old.extend(self.sys.drain(..));
        self.sys = old;
        let mut ev = events;
        ev.retain(|e| e.t >= now - WEEK);
        ev.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.events = ev.into();
        self.version += 1;
    }

    /// Seed the power samples from disk (sorted; older than [`POWER_SPAN`] dropped).
    pub fn load_power(&mut self, mut frames: Vec<PowerFrame>, now: f64) {
        frames.retain(|f| f.t >= now - POWER_SPAN && f.t.is_finite());
        frames.sort_by(|a, b| a.t.total_cmp(&b.t));
        let newest = self.power.front().map(|f| f.t).unwrap_or(f64::INFINITY);
        let mut old: VecDeque<PowerFrame> = frames.into_iter().filter(|f| f.t < newest).collect();
        old.extend(self.power.drain(..));
        self.power = old;
        self.power.make_contiguous();
        self.version += 1;
    }

    /// A power sample: always into the 2 s tier, and into the long one when `coarse`.
    pub fn push_power(&mut self, f: PowerFrame, coarse: bool) {
        if coarse {
            self.power.push_back(f.clone());
            self.power.make_contiguous();
        }
        self.power_fine.push_back(f);
        self.power_fine.make_contiguous();
        self.version += 1;
    }

    /// The long power tier (10 s / 30 s samples, 8 days), oldest first.
    pub fn power(&self) -> &[PowerFrame] {
        self.power.as_slices().0
    }

    /// The 2 s power tier (the last hour).
    pub fn power_fine(&self) -> &[PowerFrame] {
        self.power_fine.as_slices().0
    }

    /// The mean draw on battery over the `span` seconds before `t`: from the fine tier when it
    /// reaches that far back, else from the long one.
    pub fn avg_draw(&self, t: f64, span: f64) -> Option<f32> {
        let fine = self.power_fine();
        let covers = fine.first().is_some_and(|f| f.t <= t - span) || self.power().is_empty() || span < 60.0;
        let of = |frames| crate::power::avg_draw(frames, t, span);
        of(if covers { fine } else { self.power() }).or_else(|| of(self.power()))
    }

    /// The tier that covers a chart window best.
    pub fn power_for(&self, w: &Window) -> &[PowerFrame] {
        let fine = self.power_fine();
        if w.span() <= FINE_SPAN + 1.0 && fine.first().is_some_and(|f| f.t <= w.start() + w.step) { fine } else { self.power() }
    }

    /// The power sample nearest `t` (within 90 s), fine tier first.
    pub fn power_at(&self, t: f64) -> Option<&PowerFrame> {
        let near = |v: &[PowerFrame]| -> Option<usize> {
            let i = v.partition_point(|f| f.t < t);
            [i.checked_sub(1), (i < v.len()).then_some(i)].into_iter().flatten().min_by(|a, b| (v[*a].t - t).abs().total_cmp(&(v[*b].t - t).abs()))
        };
        let a = near(self.power_fine()).map(|i| &self.power_fine()[i]);
        let b = near(self.power()).map(|i| &self.power()[i]);
        let best = match (a, b) {
            (Some(a), Some(b)) => Some(if (a.t - t).abs() <= (b.t - t).abs() { a } else { b }),
            (a, b) => a.or(b),
        }?;
        ((best.t - t).abs() <= 90.0).then_some(best)
    }

    pub fn push_sys(&mut self, f: SysFrame) {
        self.sys.push_back(f);
        self.version += 1;
    }

    pub fn push_event(&mut self, e: Event) {
        let at = self.events.iter().rposition(|x| x.t <= e.t).map(|i| i + 1).unwrap_or(0);
        self.events.insert(at, e);
        self.version += 1;
    }

    /// Record processes in a tier and refresh their metas.
    pub fn push_procs(&mut self, coarse: bool, t: f64, rows: &[ProcRow]) {
        let ents: Vec<PEnt> = rows.iter().filter(|r| r.kind != Kind::Thread).map(PEnt::from_row).collect();
        for r in rows.iter().filter(|r| r.kind != Kind::Thread) {
            let m = self.metas.entry(r.key).or_insert_with(|| ProcMeta::from_row(r, t));
            m.last_t = m.last_t.max(t);
            m.first_t = m.first_t.min(t);
            m.alive = true;
            m.virt_kb = r.virt_kb;
            m.shr_kb = r.shr_kb;
            m.ppid = r.ppid;
        }
        if coarse {
            self.coarse.push(t, &ents);
        } else {
            // processes that vanished since the previous fine frame
            let alive: std::collections::HashSet<Key> = ents.iter().map(|e| e.key).collect();
            for m in self.metas.values_mut() {
                if m.alive && !alive.contains(&m.key) && m.last_t < t {
                    m.alive = false;
                }
            }
            self.fine.push(t, &ents);
        }
        self.version += 1;
    }

    /// Drop what is older than the tiers keep; returns new 5-minute rollups (caller persists).
    pub fn age_out(&mut self, now: f64) -> Vec<SysFrame> {
        let mut rolled = Vec::new();
        while self.sys.front().is_some_and(|f| f.t < now - DAY) {
            let f = self.sys.pop_front().unwrap();
            if f.t < self.rolled_until {
                continue;
            }
            let b = (f.t / ROLLUP_STEP).floor() as i64;
            if self.roll_bucket.is_some_and(|cur| cur != b) {
                rolled.extend(self.flush_roll());
            }
            self.roll_bucket = Some(b);
            self.roll_acc.push(f);
        }
        // a bucket is complete once the oldest kept frame is past its end
        if let (Some(b), Some(front)) = (self.roll_bucket, self.sys.front())
            && front.t >= (b + 1) as f64 * ROLLUP_STEP
        {
            rolled.extend(self.flush_roll());
        }
        while self.rollup.front().is_some_and(|f| f.t < now - WEEK) {
            self.rollup.pop_front();
        }
        while self.events.front().is_some_and(|e| e.t < now - WEEK) {
            self.events.pop_front();
        }
        let mut trimmed = false;
        while self.power_fine.front().is_some_and(|f| f.t < now - FINE_SPAN) {
            self.power_fine.pop_front();
            trimmed = true;
        }
        while self.power.front().is_some_and(|f| f.t < now - POWER_SPAN) {
            self.power.pop_front();
            trimmed = true;
        }
        if trimmed {
            self.power_fine.make_contiguous();
            self.power.make_contiguous();
        }
        // metas nobody can see any more
        let horizon = self.coarse.first_t().unwrap_or(now - DAY).min(self.fine.first_t().unwrap_or(now));
        self.metas.retain(|_, m| m.alive || m.last_t >= horizon);
        if self.metas.len() > MAX_METAS {
            let mut dead: Vec<(f64, Key)> = self.metas.values().filter(|m| !m.alive).map(|m| (m.last_t, m.key)).collect();
            dead.sort_by(|a, b| a.0.total_cmp(&b.0));
            let excess = self.metas.len() - MAX_METAS;
            for (_, k) in dead.into_iter().take(excess) {
                self.metas.remove(&k);
            }
        }
        if !rolled.is_empty() {
            self.version += 1;
        }
        rolled
    }

    fn flush_roll(&mut self) -> Option<SysFrame> {
        let b = self.roll_bucket.take()?;
        if self.roll_acc.is_empty() {
            return None;
        }
        let f = SysFrame::average(&self.roll_acc, b as f64 * ROLLUP_STEP);
        self.roll_acc.clear();
        self.rolled_until = (b + 1) as f64 * ROLLUP_STEP;
        self.rollup.push_back(f.clone());
        Some(f)
    }

    /// The system frame nearest to `t` (fine first, then rollups).
    pub fn sys_at(&self, t: f64) -> Option<&SysFrame> {
        let pick = |d: &VecDeque<SysFrame>| -> Option<usize> {
            if d.is_empty() {
                return None;
            }
            let i = d.partition_point(|f| f.t < t);
            let cands = [i.checked_sub(1), (i < d.len()).then_some(i)];
            cands.into_iter().flatten().min_by(|a, b| (d[*a].t - t).abs().total_cmp(&(d[*b].t - t).abs()))
        };
        let a = pick(&self.sys).map(|i| &self.sys[i]);
        let b = pick(&self.rollup).map(|i| &self.rollup[i]);
        match (a, b) {
            (Some(a), Some(b)) => Some(if (a.t - t).abs() <= (b.t - t).abs() { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    /// Which per-process tier covers `t` best.
    fn tier_for(&self, t: f64) -> &ProcTier {
        match self.fine.first_t() {
            Some(f) if t >= f - FINE_STEP => &self.fine,
            _ => &self.coarse,
        }
    }

    /// The process table at time `t` (None when no process data reaches that far back).
    pub fn rows_at(&self, t: f64) -> Option<(f64, Vec<ProcRow>)> {
        let tier = self.tier_for(t);
        let (at, state) = tier.state_at(t)?;
        if (at - t).abs() > tier.step * 3.0 && t < at {
            return None;
        }
        let mut rows: Vec<ProcRow> = state.values().filter_map(|e| self.metas.get(&e.key).map(|m| m.row(e))).collect();
        rows.sort_by_key(|r| r.pid);
        Some((at, rows))
    }

    /// Bucketed system series over a window.
    pub fn sys_series(&self, w: &Window) -> SysSeries {
        let n = w.n;
        let (mut cpu, mut mem, mut gpu, mut disk) = (Acc::new(n), Acc::new(n), Acc::new(n), Acc::new(n));
        let mut cores: Vec<Acc> = Vec::new();
        let mut net: Vec<(String, Acc, Acc)> = Vec::new();
        let t0 = w.start();
        let mut visit = |f: &SysFrame| {
            let Some(i) = w.index(f.t) else { return };
            cpu.add(i, f.cpu);
            mem.add(i, f.mem);
            if let Some(g) = &f.gpu {
                gpu.add(i, g.util);
            }
            disk.add(i, f.dr + f.dw);
            if cores.len() < f.cores.len() {
                cores.resize_with(f.cores.len(), || Acc::new(n));
            }
            for (c, v) in f.cores.iter().enumerate() {
                cores[c].add(i, *v);
            }
            for p in &f.net {
                let ix = match net.iter().position(|x| x.0 == p.iface) {
                    Some(ix) => ix,
                    None => {
                        net.push((p.iface.clone(), Acc::new(n), Acc::new(n)));
                        net.len() - 1
                    }
                };
                net[ix].1.add(i, p.down);
                net[ix].2.add(i, p.up);
            }
        };
        if w.step >= ROLLUP_STEP {
            let start = self.rollup.partition_point(|f| f.t <= t0);
            self.rollup.range(start..).for_each(&mut visit);
        }
        let start = self.sys.partition_point(|f| f.t <= t0);
        self.sys.range(start..).for_each(&mut visit);
        SysSeries {
            cpu: cpu.done(),
            mem: mem.done(),
            gpu: gpu.done(),
            disk: disk.done(),
            cores: cores.into_iter().map(Acc::done).collect(),
            net: net.into_iter().map(|(k, d, u)| (k, d.done(), u.done())).collect(),
        }
    }

    /// Bucketed series of a few processes over a window (one pass over the tier).
    pub fn proc_series(&self, w: &Window, keys: &[Key]) -> HashMap<Key, ProcSeries> {
        let n = w.n;
        let tier = if w.span() <= FINE_SPAN + 1.0 || self.coarse.is_empty() { &self.fine } else { &self.coarse };
        let mut acc: HashMap<Key, [Acc; 4]> = keys.iter().map(|k| (*k, [Acc::new(n), Acc::new(n), Acc::new(n), Acc::new(n)])).collect();
        tier.for_each(w.start(), w.end, |t, state| {
            let Some(i) = w.index(t) else { return };
            for (k, a) in acc.iter_mut() {
                if let Some(e) = state.get(k) {
                    a[0].add(i, e.cpu as f32 / 10.0);
                    a[1].add(i, e.rss_kb as f32 / 1_048_576.0);
                    a[2].add(i, e.io_kbs as f32 / 1024.0);
                    a[3].add(i, e.gpu as f32 / 10.0);
                }
            }
        });
        acc.into_iter().map(|(k, [c, m, d, g])| (k, ProcSeries { cpu: c.done(), mem: m.done(), disk: d.done(), gpu: g.done() })).collect()
    }

    pub fn events_in(&self, w: &Window) -> Vec<Event> {
        self.events.iter().filter(|e| e.t > w.start() && e.t <= w.end + 1.0).cloned().collect()
    }

    /// Oldest moment anything is known about.
    pub fn oldest(&self) -> Option<f64> {
        let a = self.rollup.front().map(|f| f.t);
        let b = self.sys.front().map(|f| f.t);
        match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(key: Key, cpu: u16, rss: u32) -> PEnt {
        PEnt { key, cpu, rss_kb: rss, state: b'S', ..Default::default() }
    }

    #[test]
    fn tier_reconstructs_any_frame() {
        let mut t = ProcTier::new(2.0, 3600.0);
        // 100 frames: key 1 always, key 2 from frame 10 to 49, key 3 changes cpu every frame
        for i in 0..100u32 {
            let mut v = vec![ent(1, 0, 1000), ent(3, (i % 7) as u16, 50)];
            if (10..50).contains(&i) {
                v.push(ent(2, 5, 200));
            }
            t.push(i as f64 * 2.0, &v);
        }
        for i in [0u32, 1, 9, 10, 29, 30, 31, 49, 50, 77, 99] {
            let (at, s) = t.state_at(i as f64 * 2.0 + 0.5).unwrap();
            assert_eq!(at, i as f64 * 2.0);
            assert_eq!(s.get(&3).unwrap().cpu, (i % 7) as u16, "frame {i}");
            assert_eq!(s.contains_key(&2), (10..50).contains(&i), "frame {i}");
            assert_eq!(s.get(&1).unwrap().rss_kb, 1000);
        }
        assert!(t.state_at(-100.0).is_none());
        // deltas are small: key 1 never changes after its keyframes
        assert!(t.stored_entries() < 100 * 3);
    }

    #[test]
    fn tier_drops_old_groups() {
        let mut t = ProcTier::new(2.0, 100.0);
        for i in 0..1000 {
            t.push(i as f64 * 2.0, &[ent(1, 1, 1)]);
        }
        let first = t.first_t().unwrap();
        assert!(first >= 1998.0 - 100.0 - 2.0 * GROUP_LEN as f64, "first {first}");
        assert!(first <= 1998.0 - 100.0);
        assert!(t.state_at(1998.0 - 100.0).is_some());
    }

    #[test]
    fn for_each_visits_range_in_order() {
        let mut t = ProcTier::new(1.0, 1000.0);
        for i in 0..90 {
            t.push(i as f64, &[ent(1, i as u16, 1)]);
        }
        let mut seen = Vec::new();
        t.for_each(40.0, 70.0, |ft, s| seen.push((ft, s[&1].cpu)));
        assert_eq!(seen.len(), 31);
        assert!(seen.iter().all(|(ft, c)| *ft as u16 == *c));
    }

    #[test]
    fn window_indexing() {
        let w = Window::ending(1003.0, 60, 5.0);
        assert_eq!(w.end, 1005.0);
        assert_eq!(w.index(1005.0), Some(59));
        assert_eq!(w.index(1001.0), Some(59));
        assert_eq!(w.index(1000.0), Some(58));
        assert_eq!(w.index(w.start()), None);
        assert_eq!(w.index(w.start() + 0.1), Some(0));
        assert_eq!(w.t_of(59), 1005.0);
        assert_eq!(w.t_of(0), 1005.0 - 59.0 * 5.0);
        assert_eq!(w.clamp_index(0.0), 0);
        assert_eq!(w.clamp_index(1e9), 59);
    }

    fn frame(t: f64, cpu: f32) -> SysFrame {
        SysFrame { t, cpu, mem: 1.0, ..Default::default() }
    }

    #[test]
    fn age_out_rolls_up_once() {
        let mut h = History::new();
        let now = 10.0 * DAY;
        // 25 hours of 10 s frames
        let mut t = now - 25.0 * 3600.0;
        while t <= now {
            h.push_sys(frame(t, 50.0));
            t += 10.0;
        }
        let rolled = h.age_out(now);
        // ~1 h of frames aged out → ~12 rollups of 5 min
        assert!((11..=13).contains(&rolled.len()), "{}", rolled.len());
        assert!(rolled.iter().all(|f| (f.cpu - 50.0).abs() < 1e-3));
        assert!(h.sys.front().unwrap().t >= now - DAY);
        // loading the same frames again must not roll them up twice
        let until = h.rolled_until;
        let again = h.age_out(now);
        assert!(again.is_empty());
        assert_eq!(h.rolled_until, until);
    }

    #[test]
    fn series_bucket_averages() {
        let mut h = History::new();
        for i in 0..100 {
            h.push_sys(frame(i as f64, if i < 50 { 10.0 } else { 30.0 }));
        }
        let w = Window { n: 10, step: 10.0, end: 100.0 };
        let s = h.sys_series(&w);
        assert_eq!(s.cpu.len(), 10);
        // bucket 0 covers (0, 10]
        assert_eq!(s.cpu[0], 10.0);
        assert_eq!(s.cpu[9], 30.0);
        let w2 = Window { n: 10, step: 10.0, end: 300.0 };
        assert!(h.sys_series(&w2).cpu.iter().all(|v| v.is_nan()));
    }

    fn row(key: Key, pid: u32, cpu: f32) -> ProcRow {
        ProcRow {
            key,
            pid,
            ppid: 1,
            kind: Kind::Proc,
            uid: 1000,
            user: "u".into(),
            name: format!("p{pid}").into(),
            cmd: format!("/bin/p{pid} --x").into(),
            state: 'S',
            prio: 20,
            nice: 0,
            threads: 1,
            cpu,
            rss_kb: 2048,
            virt_kb: 10_000,
            shr_kb: 100,
            time_s: 1.5,
            start_t: 0.0,
            rd_bytes: 0,
            wr_bytes: 0,
            io_rate: 0.0,
            rd_rate: 0.0,
            wr_rate: 0.0,
            iowait: 0.0,
            gpu: 0.0,
            ioprio: None,
        }
    }

    #[test]
    fn rows_at_and_proc_series() {
        let mut h = History::new();
        for i in 0..30 {
            let t = 1000.0 + i as f64 * 2.0;
            let mut rows = vec![row(1, 100, 12.5)];
            if i >= 10 {
                rows.push(row(2, 200, 50.0));
            }
            h.push_procs(false, t, &rows);
        }
        let (at, rows) = h.rows_at(1010.5).unwrap();
        assert_eq!(at, 1010.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cpu, 12.5);
        assert_eq!(&*rows[0].cmd, "/bin/p100 --x");
        let (_, rows) = h.rows_at(1050.0).unwrap();
        assert_eq!(rows.len(), 2);
        let w = Window { n: 6, step: 10.0, end: 1060.0 };
        let s = h.proc_series(&w, &[1, 2]);
        assert_eq!(s[&1].cpu.iter().filter(|v| v.is_finite()).count(), 6);
        assert!(s[&2].cpu[0].is_nan());
        assert_eq!(s[&2].cpu[5], 50.0);
        assert!((s[&1].mem[3] - 2048.0 / 1_048_576.0).abs() < 1e-6);
    }

    #[test]
    fn metas_track_lifetime() {
        let mut h = History::new();
        h.push_procs(false, 0.0, &[row(1, 10, 0.0), row(2, 20, 0.0)]);
        h.push_procs(false, 2.0, &[row(1, 10, 0.0)]);
        assert!(h.metas[&1].alive);
        assert!(!h.metas[&2].alive);
        assert_eq!(h.metas[&2].last_t, 0.0);
    }

    #[test]
    fn sys_at_prefers_nearest() {
        let mut h = History::new();
        h.rollup.push_back(frame(0.0, 1.0));
        h.push_sys(frame(1000.0, 2.0));
        h.push_sys(frame(1002.0, 3.0));
        assert_eq!(h.sys_at(1001.9).unwrap().cpu, 3.0);
        assert_eq!(h.sys_at(10.0).unwrap().cpu, 1.0);
        assert_eq!(h.oldest(), Some(0.0));
    }

    #[test]
    fn events_sorted_and_windowed() {
        let mut h = History::new();
        h.push_event(Event { t: 50.0, kind: crate::model::EventKind::Run, text: "b".into() });
        h.push_event(Event { t: 10.0, kind: crate::model::EventKind::Info, text: "a".into() });
        assert_eq!(h.events[0].text, "a");
        let w = Window { n: 4, step: 10.0, end: 60.0 };
        assert_eq!(h.events_in(&w).len(), 1);
    }

    fn pf(t: f64) -> PowerFrame {
        PowerFrame { t, up: t, level: 50.0, ..Default::default() }
    }

    #[test]
    fn power_tiers() {
        let mut h = History::new();
        let now = 20.0 * DAY;
        h.load_power(vec![pf(now - 9.0 * DAY), pf(now - 100.0), pf(now - 200.0)], now);
        assert_eq!(h.power().len(), 2, "older than 8 days dropped");
        assert!(h.power()[0].t < h.power()[1].t, "sorted");
        for i in 0..2000 {
            h.push_power(pf(now + i as f64 * 2.0), i % 5 == 0);
        }
        let end = now + 3998.0;
        h.age_out(end);
        assert!(h.power_fine().first().unwrap().t >= end - FINE_SPAN);
        assert_eq!(h.power().len(), 2 + 400);
        assert_eq!(h.power_at(now + 101.0).unwrap().t, now + 100.0);
        assert!(h.power_at(now - 5000.0).is_none(), "nothing within 90 s");
        let w5 = Window::ending(end, 60, 5.0);
        assert_eq!(h.power_for(&w5).len(), h.power_fine().len());
        let w24 = Window::ending(end, 144, 600.0);
        assert_eq!(h.power_for(&w24).len(), h.power().len());
    }
}
