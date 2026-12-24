//! Number and time formatting shared by every view (the mock's `fmG`, `fmR`, `fmTime`, …).
//! Pure functions; unit-tested.

/// Gigabytes the htop way: `31.3G`, `412G`, `512M`, `40K`.
pub fn gib(g: f64) -> String {
    if g >= 1.0 {
        if g >= 100.0 { format!("{}G", g.round() as i64) } else { format!("{:.1}G", g) }
    } else if g * 1024.0 >= 1.0 {
        format!("{}M", (g * 1024.0).round() as i64)
    } else {
        format!("{}K", (g * 1_048_576.0).round() as i64)
    }
}

/// Kilobytes → [`gib`].
pub fn kib(kb: f64) -> String {
    gib(kb / 1_048_576.0)
}

/// Bytes → [`gib`].
pub fn bytes(b: f64) -> String {
    gib(b / 1_073_741_824.0)
}

/// A rate or small quantity with 2–3 significant digits: `123`, `12.3`, `1.23`.
pub fn rate(x: f64) -> String {
    let x = if x.is_finite() { x.max(0.0) } else { 0.0 };
    if x >= 100.0 {
        format!("{}", x.round() as i64)
    } else if x >= 10.0 {
        format!("{:.1}", x)
    } else {
        format!("{:.2}", x)
    }
}

/// Processor time: `1:12:40`.
pub fn cputime(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

/// A load figure for a narrow column: one decimal, none from 100 on.
pub fn percent(x: f32) -> String {
    if x >= 99.95 { format!("{x:.0}") } else { format!("{x:.1}") }
}

/// Thousands apart: `2 146`.
pub fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Uptime like `9d 02:00` (or `02:00` under a day).
pub fn uptime(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 { format!("{d}d {h:02}:{m:02}") } else { format!("{h:02}:{m:02}") }
}

/// Elapsed time for the detail panel: `3d 04h`, `2h 05m`, `7m`.
// panel: the old panel was its last user
#[allow(dead_code)]
pub fn elapsed(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 86400 {
        format!("{}d {:02}h", s / 86400, (s % 86400) / 3600)
    } else if s >= 3600 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}m", s / 60)
    }
}

/// A span in words: `40 s`, `35 min`, `5 h 39 min` (whole hours from ten on), `4 d 6 h`.
pub fn span(sec: f64) -> String {
    let s = sec.max(0.0).round() as u64;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{m} min")
    } else if d == 0 {
        if h < 10 && m > 0 { format!("{h} h {m} min") } else { format!("{h} h") }
    } else {
        format!("{d} d {h} h")
    }
}

/// How often it reads: `500 ms`, `1 s`.
pub fn interval(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{} s", ms / 1000) }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Broken-down local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    pub month: u32, // 0-based
    pub day: u32,
    pub wday: u32, // 0 = Sunday
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
}

/// Unix seconds → local time (libc `localtime_r`, so it honours TZ).
pub fn local(t: f64) -> Local {
    let tt = t.floor() as libc::time_t;
    // SAFETY: localtime_r only writes into the tm we own.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&tt, &mut tm) };
    Local {
        year: tm.tm_year + 1900,
        month: tm.tm_mon.max(0) as u32,
        day: tm.tm_mday.max(0) as u32,
        wday: tm.tm_wday.max(0) as u32,
        hour: tm.tm_hour.max(0) as u32,
        min: tm.tm_min.max(0) as u32,
        sec: tm.tm_sec.max(0) as u32,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockFmt {
    /// 14:03:09
    Hms,
    /// 14:03
    Hm,
    /// Thu 14:03
    DayHm,
}

pub fn clock(t: f64, f: ClockFmt) -> String {
    clock_of(local(t), f)
}

pub fn clock_of(l: Local, f: ClockFmt) -> String {
    match f {
        ClockFmt::Hms => format!("{:02}:{:02}:{:02}", l.hour, l.min, l.sec),
        ClockFmt::Hm => format!("{:02}:{:02}", l.hour, l.min),
        ClockFmt::DayHm => format!("{} {:02}:{:02}", DAYS[l.wday as usize % 7], l.hour, l.min),
    }
}

/// `Nov 23`.
// panel: the old panel was its last user
#[allow(dead_code)]
pub fn date(t: f64) -> String {
    let l = local(t);
    format!("{} {:02}", MONTHS[l.month as usize % 12], l.day)
}

/// `Thu 23 Nov`.
pub fn day_date(t: f64) -> String {
    let l = local(t);
    format!("{} {} {}", DAYS[l.wday as usize % 7], l.day, MONTHS[l.month as usize % 12])
}

/// START column / "started" in the detail panel: the clock when `t` is on the same local
/// day as `reference`, else the date (`23 Nov`).
pub fn start(t: f64, reference: f64) -> String {
    let (a, b) = (local(t), local(reference));
    if (a.year, a.month, a.day) == (b.year, b.month, b.day) { clock_of(a, ClockFmt::Hm) } else { format!("{} {}", a.day, MONTHS[a.month as usize % 12]) }
}

/// "0-2,6-8" → [0, 1, 2, 6, 7, 8]. Garbage parts are skipped.
pub fn parse_cpu_list(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in s.trim().split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>())
                    && a <= b
                    && b - a < 4096
                {
                    out.extend(a..=b);
                }
            }
            None => {
                if let Ok(a) = part.parse() {
                    out.push(a);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// [0, 1, 2, 6, 7, 8] → "0-2,6-8" (taskset syntax).
pub fn cpu_list(cpus: &[usize]) -> String {
    let mut v = cpus.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let a = v[i];
        let mut b = a;
        while i + 1 < v.len() && v[i + 1] == b + 1 {
            i += 1;
            b = v[i];
        }
        parts.push(if a == b { a.to_string() } else { format!("{a}-{b}") });
        i += 1;
    }
    parts.join(",")
}

/// Shorten an x86 marketing name: "AMD Ryzen 5 3600 6-Core Processor" → "Ryzen 5 3600".
pub fn short_cpu_model(s: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in s.split_whitespace() {
        let lw = w.to_ascii_lowercase();
        if lw == "processor" || lw == "cpu" || lw == "with" || lw.ends_with("-core") || lw == "amd" || lw == "intel(r)" || lw == "(r)" || lw == "(tm)" {
            if lw == "with" {
                break;
            }
            continue;
        }
        if w.starts_with('@') {
            break;
        }
        out.push(w);
    }
    let s = out.join(" ").replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    s.trim().to_string()
}

/// Watts for a readout: one decimal under 10, whole watts above (`6.2`, `14`, `0.4`).
pub fn watts(w: f64) -> String {
    let w = if w.is_finite() { w.max(0.0) } else { 0.0 };
    if w < 9.95 { format!("{w:.1}") } else { format!("{:.0}", w.min(9999.0)) }
}

/// A span of time for battery figures: `3h 48m`, `42m`, `<1m`, `2d 03h`.
pub fn dur(sec: f64) -> String {
    let s = sec.max(0.0);
    if s < 60.0 {
        return if s < 30.0 { "<1m".into() } else { "1m".into() };
    }
    let mins = ((s + 30.0) / 60.0) as u64;
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if d > 0 {
        format!("{d}d {h:02}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

/// Local midnight at or before `t` (honours TZ and DST through libc).
pub fn local_midnight(t: f64) -> f64 {
    let tt = t.floor() as libc::time_t;
    // SAFETY: localtime_r / mktime only touch the tm we own.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&tt, &mut tm);
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        let m = libc::mktime(&mut tm);
        if m == -1 { t - (t.rem_euclid(86400.0)) } else { m as f64 }
    }
}

/// Short weekday + day for a table row: `Thu 23`.
pub fn weekday_day(t: f64) -> String {
    let l = local(t);
    format!("{} {}", DAYS[l.wday as usize % 7], l.day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gib_matches_mock() {
        assert_eq!(gib(31.3), "31.3G");
        assert_eq!(gib(412.0), "412G");
        assert_eq!(gib(0.5), "512M");
        assert_eq!(gib(0.0001), "105K");
        assert_eq!(kib(1024.0 * 1024.0), "1.0G");
    }

    #[test]
    fn rate_digits() {
        assert_eq!(rate(123.4), "123");
        assert_eq!(rate(12.34), "12.3");
        assert_eq!(rate(1.234), "1.23");
        assert_eq!(rate(f64::NAN), "0.00");
    }

    #[test]
    fn cputime_formats() {
        assert_eq!(cputime(65.5), "0:01:05");
        assert_eq!(cputime(4360.0), "1:12:40");
        assert_eq!((percent(0.04), percent(64.13), percent(111.1)), ("0.0".into(), "64.1".into(), "111".into()));
        assert_eq!((group(7), group(521), group(2146), group(1234567)), ("7".into(), "521".into(), "2 146".into(), "1 234 567".into()));
    }

    #[test]
    fn uptime_and_elapsed() {
        assert_eq!(uptime(9.0 * 86400.0 + 7200.0), "9d 02:00");
        assert_eq!(uptime(3600.0 + 60.0), "01:01");
        assert_eq!(elapsed(3.0 * 86400.0 + 4.0 * 3600.0), "3d 04h");
        assert_eq!(elapsed(7300.0), "2h 01m");
        assert_eq!(elapsed(420.0), "7m");
    }

    #[test]
    fn spans_and_intervals() {
        assert_eq!(span(30.0), "30 s");
        assert_eq!(span(35.0 * 60.0 + 20.0), "35 min");
        assert_eq!(span(5.0 * 3600.0 + 39.0 * 60.0), "5 h 39 min");
        assert_eq!(span(3.0 * 3600.0), "3 h");
        assert_eq!(span(11.0 * 3600.0 + 120.0), "11 h");
        assert_eq!(span(4.0 * 86400.0 + 6.0 * 3600.0), "4 d 6 h");
        assert_eq!((interval(500), interval(1000), interval(5000)), ("500 ms".into(), "1 s".into(), "5 s".into()));
    }

    #[test]
    fn cpu_lists_round_trip() {
        assert_eq!(parse_cpu_list("0-2,6-8"), vec![0, 1, 2, 6, 7, 8]);
        assert_eq!(parse_cpu_list(" 3 ,1,x,1-1\n"), vec![1, 3]);
        assert_eq!(cpu_list(&[0, 1, 2, 6, 7, 8]), "0-2,6-8");
        assert_eq!(cpu_list(&[5]), "5");
        assert_eq!(cpu_list(&[]), "");
    }

    #[test]
    fn cpu_model_shortening() {
        assert_eq!(short_cpu_model("AMD Ryzen 5 3600 6-Core Processor"), "Ryzen 5 3600");
        assert_eq!(short_cpu_model("AMD Ryzen 7 7700 8-Core Processor"), "Ryzen 7 7700");
        assert_eq!(short_cpu_model("Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz"), "Core i7-8550U");
    }

    #[test]
    fn clock_formats() {
        let l = Local { year: 2026, month: 10, day: 23, wday: 4, hour: 9, min: 5, sec: 7 };
        assert_eq!(clock_of(l, ClockFmt::Hms), "09:05:07");
        assert_eq!(clock_of(l, ClockFmt::Hm), "09:05");
        assert_eq!(clock_of(l, ClockFmt::DayHm), "Thu 09:05");
    }

    #[test]
    fn battery_units() {
        assert_eq!(watts(6.162), "6.2");
        assert_eq!(watts(14.8), "15");
        assert_eq!(watts(9.96), "10");
        assert_eq!(watts(-1.0), "0.0");
        assert_eq!(watts(f64::NAN), "0.0");
        assert_eq!(dur(3.0 * 3600.0 + 48.0 * 60.0), "3h 48m");
        assert_eq!(dur(42.0 * 60.0), "42m");
        assert_eq!(dur(10.0), "<1m");
        assert_eq!(dur(2.0 * 86400.0 + 3.0 * 3600.0), "2d 03h");
    }

    #[test]
    fn midnight_is_a_local_day_start() {
        let t = 1_797_510_801.0;
        let m = local_midnight(t);
        assert!(m <= t && t - m < 86400.0 + 3600.0);
        let l = local(m);
        assert_eq!((l.hour, l.min, l.sec), (0, 0, 0));
        assert_eq!(local_midnight(m), m);
    }
}
