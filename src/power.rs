//! Battery accounting over power samples ([`PowerFrame`]): where the time went (screen on,
//! awake with the screen off, asleep, on battery, on the charger), what it cost (Wh and % of
//! the pack spent on battery, drain while asleep) and what went back in (charged Wh,
//! charge sessions). Pure; every figure is tested on synthetic sample streams.
//!
//! Between two consecutive samples `a` → `b` (a [`Span`]):
//! - the boot clock (`up`, CLOCK_BOOTTIME) gives the true elapsed time even when the wall
//!   clock jumps; `slept` (BOOTTIME − MONOTONIC) gives exactly how much of it was suspend;
//! - a reboot in between (`up` or `slept` went down), wall time going backwards, or more than
//!   [`MAX_AWAKE_GAP`] awake without a sample (nothing was recording) make the span
//!   *no data*: it counts as neither use nor idle;
//! - the state of `a` (screen, battery / charger) holds for the span;
//! - on battery the energy drop `a.e − b.e` is what was spent; across a suspend the awake
//!   part is estimated from `a`'s draw and the rest is the drain while asleep;
//! - the charger may come and go during a suspend. Nobody saw when, so such a span is time
//!   asleep but neither on battery nor on the charger; what the pack gained is charge.

use crate::format;
use crate::model::{BatStatus, Event, EventKind, PowerFrame};

/// More than this awake between two samples: nothing was recording, the span is no data.
pub const MAX_AWAKE_GAP: f64 = 180.0;

/// A suspend shorter than this is not listed, s.
const MIN_SLEEP: f64 = 60.0;

/// One stretch between two consecutive samples.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    /// Wall clock ends (where the span sits on a chart or in a day).
    pub t0: f64,
    pub t1: f64,
    /// False: no data (nothing recording, reboot, clock went back).
    pub known: bool,
    /// True seconds (boot clock) and the suspended part of them.
    pub elapsed: f64,
    pub asleep: f64,
    pub screen: Option<bool>,
    pub on_battery: bool,
    pub plugged: bool,
    /// The charger was plugged in during the span.
    pub plug_in: bool,
    /// Taken from the battery while awake / asleep.
    pub awake_wh: f64,
    pub awake_pct: f64,
    pub sleep_wh: f64,
    pub sleep_pct: f64,
    /// Put into the battery.
    pub charged_wh: f64,
}

impl Span {
    pub fn awake(&self) -> f64 {
        (self.elapsed - self.asleep).max(0.0)
    }
}

pub fn span(a: &PowerFrame, b: &PowerFrame) -> Span {
    let mut s = Span {
        t0: a.t,
        t1: b.t,
        screen: a.screen,
        on_battery: a.discharging(),
        plugged: a.plugged(),
        plug_in: !a.plugged() && b.plugged(),
        ..Default::default()
    };
    let wall = b.t - a.t;
    let same_boot = b.up >= a.up && b.slept >= a.slept - 1.0;
    if wall <= 0.0 || !same_boot {
        return s;
    }
    let elapsed = b.up - a.up;
    let asleep = (b.slept - a.slept).clamp(0.0, elapsed);
    if elapsed - asleep > MAX_AWAKE_GAP {
        return s;
    }
    s.known = true;
    s.elapsed = elapsed;
    s.asleep = asleep;
    let awake = elapsed - asleep;
    let gain = a.wh().zip(b.wh()).map_or(0.0, |(ea, eb)| eb - ea);
    if asleep >= MIN_SLEEP {
        let charged = s.on_battery && (gain > 0.1 || b.level > a.level + 1.0);
        if charged || (s.plugged && !b.plugged()) {
            s.on_battery = false;
            s.plugged = false;
            s.plug_in |= charged;
            s.charged_wh = gain.max(0.0);
            return s;
        }
    }
    let full = a.full.or(b.full).map(|f| f as f64).filter(|f| *f > 0.0);
    let to_pct = |wh: f64| full.map(|f| wh / f * 100.0).unwrap_or(0.0);
    if s.on_battery {
        let est_awake = a.watts.map(|w| w as f64 * awake / 3600.0);
        let (spent, spent_pct) = match (b.discharging(), a.wh(), b.wh()) {
            (true, Some(ea), Some(eb)) => ((ea - eb).max(0.0), ((a.level - b.level) as f64).max(0.0)),
            (true, _, _) => {
                let p = ((a.level - b.level) as f64).max(0.0);
                (full.map(|f| f * p / 100.0).or(est_awake).unwrap_or(0.0), p)
            }
            // woken by the charger: the pack still lost what it lost
            (false, Some(ea), Some(eb)) if asleep >= MIN_SLEEP => ((ea - eb).max(0.0), ((a.level - b.level) as f64).max(0.0)),
            // the charger came in during the span: only the awake draw before it is known
            _ => {
                let w = est_awake.unwrap_or(0.0);
                (w, to_pct(w))
            }
        };
        let awake_wh = if asleep > 0.0 { est_awake.unwrap_or(0.0).min(spent) } else { spent };
        let k = if spent > 0.0 { awake_wh / spent } else { 1.0 };
        s.awake_wh = awake_wh;
        s.sleep_wh = spent - awake_wh;
        s.awake_pct = spent_pct * k;
        s.sleep_pct = spent_pct * (1.0 - k);
    } else if s.plugged && b.plugged() {
        s.charged_wh = gain.max(0.0);
    }
    s
}

/// Where the time and the energy went in one period.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub from: f64,
    pub to: f64,
    /// The first moment in the period with data.
    pub data_from: Option<f64>,
    /// Seconds with data, and without (nothing recording, powered off).
    pub covered: f64,
    pub no_data: f64,
    /// Awake with the internal panel on / off / unknown, and suspended.
    pub screen_on: f64,
    pub screen_off: f64,
    pub screen_unknown: f64,
    pub asleep: f64,
    pub on_battery: f64,
    pub on_charger: f64,
    /// Taken from the battery (awake + asleep).
    pub spent_wh: f64,
    pub spent_pct: f64,
    /// Suspended on battery: seconds, Wh, %.
    pub asleep_batt: f64,
    pub sleep_wh: f64,
    pub sleep_pct: f64,
    pub charged_wh: f64,
    /// Times the charger was plugged in.
    pub charge_sessions: u32,
}

impl Usage {
    /// Seconds awake on battery.
    pub fn awake_batt(&self) -> f64 {
        (self.on_battery - self.asleep_batt).max(0.0)
    }
    /// Average draw while awake on battery (needs five minutes of it, and energy that moved).
    pub fn awake_w(&self) -> Option<f64> {
        let w = (self.spent_wh - self.sleep_wh) / (self.awake_batt() / 3600.0);
        (self.awake_batt() >= 300.0 && w >= MEASURABLE).then_some(w)
    }
}

/// Accounting of `frames` (sorted by `t`) over `[from, to)`. Pass `to` no later than now:
/// the future is not "no data".
pub fn usage(frames: &[PowerFrame], from: f64, to: f64) -> Usage {
    let mut u = Usage { from, to, ..Default::default() };
    if to <= from {
        return u;
    }
    let start = frames.partition_point(|f| f.t <= from).saturating_sub(1);
    for w in frames[start..].windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.t >= to {
            break;
        }
        if b.t <= from {
            continue;
        }
        let s = span(a, b);
        if s.plug_in && s.t1 > from && s.t1 <= to {
            u.charge_sessions += 1;
        }
        if !s.known {
            continue;
        }
        let (lo, hi) = (s.t0.max(from), s.t1.min(to));
        if hi <= lo {
            continue;
        }
        let f = (hi - lo) / (s.t1 - s.t0);
        u.data_from = Some(u.data_from.map_or(lo, |d: f64| d.min(lo)));
        let (el, asleep, awake) = (s.elapsed * f, s.asleep * f, s.awake() * f);
        u.covered += el;
        u.asleep += asleep;
        match s.screen {
            Some(true) => u.screen_on += awake,
            Some(false) => u.screen_off += awake,
            None => u.screen_unknown += awake,
        }
        if s.on_battery {
            u.on_battery += el;
            u.spent_wh += (s.awake_wh + s.sleep_wh) * f;
            u.spent_pct += (s.awake_pct + s.sleep_pct) * f;
            u.asleep_batt += asleep;
            u.sleep_wh += s.sleep_wh * f;
            u.sleep_pct += s.sleep_pct * f;
        } else if s.plugged {
            u.on_charger += el;
        }
        u.charged_wh += s.charged_wh * f;
    }
    u.no_data = ((to - from) - u.covered).max(0.0);
    u
}

/// What the machine was doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    ScreenOn,
    ScreenOff,
    /// Awake, the panel unknown (no internal panel).
    Awake,
    Asleep,
}

/// One stretch of a day's bar, wall clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub t0: f64,
    pub t1: f64,
    pub doing: Doing,
}

/// One local day: its totals and where they sit in it.
#[derive(Clone, Debug, Default)]
pub struct Day {
    /// Midnight to midnight (`usage` of today ends now).
    pub from: f64,
    pub to: f64,
    pub usage: Usage,
    /// In order, neighbours joined. Where there is none, nothing was measured.
    pub segs: Vec<Seg>,
    pub charger: Vec<(f64, f64)>,
}

/// The stretches of `[from, to)` and when the machine was on the charger, by the same rules
/// as [`usage`]. In a span with a suspend the awake part comes first.
pub fn segments(frames: &[PowerFrame], from: f64, to: f64) -> (Vec<Seg>, Vec<(f64, f64)>) {
    let (mut segs, mut charger): (Vec<Seg>, Vec<(f64, f64)>) = (Vec::new(), Vec::new());
    let start = frames.partition_point(|f| f.t <= from).saturating_sub(1);
    for w in frames[start..].windows(2) {
        if w[0].t >= to {
            break;
        }
        let s = span(&w[0], &w[1]);
        if !s.known || s.elapsed <= 0.0 {
            continue;
        }
        let awake = match s.screen {
            Some(true) => Doing::ScreenOn,
            Some(false) => Doing::ScreenOff,
            None => Doing::Awake,
        };
        let slept_at = s.t0 + (s.t1 - s.t0) * (s.awake() / s.elapsed);
        for (a, b, doing) in [(s.t0, slept_at, awake), (slept_at, s.t1, Doing::Asleep)] {
            let (a, b) = (a.max(from), b.min(to));
            if b <= a {
                continue;
            }
            match segs.last_mut() {
                Some(l) if l.t1 == a && l.doing == doing => l.t1 = b,
                _ => segs.push(Seg { t0: a, t1: b, doing }),
            }
        }
        let (a, b) = (s.t0.max(from), s.t1.min(to));
        if s.plugged && !s.on_battery && b > a {
            match charger.last_mut() {
                Some(l) if l.1 == a => l.1 = b,
                _ => charger.push((a, b)),
            }
        }
    }
    (segs, charger)
}

/// A stretch on battery: from the unplug (or the first sample) to the plug-in (or now).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Session {
    pub start: f64,
    /// None: still on battery.
    pub end: Option<f64>,
    /// The data begins on battery: the real unplug is older than any sample.
    pub from_data_start: bool,
}

/// The current battery session, or the last one when on the charger now.
pub fn since_unplug(frames: &[PowerFrame]) -> Option<Session> {
    let last_batt = frames.iter().rposition(|f| !f.plugged())?;
    let end = frames.get(last_batt + 1).map(|f| f.t);
    let first = frames[..=last_batt].iter().rposition(|f| f.plugged()).map(|i| i + 1);
    Some(match first {
        Some(i) => Session { start: frames[i].t, end, from_data_start: false },
        None => Session { start: frames[0].t, end, from_data_start: true },
    })
}

/// When the charger was last plugged in or out. None when no sample saw it: older than the
/// data, or while nothing was recording or the machine slept.
pub fn plug_changed(frames: &[PowerFrame]) -> Option<f64> {
    let w = frames.windows(2).rev().find(|w| w[0].plugged() != w[1].plugged())?;
    (w[1].t - w[0].t <= MAX_AWAKE_GAP).then_some(w[1].t)
}

/// When the battery was last full (status Full, or ≥ 99.5 % on the charger): the moment it
/// left the charger where a sample saw that.
pub fn last_full(frames: &[PowerFrame]) -> Option<f64> {
    let i = frames.iter().rposition(|f| f.status == BatStatus::Full || (f.plugged() && f.level >= 99.5))?;
    let next = frames.get(i + 1).filter(|n| n.t - frames[i].t <= MAX_AWAKE_GAP);
    Some(next.unwrap_or(&frames[i]).t)
}

/// One suspend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sleep {
    /// Went to sleep / woke (wall clock).
    pub t0: f64,
    pub t1: f64,
    pub asleep: f64,
    pub on_battery: bool,
    /// On the charger all along. Neither: it came or went meanwhile.
    pub plugged: bool,
    pub wh: f64,
    pub pct: f64,
}

/// Waking for less than this does not end a night (timers, updates), s.
const BRIEF_WAKE: f64 = 120.0;

impl Sleep {
    pub fn avg_w(&self) -> Option<f64> {
        (self.on_battery && self.asleep >= 600.0).then(|| self.wh / (self.asleep / 3600.0))
    }
}

/// Suspends of at least a minute that ended in `(from, to]`, oldest first; those only a brief
/// wake apart count as one.
pub fn sleeps(frames: &[PowerFrame], from: f64, to: f64) -> Vec<Sleep> {
    let mut out: Vec<Sleep> = Vec::new();
    for w in frames.windows(2).filter(|w| w[1].t > from && w[1].t <= to) {
        let s = span(&w[0], &w[1]);
        if !s.known || s.asleep < MIN_SLEEP {
            continue;
        }
        match out.last_mut() {
            Some(l) if (0.0..=BRIEF_WAKE).contains(&(s.t0 - l.t1)) && (l.on_battery, l.plugged) == (s.on_battery, s.plugged) => {
                l.t1 = s.t1;
                l.asleep += s.asleep;
                l.wh += s.sleep_wh;
                l.pct += s.sleep_pct;
            }
            _ => out.push(Sleep { t0: s.t0, t1: s.t1, asleep: s.asleep, on_battery: s.on_battery, plugged: s.plugged, wh: s.sleep_wh, pct: s.sleep_pct }),
        }
    }
    out
}

/// A discharge from one plug-out to the next plug-in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub t0: f64,
    pub t1: f64,
    pub from_level: f32,
    pub to_level: f32,
    pub awake: f64,
    pub asleep: f64,
    pub no_data: f64,
    /// What the pack lost from end to end.
    pub wh: f64,
    pub awake_wh: f64,
    /// Still going on at the last sample.
    pub open: bool,
}

impl Stretch {
    /// Average draw while awake.
    pub fn awake_w(&self) -> Option<f64> {
        (self.awake >= 600.0).then(|| self.awake_wh / (self.awake / 3600.0))
    }
    pub fn drop(&self) -> f32 {
        self.from_level - self.to_level
    }
}

/// Discharges that dropped at least `min_drop` %, and the one still going on from
/// 1 %; oldest first. Missing samples inside one count as no data, not as its end, unless
/// the pack is fuller after them (or after a suspend): then it was charged meanwhile.
pub fn discharges(frames: &[PowerFrame], min_drop: f32) -> Vec<Stretch> {
    let mut out = Vec::new();
    // the stretch and the energy it began with
    let mut cur: Option<(Stretch, Option<f64>)> = None;
    for w in frames.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let mut ends = !b.discharging();
        if a.discharging() {
            let s = span(a, b);
            let (c, wh0) = cur.get_or_insert_with(|| {
                let c = Stretch { t0: a.t, t1: a.t, from_level: a.level, to_level: a.level, awake: 0.0, asleep: 0.0, no_data: 0.0, wh: 0.0, awake_wh: 0.0, open: false };
                (c, a.wh())
            });
            if (!s.known || s.asleep >= MIN_SLEEP) && b.level > a.level {
                ends = true;
            } else {
                if s.known {
                    c.awake += s.awake();
                    c.asleep += s.asleep;
                    c.awake_wh += s.awake_wh;
                } else {
                    c.no_data += (b.t - a.t).max(0.0);
                }
                c.wh = match (*wh0, b.wh()) {
                    (Some(e0), Some(e1)) => (e0 - e1).max(0.0),
                    _ => c.wh + s.awake_wh + s.sleep_wh,
                };
                c.t1 = b.t;
                c.to_level = b.level;
            }
        }
        if ends
            && let Some((c, _)) = cur.take()
            && c.drop() >= min_drop
        {
            out.push(c);
        }
    }
    if let Some((c, _)) = cur
        && c.drop() >= 1.0
    {
        out.push(Stretch { open: true, ..c });
    }
    out
}

/// The draw averaged over the last `span` seconds of continuous discharge up to `t`
/// (a plug-in, a suspend or a missing sample ends the average).
pub fn avg_draw(frames: &[PowerFrame], t: f64, span_s: f64) -> Option<f32> {
    let end = frames.partition_point(|f| f.t <= t + 0.5);
    let (mut sum, mut n) = (0.0f64, 0u32);
    let mut next: Option<&PowerFrame> = None;
    for f in frames[..end].iter().rev() {
        if t - f.t > span_s || !f.discharging() {
            break;
        }
        if let Some(nx) = next
            && (nx.t - f.t > 60.0 || nx.slept - f.slept > 5.0)
        {
            break;
        }
        if let Some(w) = f.watts {
            sum += w as f64;
            n += 1;
        }
        next = Some(f);
    }
    (n > 0).then(|| (sum / n as f64) as f32)
}

/// A machine that is awake draws more than this, W: less is a gauge that does not move.
pub const MEASURABLE: f64 = 0.25;

/// Seconds a pack lasts that loses `per_hour` % of itself an hour. Longer than a week nobody
/// believes, and nothing measured it.
pub fn pack_lasts(per_hour: f64) -> Option<f64> {
    let s = 100.0 / per_hour * 3600.0;
    (per_hour > 0.0 && s <= 7.0 * 86400.0).then_some(s)
}

/// Seconds until empty (discharging) or full (charging) at `watts`; None below what is
/// [`MEASURABLE`], without energy figures, or beyond 100 h.
pub fn time_left(p: &PowerFrame, watts: f32) -> Option<f64> {
    if !watts.is_finite() || (watts as f64) < MEASURABLE {
        return None;
    }
    let now = p.wh()?;
    let wh = match p.status {
        BatStatus::Discharging => now,
        BatStatus::Charging => (p.full? as f64 - now).max(0.0),
        _ => return None,
    };
    let s = wh / watts as f64 * 3600.0;
    (s.is_finite() && s < 100.0 * 3600.0).then_some(s)
}

/// A drop in % for a label: `4`, `0.5`.
fn pct(p: f64) -> String {
    if p < 0.95 { format!("{p:.1}") } else { format!("{p:.0}") }
}

/// Event-lane marks derived from the power samples in `(t0, t1]`: charger plugged in /
/// unplugged, 20 % and 10 % crossed on battery, and each suspend with its drain.
pub fn events(frames: &[PowerFrame], t0: f64, t1: f64) -> Vec<Event> {
    let mut out = Vec::new();
    let start = frames.partition_point(|f| f.t <= t0).saturating_sub(1);
    for w in frames[start..].windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if b.t <= t0 {
            continue;
        }
        if b.t > t1 {
            break;
        }
        let lvl = b.level.round() as i32;
        let s = span(a, b);
        if s.known && s.asleep >= 60.0 {
            let text = if s.on_battery && b.discharging() {
                let avg = (s.asleep >= 600.0).then(|| format!(" · {} W", format::watts(s.sleep_wh / (s.asleep / 3600.0))));
                format!("slept {} · −{}%{}", format::dur(s.asleep), pct(s.sleep_pct), avg.unwrap_or_default())
            } else {
                format!("slept {}", format::dur(s.asleep))
            };
            out.push(Event { t: b.t, kind: EventKind::Info, text, end: None });
        }
        if !a.plugged() && b.plugged() {
            out.push(Event { t: b.t, kind: EventKind::Info, text: format!("charger plugged in · {lvl}%"), end: None });
        } else if a.plugged() && !b.plugged() {
            out.push(Event { t: b.t, kind: EventKind::Info, text: format!("unplugged · {lvl}%"), end: None });
        }
        if b.discharging() {
            if a.level > 10.0 && b.level <= 10.0 {
                out.push(Event { t: b.t, kind: EventKind::Err, text: format!("battery {lvl}%"), end: None });
            } else if a.level > 20.0 && b.level <= 20.0 {
                out.push(Event { t: b.t, kind: EventKind::Warn, text: format!("battery {lvl}%"), end: None });
            }
        }
    }
    out
}

/// Everything the battery view shows, computed in one go.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub now: f64,
    /// The pack's capacity now, Wh.
    pub full: Option<f64>,
    /// The charger went in or out (None: no sample saw it).
    pub plug_changed: Option<f64>,
    /// Today first, then the six days before it (local midnights).
    pub days: Vec<Day>,
    pub week: Usage,
    pub since_unplug: Option<(Session, Usage)>,
    pub since_full: Option<(f64, Usage)>,
    /// Newest first.
    pub sleeps: Vec<Sleep>,
    /// Newest first.
    pub discharges: Vec<Stretch>,
}

pub fn report(frames: &[PowerFrame], now: f64) -> Report {
    let mut days = Vec::with_capacity(7);
    let mut start = format::local_midnight(now);
    // 25 h later is in the next day, or its midnight, also when the clocks change
    let mut end = format::local_midnight(start + 90_000.0);
    for _ in 0..7 {
        let (segs, charger) = segments(frames, start, end.min(now));
        days.push(Day { from: start, to: end, usage: usage(frames, start, end.min(now)), segs, charger });
        end = start;
        start = format::local_midnight(start - 1.0);
    }
    let week = usage(frames, end, now);
    let since_unplug = since_unplug(frames).map(|s| (s, usage(frames, s.start, s.end.unwrap_or(now))));
    let since_full = last_full(frames).filter(|t| now - t > 60.0).map(|t| (t, usage(frames, t, now)));
    let mut sl = sleeps(frames, end, now);
    sl.reverse();
    let mut st = discharges(frames, 10.0);
    st.retain(|s| s.t1 > end);
    st.reverse();
    let full = frames.iter().rev().find_map(|f| f.full).map(f64::from).filter(|f| *f > 0.0);
    Report { now, full, plug_changed: plug_changed(frames), days, week, since_unplug, since_full, sleeps: sl, discharges: st }
}

/// Bucketed power series for the charts. Buckets without samples are NaN.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerSeries {
    /// Battery %.
    pub level: Vec<f32>,
    /// The machine's draw from the battery (discharging buckets), W.
    pub draw: Vec<f32>,
    /// Watts into the battery (charging buckets).
    pub charge: Vec<f32>,
    /// Bucket spent mostly on the charger.
    pub plugged: Vec<bool>,
    /// Holes in the samples wider than a bucket: (t0, level0, t1, level1, average W asleep).
    pub gaps: Vec<Gap>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub t0: f64,
    pub l0: f32,
    pub t1: f64,
    pub l1: f32,
    /// Suspended for most of the gap, and for how long (s).
    pub asleep: bool,
    pub slept: f64,
    /// Average drain over a suspend on battery, W.
    pub sleep_w: Option<f64>,
}

fn gap(a: &PowerFrame, b: &PowerFrame) -> Gap {
    let s = span(a, b);
    let asleep = s.known && s.asleep > s.elapsed * 0.5;
    let sleep_w = (asleep && s.on_battery && b.discharging() && s.asleep >= 600.0).then(|| s.sleep_wh / (s.asleep / 3600.0));
    Gap { t0: a.t, l0: a.level, t1: b.t, l1: b.level, asleep, slept: if s.known { s.asleep } else { 0.0 }, sleep_w }
}

/// The hole in the samples around `t` (more than 90 s between the samples either side).
pub fn gap_at(frames: &[PowerFrame], t: f64) -> Option<Gap> {
    let i = frames.partition_point(|f| f.t <= t);
    let (a, b) = (frames.get(i.checked_sub(1)?)?, frames.get(i)?);
    (b.t - a.t > 90.0).then(|| gap(a, b))
}

/// Buckets of `n` × `step` seconds ending at `end` (the chart window).
pub fn series(frames: &[PowerFrame], n: usize, step: f64, end: f64) -> PowerSeries {
    let start = end - n as f64 * step;
    let idx = |t: f64| -> Option<usize> {
        if t > end + 1e-6 || t <= start {
            return None;
        }
        let from_end = ((end - t) / step).floor() as usize;
        Some(n - 1 - from_end.min(n - 1))
    };
    let mut lv = vec![(0.0f64, 0u32); n];
    let mut dr = vec![(0.0f64, 0u32); n];
    let mut ch = vec![(0.0f64, 0u32); n];
    let mut pl = vec![(0u32, 0u32); n];
    let first = frames.partition_point(|f| f.t <= start).saturating_sub(1);
    let fr = &frames[first..];
    for f in fr {
        let Some(i) = idx(f.t) else { continue };
        lv[i].0 += f.level as f64;
        lv[i].1 += 1;
        if let Some(w) = f.draw() {
            dr[i].0 += w as f64;
            dr[i].1 += 1;
        }
        if let Some(w) = f.charge_rate() {
            ch[i].0 += w as f64;
            ch[i].1 += 1;
        }
        if f.plugged() {
            pl[i].0 += 1;
        }
        pl[i].1 += 1;
    }
    let avg = |v: Vec<(f64, u32)>| v.into_iter().map(|(s, c)| if c > 0 { (s / c as f64) as f32 } else { f32::NAN }).collect::<Vec<f32>>();
    let mut gaps = Vec::new();
    for w in fr.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if b.t - a.t <= step * 1.5 || b.t <= start || a.t > end {
            continue;
        }
        gaps.push(gap(a, b));
    }
    PowerSeries { level: avg(lv), draw: avg(dr), charge: avg(ch), plugged: pl.into_iter().map(|(p, c)| c > 0 && p * 2 >= c).collect(), gaps }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: f32 = 40.0;

    /// A sample stream builder: wall clock, boot clock and slept seconds move together.
    struct Gen {
        t: f64,
        up: f64,
        slept: f64,
        level: f32,
        status: BatStatus,
        ac: bool,
        screen: Option<bool>,
        watts: f32,
        out: Vec<PowerFrame>,
    }

    impl Gen {
        fn new(t: f64) -> Gen {
            Gen { t, up: 1000.0, slept: 0.0, level: 100.0, status: BatStatus::Discharging, ac: false, screen: Some(true), watts: 6.0, out: Vec::new() }
        }
        fn emit(&mut self) {
            self.out.push(PowerFrame {
                t: self.t,
                up: self.up,
                slept: self.slept,
                level: self.level,
                status: self.status,
                watts: Some(self.watts),
                energy: Some(FULL * self.level / 100.0),
                full: Some(FULL),
                ac: Some(self.ac),
                screen: self.screen,
                ..Default::default()
            });
        }
        /// `secs` awake in 30 s samples at the current draw (discharging) or charge rate.
        fn run(&mut self, secs: f64) {
            let n = (secs / 30.0).round() as usize;
            for _ in 0..n {
                self.t += 30.0;
                self.up += 30.0;
                let d = self.watts * 30.0 / 3600.0 / FULL * 100.0;
                match self.status {
                    BatStatus::Discharging => self.level -= d,
                    BatStatus::Charging => self.level = (self.level + d).min(100.0),
                    _ => {}
                }
                self.emit();
            }
        }
        /// Suspend for `secs`, losing `pct`.
        fn sleep(&mut self, secs: f64, pct: f32) {
            self.t += secs;
            self.up += secs;
            self.slept += secs;
            self.level -= pct;
            self.emit();
        }
        fn plug(&mut self, on: bool) {
            self.ac = on;
            self.status = if on { BatStatus::Charging } else { BatStatus::Discharging };
        }
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn screen_on_off_and_battery() {
        let mut g = Gen::new(100_000.0);
        g.emit();
        g.run(3600.0); // 1 h screen on at 6 W
        g.screen = Some(false);
        g.watts = 3.0;
        g.run(1800.0); // 30 min screen off at 3 W
        let u = usage(&g.out, 100_000.0, g.t);
        // the state of a sample holds until the next one (30 s here)
        assert!(close(u.screen_on, 3600.0, 30.5), "{}", u.screen_on);
        assert!(close(u.screen_off, 1800.0, 30.5));
        assert!(close(u.on_battery, 5400.0, 1.0));
        assert_eq!((u.asleep, u.no_data, u.on_charger), (0.0, 0.0, 0.0));
        // 6 Wh + 1.5 Wh = 7.5 Wh = 18.75 % of 40 Wh
        assert!(close(u.spent_wh, 7.5, 0.01), "{}", u.spent_wh);
        assert!(close(u.spent_pct, 18.75, 0.05));
        assert!(close(u.awake_w().unwrap(), 5.0, 0.05), "7.5 Wh in 1.5 h");
        assert!(close(u.awake_batt(), 5400.0, 1.0));
    }

    #[test]
    fn suspend_gap_goes_to_asleep_with_its_drop() {
        // measured on the Surface: 4 % in 3 h 48 m asleep, about 0.4 W
        let mut g = Gen::new(200_000.0);
        g.level = 60.0;
        g.emit();
        g.run(600.0);
        let before = g.t;
        g.sleep(3.0 * 3600.0 + 48.0 * 60.0, 4.0);
        g.run(600.0);
        let u = usage(&g.out, 200_000.0, g.t);
        assert!(close(u.asleep, 13680.0, 1.0));
        assert!(close(u.screen_on, 1200.0, 1.0));
        assert_eq!(u.no_data, 0.0);
        assert!(close(u.sleep_pct, 4.0, 0.01), "{}", u.sleep_pct);
        assert!(close(u.sleep_wh, 1.6, 0.01));
        assert!(close(u.awake_batt(), 1200.0, 1.0), "the night is not awake time");
        let sl = sleeps(&g.out, 0.0, f64::MAX);
        assert_eq!(sl.len(), 1);
        assert_eq!(sl[0].t0, before);
        assert!(close(sl[0].avg_w().unwrap(), 0.42, 0.01));
        // the lane says so; the chart bridges the hole instead of drawing a draw across it
        let ev = events(&g.out, 0.0, f64::MAX);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].text, "slept 3h 48m · −4% · 0.4 W");
        let end = g.out.last().unwrap().t;
        let s = series(&g.out, 100, 300.0, end);
        assert_eq!(s.gaps.len(), 1);
        assert!(s.gaps[0].asleep);
        assert!(close(s.gaps[0].sleep_w.unwrap(), 0.42, 0.01));
        assert!(close((s.gaps[0].l0 - s.gaps[0].l1) as f64, 4.0, 0.01));
        let gp = gap_at(&g.out, before + 3600.0).unwrap();
        assert!(gp.asleep && close(gp.slept, 13680.0, 1.0) && gp.l0 > gp.l1);
        assert_eq!(gap_at(&g.out, before - 100.0), None, "between close samples: no gap");
        let mid = s.draw.len() - 1 - ((end - before - 3600.0) / 300.0) as usize;
        assert!(s.draw[mid].is_nan(), "no fake draw across the suspend");
    }

    #[test]
    fn plug_and_unplug() {
        let mut g = Gen::new(300_000.0);
        g.level = 50.0;
        g.emit();
        g.run(1800.0);
        g.plug(true);
        g.watts = 20.0;
        g.run(1800.0); // 10 Wh in
        g.plug(false);
        g.watts = 6.0;
        g.run(900.0);
        let u = usage(&g.out, 300_000.0, g.t);
        assert!(close(u.on_battery, 2700.0, 31.0));
        assert!(close(u.on_charger, 1800.0, 31.0));
        assert!(close(u.charged_wh, 10.0, 0.4), "{}", u.charged_wh);
        assert_eq!(u.charge_sessions, 1);
        let ev: Vec<String> = events(&g.out, 0.0, f64::MAX).into_iter().map(|e| e.text).collect();
        assert!(ev[0].starts_with("charger plugged in · "), "{ev:?}");
        assert!(ev[1].starts_with("unplugged · "));
        let s = since_unplug(&g.out).unwrap();
        assert!(!s.from_data_start && s.end.is_none());
        assert!(close(s.start, 300_000.0 + 3630.0, 0.1));
        let s = series(&g.out, 10, 450.0, g.t);
        assert!(s.plugged[5] && !s.plugged[0] && !s.plugged[9]);
        assert!(s.charge[5] > 19.0 && s.draw[5].is_nan());
        assert!(s.draw[0] > 5.9 && s.charge[0].is_nan());
    }

    #[test]
    fn recorder_restart_and_reboot_are_no_data() {
        let mut g = Gen::new(400_000.0);
        g.emit();
        g.run(600.0);
        // nothing recorded for an hour, the machine awake
        g.t += 3600.0;
        g.up += 3600.0;
        g.level -= 15.0;
        g.emit();
        g.run(600.0);
        // reboot: the boot clock starts over
        g.t += 120.0;
        g.up = 30.0;
        g.slept = 0.0;
        g.emit();
        g.run(600.0);
        let u = usage(&g.out, 400_000.0, g.t);
        assert!(close(u.covered, 1800.0, 1.0), "{}", u.covered);
        assert!(close(u.no_data, 3720.0, 1.0), "{}", u.no_data);
        assert_eq!(u.asleep, 0.0);
        assert!(u.spent_pct < 10.0, "the hole's drop is not counted as use");
        assert_eq!(usage(&g.out, 400_000.0, 400_000.0 + 300.0).data_from, Some(400_000.0));
        assert_eq!(usage(&g.out, 300_000.0, 400_300.0).no_data, 100_000.0, "before the first sample: no data");
    }

    #[test]
    fn day_boundary_splits_a_span() {
        let mut g = Gen::new(86_400.0 * 20.0 - 600.0);
        g.emit();
        g.run(1200.0);
        let mid = 86_400.0 * 20.0;
        let a = usage(&g.out, mid - 86_400.0, mid);
        let b = usage(&g.out, mid, mid + 86_400.0);
        assert!(close(a.screen_on, 600.0, 0.01));
        assert!(close(b.screen_on, 600.0, 0.01));
        assert!(close(a.spent_wh + b.spent_wh, 2.0, 0.01));
        // the day before the data begins: all of it is no data
        assert!(close(a.no_data, 86_400.0 - 600.0, 0.01));
        assert_eq!(a.data_from, Some(mid - 600.0));
    }

    #[test]
    fn clock_jump_uses_the_boot_clock() {
        let mut g = Gen::new(500_000.0);
        g.emit();
        g.run(300.0);
        // the wall clock jumps forward an hour within one 30 s sample
        g.t += 3600.0 + 30.0;
        g.up += 30.0;
        g.emit();
        g.run(300.0);
        let u = usage(&g.out, 500_000.0, g.t);
        assert!(close(u.screen_on, 630.0, 1.0), "{}", u.screen_on);
        // and backwards: that span cannot be placed
        let mut h = Gen::new(600_000.0);
        h.emit();
        h.run(300.0);
        h.t -= 3600.0;
        h.up += 30.0;
        h.emit();
        let v = usage(&h.out, 0.0, 700_000.0);
        assert!(close(v.screen_on, 300.0, 1.0));
    }

    #[test]
    fn sessions_stretches_and_draw() {
        let mut g = Gen::new(700_000.0);
        g.plug(true);
        g.status = BatStatus::Full;
        g.emit();
        g.run(300.0);
        g.plug(false);
        g.run(3600.0);
        g.sleep(3600.0, 1.0);
        g.run(1800.0);
        g.plug(true);
        g.run(600.0);
        let s = since_unplug(&g.out).unwrap();
        assert!(s.end.is_some(), "on the charger now: the last session");
        let full = last_full(&g.out).unwrap();
        assert!(close(full, 700_330.0, 0.1), "the first sample off the charger");
        let st = discharges(&g.out, 10.0);
        assert_eq!(st.len(), 1);
        assert!(close(st[0].asleep, 3600.0, 0.1));
        assert!(close(st[0].awake, 5400.0, 31.0));
        assert!(close(st[0].awake_w().unwrap(), 6.0, 0.01));
        let r = report(&g.out, g.t);
        assert_eq!(r.days.len(), 7);
        assert_eq!(r.discharges.len(), 1);
        assert_eq!(r.sleeps.len(), 1);
        assert!(r.since_unplug.as_ref().unwrap().1.on_battery > 5000.0);
        assert!(close(r.days.iter().map(|d| d.usage.covered).sum::<f64>(), r.week.covered, 1e-6), "the days add up to the week");
        // avg draw stops at the suspend
        let t_mid = 700_000.0 + 300.0 + 3600.0;
        assert!(close(avg_draw(&g.out, t_mid, 300.0).unwrap() as f64, 6.0, 1e-3));
        assert_eq!(avg_draw(&g.out, g.t, 300.0), None, "charging: no draw");
        let p = &g.out[12];
        assert!(close(time_left(p, 6.0).unwrap(), p.wh().unwrap() / 6.0 * 3600.0, 1.0));
        assert_eq!(time_left(p, 0.1), None);
    }

    #[test]
    fn thresholds_fire_once_on_battery() {
        let mut g = Gen::new(800_000.0);
        g.level = 22.0;
        g.watts = 30.0;
        g.emit();
        g.run(900.0);
        let ev: Vec<(EventKind, String)> = events(&g.out, 0.0, f64::MAX).into_iter().map(|e| (e.kind, e.text)).collect();
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert_eq!(ev[0].0, EventKind::Warn);
        assert_eq!(ev[1].0, EventKind::Err);
    }

    /// Midnight in the middle of a year, whatever the zone.
    fn midnight() -> f64 {
        format::local_midnight(1_797_510_801.0)
    }

    /// Seconds of each kind in a bar.
    fn secs(segs: &[Seg], d: Doing) -> f64 {
        segs.iter().filter(|s| s.doing == d).map(|s| s.t1 - s.t0).sum()
    }

    /// The bar tells the same as the table: no overlaps, the same totals.
    fn check_day(d: &Day) {
        for w in d.segs.windows(2) {
            assert!(w[0].t1 <= w[1].t0, "{w:?}");
        }
        let u = &d.usage;
        assert!(close(secs(&d.segs, Doing::ScreenOn), u.screen_on, 180.0));
        assert!(close(secs(&d.segs, Doing::ScreenOff), u.screen_off, 180.0));
        assert!(close(secs(&d.segs, Doing::Asleep), u.asleep, 180.0));
        assert!(close(d.segs.iter().map(|s| s.t1 - s.t0).sum(), u.covered, 1.0));
        assert!(close(d.charger.iter().map(|c| c.1 - c.0).sum(), u.on_charger, 1.0));
        assert!(d.segs.iter().all(|s| s.t0 >= d.from && s.t1 <= d.to));
    }

    #[test]
    fn a_day_by_the_hour() {
        let day = midnight();
        // awake from 22:00 the day before, asleep 01:00-09:00, work with the panel off at
        // times, on the charger 12:00-13:00, now 15:00
        let mut g = Gen::new(day - 7200.0);
        g.emit();
        g.run(3.0 * 3600.0);
        g.sleep(8.0 * 3600.0, 2.0);
        g.run(2.0 * 3600.0);
        g.screen = Some(false);
        g.emit(); // the state holds from here
        g.run(3600.0);
        g.screen = Some(true);
        g.plug(true);
        g.watts = 20.0;
        g.emit();
        g.run(3600.0);
        g.plug(false);
        g.watts = 6.0;
        g.emit();
        g.run(2.0 * 3600.0);
        assert!(close(g.t, day + 15.0 * 3600.0, 0.1));

        let r = report(&g.out, g.t);
        let d = &r.days[0];
        assert_eq!((d.from, close(d.to - d.from, 86_400.0, 3600.0)), (day, true));
        check_day(d);
        check_day(&r.days[1]);
        let hours: Vec<(f64, f64, Doing)> = d.segs.iter().map(|s| ((s.t0 - day) / 3600.0, (s.t1 - day) / 3600.0, s.doing)).collect();
        use Doing::*;
        assert_eq!(hours, vec![(0.0, 1.0, ScreenOn), (1.0, 9.0, Asleep), (9.0, 11.0, ScreenOn), (11.0, 12.0, ScreenOff), (12.0, 15.0, ScreenOn)]);
        assert_eq!(d.charger, vec![(day + 12.0 * 3600.0, day + 13.0 * 3600.0)]);

        // midnight: what came before belongs to yesterday, and most of yesterday is unknown
        let y = &r.days[1];
        assert_eq!(y.segs, vec![Seg { t0: day - 7200.0, t1: day, doing: ScreenOn }]);
        assert!(close(y.usage.no_data, 22.0 * 3600.0, 3601.0));

        let u = &d.usage;
        assert!(close(u.awake_batt(), 6.0 * 3600.0, 1.0), "{}", u.awake_batt());
        assert!(close(u.on_battery, 14.0 * 3600.0, 1.0) && close(u.asleep, 8.0 * 3600.0, 1.0));
        assert!(close(u.awake_w().unwrap(), 6.0, 0.05), "the night does not dilute the draw");
        assert!(close(u.sleep_wh, 0.8, 0.02) && close(u.charged_wh, 20.0, 0.2));
        assert!(close(u.spent_wh, 36.8, 0.1), "{}", u.spent_wh);
        assert_eq!((u.charge_sessions, u.no_data), (1, 0.0));
        assert_eq!(r.plug_changed, Some(day + 13.0 * 3600.0));
        assert_eq!(r.full, Some(40.0));
    }

    #[test]
    fn holes_and_a_reboot_are_empty_in_the_bar() {
        let day = midnight();
        let mut g = Gen::new(day + 3600.0);
        g.emit();
        g.run(3600.0);
        // four hours nobody recorded, then a reboot of ten minutes
        g.t += 4.0 * 3600.0;
        g.up += 4.0 * 3600.0;
        g.emit();
        g.run(3600.0);
        g.t += 600.0;
        (g.up, g.slept) = (20.0, 0.0);
        g.emit();
        g.run(1200.0);
        let r = report(&g.out, g.t);
        let d = &r.days[0];
        check_day(d);
        let ends: Vec<(f64, f64)> = d.segs.iter().map(|s| (s.t0 - day, s.t1 - day)).collect();
        assert_eq!(ends, vec![(3600.0, 7200.0), (21_600.0, 25_200.0), (25_800.0, 27_000.0)]);
        assert!(close(d.usage.no_data, 3600.0 + 4.0 * 3600.0 + 600.0, 0.1));
        assert!(r.days[1..].iter().all(|d| d.segs.is_empty() && d.usage.covered == 0.0));
    }

    #[test]
    fn a_night_across_midnight_is_split() {
        let day = midnight();
        let mut g = Gen::new(day - 3600.0);
        g.emit();
        g.sleep(4.0 * 3600.0, 4.0);
        g.run(600.0);
        let r = report(&g.out, g.t);
        check_day(&r.days[0]);
        check_day(&r.days[1]);
        assert!(close(r.days[1].usage.asleep, 3600.0, 0.1) && close(r.days[0].usage.asleep, 3.0 * 3600.0, 0.1));
        assert!(close(r.days[1].usage.sleep_pct, 1.0, 0.01) && close(r.days[0].usage.sleep_pct, 3.0, 0.01));
        assert_eq!(r.sleeps.len(), 1, "one night, not two");
    }

    #[test]
    fn charged_while_asleep() {
        // seen on the Surface: 25 % and on battery, 14 h later 100 % and on battery
        let mut g = Gen::new(900_000.0);
        g.level = 45.0;
        g.emit();
        g.run(3600.0); // 15 %
        let bed = g.t;
        g.sleep(14.0 * 3600.0, -70.0);
        g.run(3600.0);
        let u = usage(&g.out, 900_000.0, g.t);
        assert!(close(u.asleep, 14.0 * 3600.0, 1.0));
        assert!(close(u.on_battery, 7200.0, 1.0), "nobody saw which part of the night was on battery");
        assert_eq!((u.on_charger, u.sleep_wh, u.charge_sessions), (0.0, 0.0, 1));
        assert!(close(u.charged_wh, 28.0, 0.01), "{}", u.charged_wh);
        let sl = sleeps(&g.out, 0.0, f64::MAX);
        assert_eq!((sl.len(), sl[0].on_battery, sl[0].plugged), (1, false, false));
        // it ends the discharge before it instead of hiding it
        let st = discharges(&g.out, 10.0);
        assert_eq!(st.len(), 2);
        assert_eq!((st[0].t1, st[0].open, st[1].open), (bed, false, true));
        assert!(close(st[0].wh, 6.0, 0.01) && close(st[1].from_level as f64, 100.0, 0.01));
        assert_eq!(plug_changed(&g.out), None);

        // woken by the charger with less than before: that night was on battery
        let mut h = Gen::new(900_000.0);
        h.level = 50.0;
        h.emit();
        h.plug(true);
        h.sleep(6.0 * 3600.0, 3.0);
        let u = usage(&h.out, 900_000.0, h.t);
        assert!(close(u.sleep_pct, 3.0, 0.01) && close(u.on_battery, 6.0 * 3600.0, 1.0));
    }

    #[test]
    fn brief_wakes_do_not_end_a_night() {
        let mut g = Gen::new(950_000.0);
        g.emit();
        let bed = g.t;
        g.sleep(3600.0, 1.0);
        g.run(60.0);
        g.sleep(3600.0, 1.0);
        let up = g.t;
        g.run(1200.0);
        g.sleep(3600.0, 1.0);
        let sl = sleeps(&g.out, 0.0, f64::MAX);
        assert_eq!(sl.len(), 2);
        assert_eq!((sl[0].t0, sl[0].t1, sl[0].asleep), (bed, up, 7200.0));
        assert!(close(sl[0].pct, 2.0, 0.01));
    }
}
