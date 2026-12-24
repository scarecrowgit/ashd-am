//! Machine-wide readers: cpu sensors, disks, network interfaces, amdgpu sysfs, machine facts.

use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::procfs;
use crate::format;
use crate::model::{BatteryInfo, GpuInfo, GpuPoint, IfaceInfo, Machine, Rapl};

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok()
}

fn read_num(p: impl AsRef<Path>) -> Option<f64> {
    read(p).and_then(|s| s.trim().parse::<f64>().ok())
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: buf is valid for its length; gethostname NUL-terminates on success.
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r == 0 {
        let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else {
        read("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_else(|| "localhost".into())
    }
}

pub fn users() -> HashMap<u32, String> {
    read("/etc/passwd").map(|s| procfs::parse_passwd(&s)).unwrap_or_default()
}

pub fn machine() -> Machine {
    // SAFETY: getuid has no preconditions.
    let me_uid = unsafe { libc::getuid() };
    let model = read("/proc/cpuinfo").map(|s| procfs::parse_cpu_model(&s)).unwrap_or_default();
    let ncpu = read("/proc/stat").map(|s| procfs::parse_proc_stat(&s).1.len()).unwrap_or(1).max(1);
    let root = env_path("ASHD_AM_CPU_ROOT", "/sys/devices/system/cpu");
    let cpus = online(&root, ncpu);
    Machine {
        host: hostname(),
        me_uid,
        cpu_model: format::short_cpu_model(&model),
        ncpu,
        dies: dies(&root, &cpus),
        first_threads: first_threads(&root, &cpus),
        gpu: find_gpu().map(|g| g.info()),
    }
}

/// The CPUs that run, out of the `ncpu` there is room for.
fn online(root: &Path, ncpu: usize) -> Vec<usize> {
    let v: Vec<usize> = read(root.join("online")).map(|s| format::parse_cpu_list(&s)).unwrap_or_default().into_iter().filter(|c| *c < ncpu).collect();
    if v.is_empty() { (0..ncpu).collect() } else { v }
}

/// One CPU of every physical core: the first of those that share it.
fn first_threads(root: &Path, cpus: &[usize]) -> Vec<usize> {
    let twins = |c: usize| read(root.join(format!("cpu{c}/topology/thread_siblings_list"))).map(|s| format::parse_cpu_list(&s)).unwrap_or_default();
    cpus.iter().copied().filter(|c| twins(*c).into_iter().find(|t| cpus.contains(t)).is_none_or(|f| f == *c)).collect()
}

/// The CPUs that share an L3 cache, in the order of their first CPU. Those the kernel says
/// nothing about go to the first die.
fn dies(root: &Path, cpus: &[usize]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut lost = Vec::new();
    for &c in cpus {
        if out.iter().any(|d| d.contains(&c)) {
            continue;
        }
        let list = read(root.join(format!("cpu{c}/cache/index3/shared_cpu_list"))).map(|s| format::parse_cpu_list(&s)).unwrap_or_default();
        let die: Vec<usize> = list.into_iter().filter(|x| cpus.contains(x) && !out.iter().any(|d| d.contains(x))).collect();
        if die.contains(&c) { out.push(die) } else { lost.push(c) }
    }
    match out.first_mut() {
        Some(d) => {
            d.extend(lost);
            d.sort_unstable();
        }
        None => out.push(lost),
    }
    out
}

/// A block device → the whole disk under it: `nvme0n1p2` → `nvme0n1`, `dm-0` → its first slave's.
pub fn whole_disk(name: &str) -> String {
    let mut name = name.to_string();
    for _ in 0..4 {
        let dir = PathBuf::from(format!("/sys/class/block/{name}"));
        if dir.join("partition").exists() {
            let up = fs::canonicalize(&dir).ok().and_then(|p| p.parent()?.file_name().map(|n| n.to_string_lossy().into_owned()));
            return up.unwrap_or(name);
        }
        let mut slaves: Vec<String> = fs::read_dir(dir.join("slaves")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        slaves.sort();
        match slaves.into_iter().next() {
            Some(s) => name = s,
            None => break,
        }
    }
    name
}

/// Temperature of a whole disk, °C (nvme, or a SATA disk with the drivetemp module).
pub fn disk_temp(name: &str) -> Option<f32> {
    let dev = PathBuf::from(format!("/sys/class/block/{name}/device"));
    let hwmon = |d: &Path| fs::read_dir(d).ok()?.flatten().find(|e| e.file_name().to_string_lossy().strip_prefix("hwmon").is_some_and(|n| !n.is_empty())).map(|e| e.path());
    let h = hwmon(&dev.join("hwmon")).or_else(|| hwmon(&dev))?;
    read_num(h.join("temp1_input")).map(|m| (m / 1000.0) as f32)
}

/// CPU package temperature (k10temp Tctl, coretemp package, or the first zone).
pub struct Sensors {
    cpu_temp: Option<PathBuf>,
    /// k10temp's `Tccd1`, `Tccd2`, …
    die_temps: Vec<PathBuf>,
    freq_files: Vec<PathBuf>,
}

impl Sensors {
    pub fn find() -> Sensors {
        let mut cpu_temp = None;
        let hwmon = env_path("ASHD_AM_HWMON_ROOT", "/sys/class/hwmon");
        let die_temps = die_sensors(&hwmon);
        if let Ok(dir) = fs::read_dir(&hwmon) {
            let mut hw: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
            hw.sort();
            'outer: for h in hw {
                let name = read(h.join("name")).unwrap_or_default();
                let name = name.trim();
                if !matches!(name, "k10temp" | "coretemp" | "zenpower" | "cpu_thermal" | "acpitz") {
                    continue;
                }
                // Prefer Tctl / Package id 0, else temp1.
                for i in 1..16 {
                    let label = read(h.join(format!("temp{i}_label"))).unwrap_or_default();
                    let l = label.trim();
                    if l == "Tctl" || l == "Tdie" || l.starts_with("Package id") {
                        cpu_temp = Some(h.join(format!("temp{i}_input")));
                        break 'outer;
                    }
                }
                if h.join("temp1_input").exists() {
                    cpu_temp = Some(h.join("temp1_input"));
                    if name != "acpitz" {
                        break;
                    }
                }
            }
        }
        let mut freq_files = Vec::new();
        for i in 0..1024 {
            let p = PathBuf::from(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"));
            if !p.exists() {
                if i > 0 && !Path::new(&format!("/sys/devices/system/cpu/cpu{i}")).exists() {
                    break;
                }
                continue;
            }
            freq_files.push(p);
        }
        Sensors { cpu_temp, die_temps, freq_files }
    }

    /// °C per die, only when there are as many sensors as `dies` (and more than one).
    pub fn die_temps(&self, dies: usize) -> Vec<f32> {
        if dies < 2 || self.die_temps.len() != dies {
            return Vec::new();
        }
        let v: Vec<f32> = self.die_temps.iter().filter_map(read_num).map(|m| (m / 1000.0) as f32).collect();
        if v.len() == dies { v } else { Vec::new() }
    }

    pub fn cpu_temp(&self) -> Option<f32> {
        self.cpu_temp.as_ref().and_then(read_num).map(|m| (m / 1000.0) as f32)
    }

    /// Mean current frequency, GHz.
    pub fn cpu_freq(&self) -> Option<f32> {
        let v: Vec<f64> = self.freq_files.iter().filter_map(read_num).collect();
        if v.is_empty() { None } else { Some((v.iter().sum::<f64>() / v.len() as f64 / 1e6) as f32) }
    }
}

fn die_sensors(hwmon: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(u32, PathBuf)> = Vec::new();
    for h in fs::read_dir(hwmon).into_iter().flatten().flatten().map(|e| e.path()) {
        for i in 1..24 {
            if let Some(n) = read(h.join(format!("temp{i}_label"))).and_then(|l| l.trim().strip_prefix("Tccd")?.parse().ok()) {
                v.push((n, h.join(format!("temp{i}_input"))));
            }
        }
    }
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

/// statvfs → (used, size) bytes.
pub fn fs_usage(dir: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(dir).ok()?;
    // SAFETY: statvfs writes into the struct we own; the path is NUL-terminated.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let size = s.f_blocks as u64 * s.f_frsize as u64;
    let free = s.f_bfree as u64 * s.f_frsize as u64;
    Some((size.saturating_sub(free), size))
}

/// /dev/nvme0n1p2 or /dev/mapper/x → the diskstats name (nvme0n1p2, dm-0).
pub fn dev_name(dev: &str) -> String {
    let p = fs::canonicalize(dev).unwrap_or_else(|_| PathBuf::from(dev));
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Interfaces with their IPv4 (else IPv6) address and link description.
pub fn interfaces() -> Vec<IfaceInfo> {
    let mut addrs: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    // SAFETY: getifaddrs allocates a list we walk read-only and free with freeifaddrs.
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) == 0 {
            let mut cur = ifap;
            while !cur.is_null() {
                let ifa = &*cur;
                cur = ifa.ifa_next;
                if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
                    continue;
                }
                let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                let fam = (*ifa.ifa_addr).sa_family as i32;
                let prefix = |mask: *const libc::sockaddr| -> u32 {
                    if mask.is_null() {
                        return 0;
                    }
                    if fam == libc::AF_INET {
                        let m = &*(mask as *const libc::sockaddr_in);
                        u32::from_be(m.sin_addr.s_addr).count_ones()
                    } else {
                        let m = &*(mask as *const libc::sockaddr_in6);
                        m.sin6_addr.s6_addr.iter().map(|b| b.count_ones()).sum()
                    }
                };
                let e = addrs.entry(name).or_default();
                if fam == libc::AF_INET && e.0.is_none() {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = std::net::Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr));
                    e.0 = Some(format!("{ip}/{}", prefix(ifa.ifa_netmask)));
                } else if fam == libc::AF_INET6 && e.1.is_none() {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    let ip = std::net::Ipv6Addr::from(a.sin6_addr.s6_addr);
                    if !ip.is_unicast_link_local() {
                        e.1 = Some(format!("{ip}/{}", prefix(ifa.ifa_netmask)));
                    }
                }
            }
            libc::freeifaddrs(ifap);
        }
    }
    let names: Vec<String> = read("/proc/net/dev").map(|s| procfs::parse_net_dev(&s).into_iter().map(|n| n.0).collect()).unwrap_or_default();
    let mut out: Vec<IfaceInfo> = names
        .into_iter()
        .map(|name| {
            let (v4, v6) = addrs.get(&name).cloned().unwrap_or_default();
            let addr = v4.or(v6);
            let state = read(format!("/sys/class/net/{name}/operstate")).unwrap_or_default();
            let up = addr.is_some() || !matches!(state.trim(), "down" | "notpresent" | "lowerlayerdown" | "dormant");
            IfaceInfo { addr: addr.unwrap_or_else(|| "no address".into()), link: link_of(&name), name, up }
        })
        .collect();
    // physical first, loopback last
    out.sort_by_key(|i| (i.name == "lo", !Path::new(&format!("/sys/class/net/{}/device", i.name)).exists(), i.name.clone()));
    out
}

/// `480 Mb/s`, `1 Gb/s`, `2.5 Gb/s`.
fn link_speed(mbit: f64) -> String {
    if mbit < 1000.0 { format!("{mbit:.0} Mb/s") } else { format!("{} Gb/s", (mbit / 100.0).round() / 10.0) }
}

/// The rate a Wi-Fi interface sends at now, Mb/s (the SIOCGIWRATE of the wireless extensions).
fn wireless_rate(name: &str) -> Option<f64> {
    const SIOCGIWRATE: libc::c_ulong = 0x8B21;
    #[repr(C)]
    struct IwReq {
        name: [u8; 16],
        value: i32,
        fixed: u8,
        disabled: u8,
        flags: u16,
        rest: [u8; 8],
    }
    let mut r = IwReq { name: [0; 16], value: 0, fixed: 0, disabled: 0, flags: 0, rest: [0; 8] };
    let n = name.len().min(15);
    r.name[..n].copy_from_slice(&name.as_bytes()[..n]);
    // SAFETY: `r` has the size and layout of struct iwreq; the socket is ours and closed here.
    let ok = unsafe {
        let s = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if s < 0 {
            return None;
        }
        let ok = libc::ioctl(s, SIOCGIWRATE as _, &mut r as *mut IwReq) == 0;
        libc::close(s);
        ok
    };
    (ok && r.value > 0).then(|| r.value as f64 / 1e6)
}

fn link_of(name: &str) -> String {
    if name == "lo" {
        return "loopback".into();
    }
    let base = format!("/sys/class/net/{name}");
    if Path::new(&format!("{base}/wireless")).exists() || Path::new(&format!("{base}/phy80211")).exists() {
        return wireless_rate(name).map(link_speed).unwrap_or_else(|| "wireless".into());
    }
    // bridges and the like name a speed nothing limits them to
    if let Some(sp) = read_num(format!("{base}/speed")).filter(|s| *s > 0.0 && Path::new(&format!("{base}/device")).exists()) {
        return link_speed(sp);
    }
    let kind = read(format!("{base}/uevent")).and_then(|s| s.lines().find_map(|l| l.strip_prefix("DEVTYPE=").map(str::to_string))).unwrap_or_default();
    if !kind.is_empty() {
        return kind;
    }
    if name.starts_with("wg") {
        "wireguard".into()
    } else if name.starts_with("tun") || name.starts_with("tap") {
        "tunnel".into()
    } else {
        "virtual".into()
    }
}

/// An amdgpu (or any DRM card exposing gpu_busy_percent), else an integrated Intel GPU, whose
/// load the sampler adds up from the DRM fdinfo of the user's own processes.
#[derive(Clone, Debug)]
pub struct Gpu {
    pub integrated: bool,
    pub dev: PathBuf,
    pub hwmon: Option<PathBuf>,
    pub name: String,
    pub driver: String,
}

pub fn find_gpu() -> Option<Gpu> {
    let mut all: Vec<PathBuf> = fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())
        })
        .map(|e| e.path().join("device"))
        .collect();
    all.sort();
    let i915 = |d: &&PathBuf| fs::read_link(d.join("driver")).is_ok_and(|l| l.ends_with("i915"));
    let busy = all.iter().find(|d| d.join("gpu_busy_percent").exists());
    let integrated = busy.is_none();
    let dev = busy.or_else(|| all.iter().find(i915))?.clone();
    let hwmon = fs::read_dir(dev.join("hwmon")).ok().and_then(|d| d.flatten().map(|e| e.path()).next());
    let driver = fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "drm".into());
    let name = read(dev.join("product_name"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let vendor = read(dev.join("vendor"))?;
            let device = read(dev.join("device"))?;
            let sub = read(dev.join("subsystem_device")).unwrap_or_default();
            let (v, d) = (vendor.trim().trim_start_matches("0x"), device.trim().trim_start_matches("0x"));
            pci_name(v, d, sub.trim().trim_start_matches("0x"))
        })
        .unwrap_or_else(|| format!("GPU {}", read(dev.join("device")).unwrap_or_default().trim()));
    // "Iris Xe Graphics": the part is called that already
    let name = if integrated { name.trim_end_matches(" Graphics").to_string() } else { name };
    Some(Gpu { integrated, dev, hwmon, name, driver })
}

fn pci_ids_paths() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(p) = option_env!("ASHD_AM_PCI_IDS") {
        v.push(p.into());
    }
    if let Ok(p) = std::env::var("ASHD_AM_PCI_IDS") {
        v.push(p.into());
    }
    for p in ["/run/current-system/sw/share/hwdata/pci.ids", "/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"] {
        v.push(p.into());
    }
    v
}

/// Marketing name from pci.ids: "Navi 23 [Radeon RX 6650 XT / 6700S / 6800S]" → "RX 6650 XT".
fn pci_name(vendor: &str, device: &str, _subdev: &str) -> Option<String> {
    let text = pci_ids_paths().into_iter().find_map(|p| fs::read_to_string(p).ok())?;
    pci_lookup(&text, vendor, device)
}

pub fn pci_lookup(text: &str, vendor: &str, device: &str) -> Option<String> {
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            in_vendor = line.get(..4).is_some_and(|v| v.eq_ignore_ascii_case(vendor));
            continue;
        }
        if in_vendor && !line.starts_with("\t\t") {
            let l = line.trim_start();
            if l.get(..4).is_some_and(|d| d.eq_ignore_ascii_case(device)) {
                let full = l[4..].trim();
                // bracketed marketing name, first alternative
                if let (Some(a), Some(b)) = (full.find('['), full.rfind(']')) {
                    let inner = &full[a + 1..b];
                    let first = inner.split(" / ").next().unwrap_or(inner).trim();
                    return Some(first.trim_start_matches("Radeon ").trim_start_matches("AMD ").to_string());
                }
                return Some(full.to_string());
            }
        }
    }
    None
}

impl Gpu {
    /// The card's own directory (`/sys/class/drm/cardN`), from the path as it was found.
    fn card(&self) -> &Path {
        self.dev.parent().unwrap_or(&self.dev)
    }

    pub fn info(&self) -> GpuInfo {
        let clock_max = if self.integrated {
            read_num(self.card().join("gt_max_freq_mhz")).unwrap_or(0.0) as f32
        } else {
            read(self.dev.join("pp_dpm_sclk")).and_then(|s| procfs::parse_dpm_max(&s)).unwrap_or(0) as f32
        };
        let fan = self.hwmon.as_ref().filter(|h| h.join("fan1_input").exists());
        GpuInfo {
            name: self.name.clone(),
            driver: self.driver.clone(),
            integrated: self.integrated,
            clock_max,
            fan_max: fan.map(|h| read_num(h.join("fan1_max")).unwrap_or(0.0) as f32),
        }
    }

    pub fn read(&self) -> GpuPoint {
        let d = &self.dev;
        if self.integrated {
            return GpuPoint { sclk: read_num(self.card().join("gt_act_freq_mhz")).unwrap_or(0.0) as f32, ..Default::default() };
        }
        let gib = |v: Option<f64>| v.map(|b| (b / 1_073_741_824.0) as f32).unwrap_or(0.0);
        let mut g = GpuPoint {
            util: read_num(d.join("gpu_busy_percent")).unwrap_or(0.0) as f32,
            vram_used: gib(read_num(d.join("mem_info_vram_used"))),
            vram_total: gib(read_num(d.join("mem_info_vram_total"))),
            video: fs::read(d.join("gpu_metrics")).ok().and_then(|b| procfs::parse_gpu_metrics_video(&b)),
            ..Default::default()
        };
        if let Some(h) = &self.hwmon {
            let w = |f: &str| read_num(h.join(f)).map(|v| (v / 1e6) as f32);
            g.power = w("power1_average").or_else(|| w("power1_input")).unwrap_or(0.0);
            g.power_cap = w("power1_cap").unwrap_or(0.0);
            g.temp = read_num(h.join("temp1_input")).map(|v| (v / 1000.0) as f32).unwrap_or(0.0);
            g.fan = read_num(h.join("fan1_input")).unwrap_or(0.0) as f32;
            g.sclk = read_num(h.join("freq1_input")).map(|v| (v / 1e6) as f32).unwrap_or(0.0);
        }
        if g.sclk == 0.0 {
            g.sclk = read(d.join("pp_dpm_sclk")).and_then(|s| procfs::parse_dpm_current(&s)).unwrap_or(0) as f32;
        }
        g
    }
}

// ── power: battery, mains, internal panel, RAPL ───────────────────────────────────────────

fn env_path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(default))
}

/// `ASHD_AM_POWER_SUPPLY_ROOT` (a fake tree for tests), else `/sys/class/power_supply`.
pub fn supply_root() -> PathBuf {
    env_path("ASHD_AM_POWER_SUPPLY_ROOT", "/sys/class/power_supply")
}

/// `ASHD_AM_RAPL`, else `/run/ashd-power/rapl.json` (written by a root helper, if any).
pub fn rapl_path() -> PathBuf {
    env_path("ASHD_AM_RAPL", "/run/ashd-power/rapl.json")
}

/// `ASHD_AM_DRM_ROOT`, else `/sys/class/drm`.
pub fn drm_root() -> PathBuf {
    env_path("ASHD_AM_DRM_ROOT", "/sys/class/drm")
}

/// The RAPL file is treated as absent when older than this (the helper stopped).
pub const RAPL_STALE_MS: u64 = 15_000;

/// Where the power readings live on this machine (found by type, never by name).
pub struct PowerSources {
    root: PathBuf,
    battery: Option<PathBuf>,
    mains: Vec<PathBuf>,
    panel: Option<PathBuf>,
    rapl: PathBuf,
    scanned: std::time::Instant,
}

impl PowerSources {
    pub fn find() -> PowerSources {
        let mut p = PowerSources {
            root: supply_root(),
            battery: None,
            mains: Vec::new(),
            panel: None,
            rapl: rapl_path(),
            scanned: std::time::Instant::now(),
        };
        p.scan();
        p
    }

    fn scan(&mut self) {
        let mut dirs: Vec<PathBuf> = fs::read_dir(&self.root).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        dirs.sort();
        let get = |d: &Path, f: &str| read(d.join(f));
        self.mains = dirs.iter().filter(|d| get(d, "type").is_some_and(|t| t.trim() == "Mains")).cloned().collect();
        self.battery = dirs
            .into_iter()
            .find(|d| get(d, "type").is_some_and(|t| procfs::is_system_battery(&t, get(d, "scope").as_deref(), get(d, "present").as_deref())));
        let mut conns: Vec<PathBuf> = fs::read_dir(drm_root())
            .map(|d| d.flatten().filter(|e| procfs::is_panel_connector(&e.file_name().to_string_lossy())).map(|e| e.path()).collect())
            .unwrap_or_default();
        conns.sort();
        self.panel = conns.into_iter().next();
        self.scanned = std::time::Instant::now();
    }

    /// The system battery now. A machine without one rescans once a minute (hotplug).
    pub fn battery(&mut self) -> Option<BatteryInfo> {
        if self.battery.is_none() && self.scanned.elapsed() > std::time::Duration::from_secs(60) {
            self.scan();
        }
        let dir = self.battery.clone()?;
        let ac = (!self.mains.is_empty()).then(|| self.mains.iter().any(|m| read(m.join("online")).is_some_and(|o| o.trim() == "1")));
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let b = procfs::parse_battery(&name, |f| read(dir.join(f)), ac);
        if b.is_none() {
            // gone (or unreadable): look again next time
            self.battery = None;
        }
        b
    }

    /// The internal panel's state (`None`: no internal panel, or unreadable).
    pub fn screen(&self) -> Option<bool> {
        read(self.panel.as_ref()?.join("dpms")).and_then(|s| procfs::parse_dpms(&s))
    }

    /// The RAPL split, if the helper's file exists and is fresh at `now_ms`.
    pub fn rapl(&self, now_ms: u64) -> Option<Rapl> {
        let r = procfs::parse_rapl(&read(&self.rapl)?)?;
        (now_ms.abs_diff(r.t_ms) <= RAPL_STALE_MS).then_some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_ids_lookup() {
        let text = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t73ef  Navi 23 [Radeon RX 6650 XT / 6700S / 6800S]\n\t\t1002 0e3f  Sub\n\t747e  Navi 32 [Radeon RX 7700 XT / 7800 XT]\n10de  NVIDIA\n\t73ef  Other\n";
        assert_eq!(pci_lookup(text, "1002", "73ef").as_deref(), Some("RX 6650 XT"));
        assert_eq!(pci_lookup(text, "1002", "747E").as_deref(), Some("RX 7700 XT"));
        assert_eq!(pci_lookup(text, "10de", "73ef").as_deref(), Some("Other"));
        assert_eq!(pci_lookup(text, "1002", "ffff"), None);
    }

    #[test]
    fn dies_and_their_sensors() {
        let dir = std::env::temp_dir().join(format!("ashd-am-dies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for c in 0..8usize {
            let d = dir.join(format!("cpu{c}/cache/index3"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("shared_cpu_list"), if c % 4 < 2 { "0-1,4-5\n" } else { "2-3,6-7\n" }).unwrap();
        }
        let to = |n: usize| (0..n).collect::<Vec<_>>();
        assert_eq!(dies(&dir, &to(8)), [vec![0, 1, 4, 5], vec![2, 3, 6, 7]]);
        assert_eq!(dies(&dir, &to(9)), [vec![0, 1, 4, 5, 8], vec![2, 3, 6, 7]], "one it knows nothing about");
        assert_eq!(dies(&dir.join("none"), &to(3)), [vec![0, 1, 2]]);
        // the second threads come after all the first ones; one core is switched off
        for c in 0..8usize {
            let d = dir.join(format!("cpu{c}/topology"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("thread_siblings_list"), format!("{},{}\n", c % 4, c % 4 + 4)).unwrap();
        }
        assert_eq!(online(&dir, 8), to(8));
        assert_eq!(first_threads(&dir, &to(8)), to(4));
        assert_eq!(first_threads(&dir.join("none"), &to(3)), to(3));
        fs::write(dir.join("online"), "0-2,4-7\n").unwrap();
        let cpus = online(&dir, 8);
        assert_eq!(dies(&dir, &cpus), [vec![0, 1, 4, 5], vec![2, 6, 7]]);
        assert_eq!(first_threads(&dir, &cpus), [0, 1, 2, 7]);
        let h = dir.join("hwmon/hwmon3");
        fs::create_dir_all(&h).unwrap();
        for (i, l, v) in [(1, "Tctl", 48000), (3, "Tccd1", 46000), (4, "Tccd2", 44500)] {
            fs::write(h.join(format!("temp{i}_label")), l).unwrap();
            fs::write(h.join(format!("temp{i}_input")), v.to_string()).unwrap();
        }
        let s = Sensors { cpu_temp: None, die_temps: die_sensors(&dir.join("hwmon")), freq_files: Vec::new() };
        assert_eq!(s.die_temps(2), [46.0, 44.5]);
        assert!(s.die_temps(1).is_empty() && s.die_temps(3).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_speeds() {
        assert_eq!((link_speed(58.5), link_speed(1000.0), link_speed(2500.0)), ("58 Mb/s".into(), "1 Gb/s".into(), "2.5 Gb/s".into()));
    }

    #[test]
    fn power_sources_in_a_fake_tree() {
        let dir = std::env::temp_dir().join(format!("ashd-am-ps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let w = |p: &str, f: &str, v: &str| {
            fs::create_dir_all(dir.join(p)).unwrap();
            fs::write(dir.join(p).join(f), format!("{v}\n")).unwrap();
        };
        w("hidpp_battery_0", "type", "Battery");
        w("hidpp_battery_0", "scope", "Device");
        w("hidpp_battery_0", "capacity", "40");
        w("ADP1", "type", "Mains");
        w("ADP1", "online", "1");
        w("BAT1", "type", "Battery");
        w("BAT1", "capacity", "41");
        w("BAT1", "status", "Charging");
        let mut p = PowerSources { root: dir.clone(), battery: None, mains: Vec::new(), panel: None, rapl: dir.join("rapl.json"), scanned: std::time::Instant::now() };
        p.scan();
        let b = p.battery().unwrap();
        assert_eq!((b.name.as_str(), b.level, b.ac), ("BAT1", 41.0, Some(true)));
        assert_eq!(p.screen(), None, "no panel: unknown, not off");
        fs::write(dir.join("rapl.json"), r#"{"t_ms":1000,"package_w":3,"cores_w":2,"gpu_w":0.1,"psys_w":null}"#).unwrap();
        assert!(p.rapl(1000 + RAPL_STALE_MS).is_some());
        assert!(p.rapl(1001 + RAPL_STALE_MS).is_none(), "stale");
        let _ = fs::remove_dir_all(&dir);
    }
}
