//! Setup (F2) state, saved to `$XDG_CONFIG_HOME/ashd-am/settings.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::columns::{self, ColId, Screen, default_screens, migrate_screens, normalize, normalize_last};
use crate::format::ClockFmt;
use crate::theme::Design;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangeKind {
    #[serde(rename = "5m")]
    M5,
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "7d")]
    D7,
}

impl RangeKind {
    pub const ALL: [RangeKind; 4] = [RangeKind::M5, RangeKind::H1, RangeKind::H24, RangeKind::D7];
    /// (buckets, seconds per bucket) — the mock's 60×5 s, 120×30 s, 144×10 min, 168×1 h.
    pub fn grid(self) -> (usize, f64) {
        match self {
            RangeKind::M5 => (60, 5.0),
            RangeKind::H1 => (120, 30.0),
            RangeKind::H24 => (144, 600.0),
            RangeKind::D7 => (168, 3600.0),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            RangeKind::M5 => "5 min",
            RangeKind::H1 => "1 hour",
            RangeKind::H24 => "24 h",
            RangeKind::D7 => "7 days",
        }
    }
    pub fn clock(self) -> ClockFmt {
        match self {
            RangeKind::M5 => ClockFmt::Hms,
            RangeKind::H1 | RangeKind::H24 => ClockFmt::Hm,
            RangeKind::D7 => ClockFmt::DayHm,
        }
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|r| *r == self).unwrap_or(0)
    }
    /// `{` wider, `}` narrower.
    pub fn wider(self) -> Self {
        Self::ALL[(self.index() + 1).min(3)]
    }
    pub fn narrower(self) -> Self {
        Self::ALL[self.index().saturating_sub(1)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CpuStyle {
    Bar,
    Text,
    Graph,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub tree: bool,
    /// A parent counts its children.
    pub sum: bool,
    pub shadow: bool,
    pub hide_kernel: bool,
    pub hide_threads: bool,
    pub thread_color: bool,
    pub path: bool,
    pub basename: bool,
    pub large: bool,
    pub highlight: bool,
    pub from1: bool,
    pub irix: bool,
    pub detail: bool,
    pub freq: bool,
    pub temp: bool,
    /// The watts of the processor and the graphics, where they are measured. The battery's draw
    /// stays: it is what its part is about.
    pub watts: bool,
    pub net_fixed: bool,
    pub mouse: bool,
}

impl Default for Display {
    fn default() -> Self {
        Display {
            tree: true,
            sum: false,
            shadow: false,
            hide_kernel: true,
            hide_threads: true,
            thread_color: true,
            path: true,
            basename: true,
            large: true,
            highlight: true,
            from1: false,
            irix: true,
            detail: false,
            freq: true,
            temp: true,
            watts: true,
            net_fixed: false,
            mouse: true,
        }
    }
}

/// The switches of Setup, "What it shows": (field, words, key). The `hide_…` fields are said
/// the other way round, "Show …".
pub const DISPLAY_OPTS: [(&str, &str, &str); 18] = [
    ("tree", "Show the tree", "T"),
    ("hide_threads", "Show threads", "H"),
    ("hide_kernel", "Show kernel threads", "Shift+K"),
    ("shadow", "Dim other people’s processes", ""),
    ("sum", "A parent counts its children", ""),
    ("path", "Show the full path", "P"),
    ("basename", "Make the name stand out", ""),
    ("large", "Make big numbers stand out", ""),
    ("highlight", "Mark new and ended ones", ""),
    ("thread_color", "Threads in grey", ""),
    ("irix", "100% is one core", ""),
    ("from1", "Count cores from 1", ""),
    ("detail", "Split time by kind", ""),
    ("freq", "Show the clock speed", ""),
    ("temp", "Show temperatures", ""),
    ("watts", "Show watts", ""),
    ("net_fixed", "Fixed network scale, 1 Gb/s", ""),
    ("mouse", "Use the mouse", ""),
];

impl Display {
    pub fn get(&self, id: &str) -> bool {
        *self.field(id).unwrap_or(&false)
    }
    pub fn toggle(&mut self, id: &str) {
        if let Some(v) = self.field_mut(id) {
            *v = !*v;
        }
    }
    fn field(&self, id: &str) -> Option<&bool> {
        Some(match id {
            "tree" => &self.tree,
            "sum" => &self.sum,
            "shadow" => &self.shadow,
            "hide_kernel" => &self.hide_kernel,
            "hide_threads" => &self.hide_threads,
            "thread_color" => &self.thread_color,
            "path" => &self.path,
            "basename" => &self.basename,
            "large" => &self.large,
            "highlight" => &self.highlight,
            "from1" => &self.from1,
            "irix" => &self.irix,
            "detail" => &self.detail,
            "freq" => &self.freq,
            "temp" => &self.temp,
            "watts" => &self.watts,
            "net_fixed" => &self.net_fixed,
            "mouse" => &self.mouse,
            _ => return None,
        })
    }
    fn field_mut(&mut self, id: &str) -> Option<&mut bool> {
        Some(match id {
            "tree" => &mut self.tree,
            "sum" => &mut self.sum,
            "shadow" => &mut self.shadow,
            "hide_kernel" => &mut self.hide_kernel,
            "hide_threads" => &mut self.hide_threads,
            "thread_color" => &mut self.thread_color,
            "path" => &mut self.path,
            "basename" => &mut self.basename,
            "large" => &mut self.large,
            "highlight" => &mut self.highlight,
            "from1" => &mut self.from1,
            "irix" => &mut self.irix,
            "detail" => &mut self.detail,
            "freq" => &mut self.freq,
            "temp" => &mut self.temp,
            "watts" => &mut self.watts,
            "net_fixed" => &mut self.net_fixed,
            "mouse" => &mut self.mouse,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Boxes {
    pub cpu: bool,
    pub mem: bool,
    pub net: bool,
    pub gpu: bool,
    pub hist: bool,
    /// The battery meter and charts (only on a machine with a battery).
    pub bat: bool,
    /// the disks, a part of their own.
    pub disk: bool,
}

impl Default for Boxes {
    fn default() -> Self {
        Boxes { cpu: true, mem: true, net: true, gpu: true, hist: true, bat: true, disk: true }
    }
}

/// The named layouts: which parts are on.
pub const LAYOUTS: [(&str, Boxes); 4] = [
    ("All", Boxes { cpu: true, mem: true, net: true, gpu: true, hist: true, bat: true, disk: true }),
    ("Processor and memory", Boxes { cpu: true, mem: true, net: false, gpu: false, hist: false, bat: false, disk: false }),
    ("History and processes", Boxes { cpu: false, mem: false, net: false, gpu: false, hist: true, bat: true, disk: false }),
    ("Only processes", Boxes { cpu: false, mem: false, net: false, gpu: false, hist: false, bat: false, disk: false }),
];

/// The presets of the classic design's toolbar. Its disks are lines of the memory box: a preset
/// always has them, and they do not count when one is recognised (nor does the battery).
pub const PRESETS: [(&str, [bool; 5]); 4] = [
    ("all", [true, true, true, true, true]),
    ("cpu+mem", [true, true, false, false, false]),
    ("proc only", [false, false, false, false, false]),
    ("history+proc", [false, false, false, false, true]),
];

/// What the two designs keep apart (no tables: a file that does not know them yet): their tables are not the same, nor what the cores look like,
/// and the classic one shows the battery only when asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    pub screens: Vec<Screen>,
    pub cpu_style: CpuStyle,
    pub bat: bool,
    /// The preset picked last, for its button. Not swapped: it is always the classic one's.
    pub preset: usize,
}

impl Default for Own {
    fn default() -> Self {
        Own { screens: Vec::new(), cpu_style: CpuStyle::Bar, bat: false, preset: 0 }
    }
}

/// How tall the rows of the process list are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Tight,
    #[default]
    Normal,
    Loose,
}

impl Density {
    pub fn row_h(self) -> f32 {
        match self {
            Density::Tight => 20.,
            Density::Normal => 22.,
            Density::Loose => 26.,
        }
    }
}

/// Bumped when old files need more than defaults for new fields; see [`Settings::fix`].
/// 1: the name column comes first, the "I/O" table became "Disk".
const VERSION: u32 = 1;

pub const INTERVALS: [u64; 6] = [100, 250, 500, 1000, 2000, 5000];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 0 in files from before there was one.
    #[serde(default = "u32::default")]
    pub version: u32,
    pub interval_ms: u64,
    pub range: RangeKind,
    pub display: Display,
    pub boxes: Boxes,
    pub cpu_style: CpuStyle,
    /// The processor row of the history shows every core.
    pub every_core: bool,
    /// A theme picked in Setup; `None` follows the shell.
    pub theme: Option<String>,
    pub density: Density,
    pub screens: Vec<Screen>,
    pub screen: usize,
    pub sort: ColId,
    pub invert: bool,
    /// In the file the classic design's. In memory that of the design not on screen
    /// ([`Settings::use_design`] swaps them), so that nobody else has to ask which one it is.
    #[serde(default = "Own::default")]
    pub classic: Own,
    #[serde(skip)]
    design: Design,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: VERSION,
            interval_ms: 1000,
            range: RangeKind::H1,
            display: Display::default(),
            boxes: Boxes::default(),
            cpu_style: CpuStyle::Graph,
            every_core: false,
            theme: None,
            density: Density::Normal,
            screens: default_screens(),
            screen: 0,
            sort: ColId::Cpu,
            invert: false,
            classic: Own { screens: columns::classic_screens(), ..Own::default() },
            design: Design::Lumen,
        }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::store::home().join(".config"));
    base.join("ashd-am/settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        s.fix();
        s
    }

    /// Bring an older file up to date and repair anything a hand edit could break.
    pub fn fix(&mut self) {
        if self.version < 1 {
            // the file is the classic design's own
            self.classic = Own { screens: self.screens.clone(), cpu_style: self.cpu_style, ..Own::default() };
            migrate_screens(&mut self.screens);
            // bars were only what it started with
            if self.cpu_style == CpuStyle::Bar {
                self.cpu_style = CpuStyle::Graph;
            }
        }
        self.version = VERSION;
        let (on, screen) = (self.design, self.screen);
        self.use_design(Design::Lumen);
        if self.screens.is_empty() {
            self.screens = default_screens();
        }
        for sc in &mut self.screens {
            normalize(&mut sc.cols);
        }
        if self.classic.screens.is_empty() {
            self.classic.screens = columns::to_classic(&self.screens);
        }
        for sc in &mut self.classic.screens {
            normalize_last(&mut sc.cols);
        }
        self.classic.preset %= PRESETS.len();
        self.use_design(on);
        self.screen = screen;
        self.screen = self.screen.min(self.screens.len() - 1);
        if !INTERVALS.contains(&self.interval_ms) {
            self.interval_ms = 1000;
        }
    }

    pub fn design(&self) -> Design {
        self.design
    }

    /// Take the tables, the look of the cores and the battery part of a design.
    pub fn use_design(&mut self, d: Design) {
        if self.design == d {
            return;
        }
        self.design = d;
        std::mem::swap(&mut self.screens, &mut self.classic.screens);
        std::mem::swap(&mut self.cpu_style, &mut self.classic.cpu_style);
        std::mem::swap(&mut self.boxes.bat, &mut self.classic.bat);
        self.screen = self.screen.min(self.screens.len().saturating_sub(1));
    }

    /// The parts were chosen elsewhere (in the other design, by a layout): if they are one of the
    /// presets, the classic toolbar names it. Parts switched one by one leave the name alone.
    pub fn match_preset(&mut self) {
        let b = self.boxes;
        if let Some(i) = PRESETS.iter().position(|p| p.1 == [b.cpu, b.mem, b.net, b.gpu, b.hist]) {
            self.classic.preset = i;
        }
    }

    pub fn set_preset(&mut self, i: usize) {
        self.classic.preset = i % PRESETS.len();
        let [cpu, mem, net, gpu, hist] = PRESETS[self.classic.preset].1;
        self.boxes = Boxes { cpu, mem, net, gpu, hist, disk: true, bat: self.boxes.bat };
    }

    /// The template for a new table of this design.
    pub fn new_table(&self, n: usize) -> Screen {
        match self.design {
            Design::Lumen => columns::new_screen(n),
            Design::Classic => Screen { name: format!("Screen {n}"), cols: vec![ColId::Pid, ColId::User, ColId::Cpu, ColId::Mem, ColId::Gpu, ColId::Net, ColId::Cmd] },
        }
    }

    /// The layout ([`LAYOUTS`]) these parts make, `None` for one of the user's own. The battery
    /// does not count: most machines have none.
    pub fn layout(&self) -> Option<usize> {
        LAYOUTS.iter().position(|(_, b)| Boxes { bat: self.boxes.bat, ..*b } == self.boxes)
    }

    /// The theme picked in Setup, if it still exists.
    pub fn own_theme(&self) -> Option<crate::theme::ThemeName> {
        self.theme.as_deref().and_then(crate::theme::ThemeName::from_label)
    }

    pub fn to_json(&self) -> String {
        if self.design == Design::Classic {
            let mut s = self.clone();
            s.use_design(Design::Lumen);
            return s.to_json();
        }
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn cols(&self) -> &[ColId] {
        &self.screens[self.screen.min(self.screens.len() - 1)].cols
    }

    pub fn interval_step(&mut self, dir: i32) {
        let i = INTERVALS.iter().position(|v| *v == self.interval_ms).unwrap_or(3) as i32;
        self.interval_ms = INTERVALS[(i + dir).clamp(0, INTERVALS.len() as i32 - 1) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::classic_screens;

    #[test]
    fn round_trip_and_repair() {
        let mut s = Settings { interval_ms: 250, range: RangeKind::M5, ..Default::default() };
        s.display.toggle("path");
        s.screens[0].cols.retain(|c| *c != ColId::Cmd);
        let j = s.to_json();
        let mut back: Settings = serde_json::from_str(&j).unwrap();
        back.fix();
        assert_eq!(back.range, RangeKind::M5);
        assert!(!back.display.path);
        assert_eq!(back.screens[0].cols[0], ColId::Cmd);
        let mut bad: Settings = serde_json::from_str(r#"{"interval_ms": 7, "screens": [], "screen": 9}"#).unwrap();
        bad.fix();
        assert_eq!(bad.interval_ms, 1000);
        assert_eq!(bad.screens.len(), 2);
        assert_eq!(bad.screen, 1);
        // settings saved before the battery box existed: it is on
        let old: Settings = serde_json::from_str(r#"{"boxes": {"cpu": true, "mem": false, "net": true, "gpu": true, "hist": true}}"#).unwrap();
        assert!(old.boxes.bat && old.boxes.disk && !old.boxes.mem);
    }

    #[test]
    fn a_file_from_before_lumen_loads() {
        let mut s: Settings = serde_json::from_str(
            r#"{"interval_ms": 500, "range": "24h", "preset": 2, "cpu_style": "graph", "display": {"tree": false},
                "screens": [{"name": "Main", "cols": ["pid","user","pri","ni","virt","res","shr","s","cpu","graph","mem","time","cmd"]},
                            {"name": "I/O", "cols": ["pid","user","iop","iorate","ior","iow","iowait","cmd"]},
                            {"name": "Mine", "cols": ["cpu","pid","cmd"]}],
                "screen": 1, "sort": "iorate", "invert": true}"#,
        )
        .unwrap();
        assert_eq!(s.version, 0);
        s.fix();
        assert_eq!((s.version, s.interval_ms, s.range, s.screen, s.sort, s.invert), (VERSION, 500, RangeKind::H24, 1, ColId::IoRate, true));
        assert_eq!(s.screens[..2], default_screens()[..]);
        assert_eq!(s.screens[2].cols, [ColId::Cmd, ColId::Cpu, ColId::Pid]);
        assert!(!s.display.tree && s.display.path);
        // once migrated, a table set back to the old columns by hand stays
        s.screens[0].name = "I/O".into();
        let mut again: Settings = serde_json::from_str(&s.to_json()).unwrap();
        again.fix();
        assert_eq!(again.screens, s.screens);
    }

    #[test]
    fn each_design_keeps_its_own_tables() {
        // Lumen's file: the classic design starts with its own two tables, bars and no battery
        let mut s: Settings = serde_json::from_str(r#"{"version": 1, "screen": 2, "cpu_style": "graph"}"#).unwrap();
        s.screens.push(Screen { name: "Mine".into(), cols: vec![ColId::Cmd, ColId::Pid] });
        s.fix();
        let lumen = s.clone();
        s.use_design(Design::Classic);
        assert_eq!(s.screens[..2], classic_screens()[..]);
        assert_eq!((&s.screens[2].cols[..], s.cpu_style, s.boxes.bat, s.screen), (&[ColId::Pid, ColId::Cmd][..], CpuStyle::Bar, false, 2));
        // repaired and saved while the classic one is on, the file stays Lumen's
        s.screens[0].cols = vec![ColId::Cmd, ColId::Cpu];
        s.fix();
        assert_eq!(s.screens[0].cols, [ColId::Cpu, ColId::Cmd]);
        let mut back: Settings = serde_json::from_str(&s.to_json()).unwrap();
        back.fix();
        assert_eq!((back.design(), &back.screens, back.cpu_style, back.boxes), (Design::Lumen, &lumen.screens, CpuStyle::Graph, lumen.boxes));
        back.use_design(Design::Classic);
        assert_eq!(back.screens, s.screens);
    }

    #[test]
    fn a_file_from_before_lumen_is_the_classic_design_s_own() {
        let mut s: Settings = serde_json::from_str(r#"{"cpu_style": "text", "screens": [{"name": "Main", "cols": ["cpu","pid","cmd"]}]}"#).unwrap();
        s.fix();
        s.use_design(Design::Classic);
        assert_eq!((&s.screens[0].cols[..], s.cpu_style), (&[ColId::Cpu, ColId::Pid, ColId::Cmd][..], CpuStyle::Text));
    }

    #[test]
    fn presets_of_the_classic_toolbar() {
        let mut s = Settings::default();
        s.use_design(Design::Classic);
        assert_eq!(s.classic.preset, 0);
        s.set_preset(1);
        assert!(s.boxes.mem && s.boxes.disk && !s.boxes.hist && !s.boxes.bat);
        s.boxes.cpu = false;
        s.match_preset();
        assert_eq!(s.classic.preset, 1, "none of them: the last one");
        s.boxes = LAYOUTS[2].1;
        s.match_preset();
        assert_eq!(s.classic.preset, 3, "the battery and the disks do not count");
    }

    #[test]
    fn setup_choices_survive_a_restart() {
        // a file from before they existed
        let old: Settings = serde_json::from_str(r#"{"display": {"tree": false}}"#).unwrap();
        assert!(old.display.watts && !old.display.sum && !old.display.shadow && !old.every_core);
        assert_eq!((old.density, old.own_theme()), (Density::Normal, None));
        let mut s = Settings { density: Density::Loose, every_core: true, theme: Some("ash".into()), ..Default::default() };
        for (id, _, _) in DISPLAY_OPTS {
            s.display.toggle(id);
        }
        let mut back: Settings = serde_json::from_str(&s.to_json()).unwrap();
        back.fix();
        assert_eq!(back, s);
        assert_eq!(back.own_theme(), Some(crate::theme::ThemeName::Ash));
        back.theme = Some("moss".into());
        assert_eq!(back.own_theme(), None, "a theme that is gone: like the shell");
    }

    #[test]
    fn layouts_by_their_parts() {
        let mut s = Settings::default();
        assert_eq!(s.layout(), Some(0));
        s.boxes.bat = false;
        assert_eq!(s.layout(), Some(0), "the battery does not count");
        s.boxes.net = false;
        assert_eq!(s.layout(), None);
        s.boxes = LAYOUTS[3].1;
        assert_eq!(s.layout(), Some(3));
        s.boxes.disk = true;
        assert_eq!(s.layout(), None);
    }

    #[test]
    fn ranges_and_intervals() {
        assert_eq!(RangeKind::H24.wider(), RangeKind::D7);
        assert_eq!(RangeKind::D7.wider(), RangeKind::D7);
        assert_eq!(RangeKind::M5.narrower(), RangeKind::M5);
        assert_eq!(RangeKind::H1.grid(), (120, 30.0));
        let mut s = Settings::default();
        s.interval_step(-1);
        assert_eq!(s.interval_ms, 500);
        s.interval_step(10);
        assert_eq!(s.interval_ms, 5000);
        for (id, _, _) in DISPLAY_OPTS {
            let mut d = Display::default();
            let before = d.get(id);
            d.toggle(id);
            assert_ne!(before, d.get(id), "{id}");
        }
    }
}
