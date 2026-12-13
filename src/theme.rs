//! The rice theme: palettes from the embedded copy of ashd's `tokens.json`, chosen with
//! `--theme` or by the shell's `$XDG_STATE_HOME/ashd/theme` (watched; a change re-themes
//! the window). Views read `theme(cx)`, never hex literals.

use std::path::PathBuf;

use gpui::{App, Global, Hsla, Pixels, SharedString, px, rgb};
use serde_json::Value;

const TOKENS: &str = include_str!("../assets/tokens.json");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeName {
    Ash,
    Ink,
    Midnight,
    Moss,
    Lumen,
}

impl ThemeName {
    pub const ALL: [ThemeName; 5] = [Self::Ash, Self::Ink, Self::Midnight, Self::Moss, Self::Lumen];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ash => "ash",
            Self::Ink => "ink",
            Self::Midnight => "midnight",
            Self::Moss => "moss",
            Self::Lumen => "lumen",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ash => "Ash",
            Self::Ink => "Ink",
            Self::Midnight => "Midnight",
            Self::Moss => "Moss",
            Self::Lumen => "Lumen",
        }
    }

    pub fn from_label(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|t| t.label() == s)
    }
}

/// Raw palette values (0xRRGGBB) — the testable half.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub bg: u32,
    pub surface: u32,
    pub surface_2: u32,
    pub line: u32,
    pub frame: u32,
    pub fg: u32,
    pub fg_muted: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub ok: u32,
    pub warn: u32,
    pub err: u32,
    pub info: u32,
    pub sans: String,
    pub mono: String,
    pub radius: [f32; 3],
}

fn hex(v: &Value) -> Option<u32> {
    u32::from_str_radix(v.as_str()?.trim_start_matches('#'), 16).ok()
}

fn pxv(v: &Value) -> f32 {
    v.as_str().and_then(|s| s.trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

pub fn palette(name: ThemeName) -> Palette {
    let all: Value = serde_json::from_str(TOKENS).expect("embedded tokens.json");
    let t = &all["themes"][name.label()];
    let c = &t["color"];
    let g = |k: &str| hex(&c[k]).unwrap_or(0xff00ff);
    Palette {
        bg: g("bg"),
        surface: g("surface"),
        surface_2: g("surface-2"),
        line: g("line"),
        frame: g("frame"),
        fg: g("fg"),
        fg_muted: g("fg-muted"),
        accent: g("accent"),
        on_accent: g("on-accent"),
        ok: g("ok"),
        warn: g("warn"),
        err: g("err"),
        info: g("info"),
        sans: t["font"]["sans"].as_str().unwrap_or("Inter").to_string(),
        mono: t["font"]["mono"].as_str().unwrap_or("JetBrains Mono").to_string(),
        radius: [pxv(&t["radius"]["panel"]), pxv(&t["radius"]["window"]), pxv(&t["radius"]["control"])],
    }
}

/// Linear mix of two 0xRRGGBB colours, `t` towards `b`.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    let m = |s: u32| ((ch(a, s) + (ch(b, s) - ch(a, s)) * t).round().clamp(0.0, 255.0) as u32) << s;
    m(16) | m(8) | m(0)
}

#[derive(Clone)]
pub struct Theme {
    pub name: ThemeName,
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface_2: Hsla,
    pub line: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    /// The mock's #7A776F: tree lines, total lines on the charts, "nice".
    pub ctx: Hsla,
    /// The mock's #4A4842: "irq"/"cache" segments.
    pub dim: Hsla,
    /// The mock's #22221E: area under the history charts.
    pub area: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub err: Hsla,
    pub info: Hsla,
    pub font_sans: SharedString,
    pub font_mono: SharedString,
    pub radius: Pixels,
}

impl Global for Theme {}

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Theme {
    pub fn get(name: ThemeName) -> Theme {
        let p = palette(name);
        Theme {
            name,
            bg: c(p.bg),
            surface: c(p.surface),
            surface_2: c(p.surface_2),
            line: c(p.line),
            fg: c(p.fg),
            fg_muted: c(p.fg_muted),
            ctx: c(mix(p.fg_muted, p.bg, 0.2)),
            dim: c(mix(p.line, p.fg_muted, 0.3)),
            area: c(mix(p.surface, p.line, 0.6)),
            accent: c(p.accent),
            on_accent: c(p.on_accent),
            ok: c(p.ok),
            warn: c(p.warn),
            err: c(p.err),
            info: c(p.info),
            font_sans: p.sans.into(),
            font_mono: p.mono.into(),
            radius: px(p.radius[2]),
        }
    }

    /// With font families swapped for installed ones (`JetBrains Mono` → its Nerd Font …).
    pub fn resolved(name: ThemeName, cx: &App) -> Theme {
        let mut theme = Self::get(name);
        let installed = cx.text_system().all_font_names();
        let pick = |wanted: &SharedString, fallbacks: &[&str]| -> SharedString {
            let has = |n: &str| installed.iter().any(|f| f.eq_ignore_ascii_case(n));
            let squashed = wanted.replace(' ', "");
            std::iter::once(wanted.to_string())
                .chain([format!("{squashed} Nerd Font"), format!("{squashed} NF"), squashed.clone()])
                .chain(fallbacks.iter().map(|s| s.to_string()))
                .find(|n| has(n))
                .map(SharedString::from)
                .unwrap_or_else(|| wanted.clone())
        };
        theme.font_mono = pick(
            &theme.font_mono,
            &["JetBrains Mono", "JetBrainsMono Nerd Font", "Geist Mono", "IBM Plex Mono", "DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"],
        );
        theme.font_sans = pick(&theme.font_sans, &["Inter", "Inter Variable", "Geist", "IBM Plex Sans", "Noto Sans", "DejaVu Sans", "Cantarell"]);
        theme
    }
}

/// `$XDG_STATE_HOME/ashd/theme` — the shell writes the current theme name there.
pub fn state_file() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::store::home().join(".local/state"));
    base.join("ashd/theme")
}

pub fn read_state_theme() -> Option<ThemeName> {
    std::fs::read_to_string(state_file()).ok().and_then(|s| ThemeName::from_label(&s))
}

/// `color` at `a` opacity.
pub fn alpha(color: Hsla, a: f32) -> Hsla {
    Hsla { a, ..color }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ash_matches_the_mock() {
        let p = palette(ThemeName::Ash);
        assert_eq!((p.bg, p.surface, p.surface_2, p.line), (0x111110, 0x161615, 0x1B1B19, 0x2A2A27));
        assert_eq!((p.fg, p.fg_muted, p.accent), (0xDAD7CF, 0x96938B, 0xE0A458));
        assert_eq!((p.ok, p.warn, p.err, p.info), (0x9DBF86, 0xE6C25A, 0xE07A62, 0x8DB0D6));
        assert_eq!(p.mono, "JetBrains Mono");
        // derived greys land within a few steps of the mock's literals
        let near = |a: u32, b: u32| (0..3).all(|i| (((a >> (i * 8)) & 0xff) as i32 - ((b >> (i * 8)) & 0xff) as i32).abs() <= 3);
        assert!(near(mix(p.fg_muted, p.bg, 0.2), 0x7A776F));
        assert!(near(mix(p.line, p.fg_muted, 0.3), 0x4A4842));
        assert!(near(mix(p.surface, p.line, 0.6), 0x22221E));
    }

    #[test]
    fn every_theme_parses() {
        for t in ThemeName::ALL {
            let p = palette(t);
            assert_ne!(p.bg, 0xff00ff, "{t:?}");
            assert_ne!(p.accent, 0xff00ff, "{t:?}");
        }
        let lumen = palette(ThemeName::Lumen);
        assert_eq!((lumen.radius, lumen.accent, lumen.bg), ([0.0, 0.0, 0.0], 0xFFFFFF, 0x0A0A0A));
        assert_eq!(ThemeName::from_label("lumen"), Some(ThemeName::Lumen));
        assert_eq!(ThemeName::from_label("dusk"), None);
        assert_eq!(ThemeName::from_label(" Moss\n"), Some(ThemeName::Moss));
    }
}
