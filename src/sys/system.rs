//! Machine-wide readers: cpu sensors, disks, network interfaces, amdgpu sysfs, machine facts.

use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::procfs;
use crate::format;
use crate::model::{GpuInfo, GpuPoint, IfaceInfo, Machine};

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
    let me = users().get(&me_uid).cloned().or_else(|| std::env::var("USER").ok()).unwrap_or_else(|| me_uid.to_string());
    let (model, phys) = read("/proc/cpuinfo").map(|s| procfs::parse_cpuinfo(&s)).unwrap_or_default();
    let ncpu = read("/proc/stat").map(|s| procfs::parse_proc_stat(&s).1.len()).unwrap_or(1).max(1);
    let ccd0 = read("/sys/devices/system/cpu/cpu0/cache/index3/shared_cpu_list").map(|s| format::parse_cpu_list(&s)).unwrap_or_default();
    Machine {
        host: hostname(),
        me,
        me_uid,
        cpu_model: format::short_cpu_model(&model),
        phys_cores: if phys == 0 { ncpu } else { phys },
        ncpu,
        ccd0,
        gpu: find_gpu().map(|g| GpuInfo { name: g.name.clone(), driver: g.driver.clone() }),
    }
}

/// CPU package temperature (k10temp Tctl, coretemp package, or the first zone).
pub struct Sensors {
    cpu_temp: Option<PathBuf>,
    freq_files: Vec<PathBuf>,
}

impl Sensors {
    pub fn find() -> Sensors {
        let mut cpu_temp = None;
        if let Ok(dir) = fs::read_dir("/sys/class/hwmon") {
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
        Sensors { cpu_temp, freq_files }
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
            IfaceInfo { addr: v4.or(v6).unwrap_or_else(|| "no address".into()), link: link_of(&name), name }
        })
        .collect();
    // physical first, loopback last
    out.sort_by_key(|i| (i.name == "lo", !Path::new(&format!("/sys/class/net/{}/device", i.name)).exists(), i.name.clone()));
    out
}

fn link_of(name: &str) -> String {
    if name == "lo" {
        return "loopback".into();
    }
    let base = format!("/sys/class/net/{name}");
    if Path::new(&format!("{base}/wireless")).exists() || Path::new(&format!("{base}/phy80211")).exists() {
        return "wireless".into();
    }
    if let Some(sp) = read_num(format!("{base}/speed")).filter(|s| *s > 0.0) {
        return format!("{} Mb/s", sp as i64);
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

/// An amdgpu (or any DRM card exposing gpu_busy_percent).
#[derive(Clone, Debug)]
pub struct Gpu {
    pub dev: PathBuf,
    pub hwmon: Option<PathBuf>,
    pub name: String,
    pub driver: String,
}

pub fn find_gpu() -> Option<Gpu> {
    let mut cards: Vec<PathBuf> = fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())
        })
        .map(|e| e.path().join("device"))
        .filter(|d| d.join("gpu_busy_percent").exists())
        .collect();
    cards.sort();
    let dev = cards.into_iter().next()?;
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
    Some(Gpu { dev, hwmon, name, driver })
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
    pub fn read(&self) -> GpuPoint {
        let d = &self.dev;
        let gib = |v: Option<f64>| v.map(|b| (b / 1_073_741_824.0) as f32).unwrap_or(0.0);
        let mut g = GpuPoint {
            util: read_num(d.join("gpu_busy_percent")).unwrap_or(0.0) as f32,
            vram_used: gib(read_num(d.join("mem_info_vram_used"))),
            vram_total: gib(read_num(d.join("mem_info_vram_total"))),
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
}
