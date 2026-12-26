//! The rice theme: palettes from the embedded copy of ashd's `tokens.json`, chosen with
//! `--theme` or by the shell's `$XDG_STATE_HOME/ashd/theme` (watched; a change re-themes
//! the window). Views read `theme(cx)`, never hex literals.

use std::path::PathBuf;

use gpui::{App, Global, Hsla, SharedString, rgb};
use serde_json::Value;

const TOKENS: &str = include_str!("../assets/tokens.json");

/// The two layouts of the window. It is a property of the theme: Ash looks as it did before
/// Lumen (`app/classic`), and behaves like Lumen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Design {
    #[default]
    Lumen,
    Classic,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeName {
    Ash,
    Lumen,
}

impl ThemeName {
    pub const ALL: [ThemeName; 2] = [Self::Lumen, Self::Ash];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ash => "ash",
            Self::Lumen => "lumen",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ash => "Ash",
            Self::Lumen => "Lumen",
        }
    }

    /// How the window is drawn in it.
    pub fn design(self) -> Design {
        match self {
            Self::Ash => Design::Classic,
            Self::Lumen => Design::Lumen,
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
    /// Secondary text (the tokens' comment grey).
    pub subtle: u32,
    /// The five load colours; a theme without a `prism` uses its accent and status colours.
    pub prism: [u32; 5],
    pub sans: String,
    pub mono: String,
}

fn hex(v: &Value) -> Option<u32> {
    u32::from_str_radix(v.as_str()?.trim_start_matches('#'), 16).ok()
}

pub fn palette(name: ThemeName) -> Palette {
    let all: Value = serde_json::from_str(TOKENS).expect("embedded tokens.json");
    let t = &all["themes"][name.label()];
    let c = &t["color"];
    let g = |k: &str| hex(&c[k]).unwrap_or(0xff00ff);
    let mut prism = [g("accent"), g("info"), g("ok"), g("warn"), g("err")];
    for (slot, v) in prism.iter_mut().zip(t["prism"].as_array().into_iter().flatten()) {
        *slot = hex(v).unwrap_or(*slot);
    }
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
        subtle: g("syn-comment"),
        prism,
        sans: t["font"]["sans"].as_str().unwrap_or("Inter").to_string(),
        mono: t["font"]["mono"].as_str().unwrap_or("JetBrains Mono").to_string(),
    }
}

/// Linear mix of two 0xRRGGBB colours, `t` towards `b`.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    let m = |s: u32| ((ch(a, s) + (ch(b, s) - ch(a, s)) * t).round().clamp(0.0, 255.0) as u32) << s;
    m(16) | m(8) | m(0)
}

fn line_3(line_2: u32, subtle: u32) -> u32 {
    mix(line_2, subtle, 0.5366)
}

/// The roles the views use, each list from the strongest to the quietest.
/// Text: `strong` (headings, the chosen thing), `fg`, `fg_muted`, `subtle`.
/// Surfaces: `surface_2` (a tagged row), `surface` (cards, menus, a hovered row), `bg` (the page).
/// Lines: `line_3` (tree rails, job lines), `line_2` (borders of controls, empty meters),
/// `line` (hairlines, and the background of what is pressed or selected).
#[derive(Clone)]
pub struct Theme {
    pub name: ThemeName,
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface_2: Hsla,
    pub line: Hsla,
    pub line_2: Hsla,
    pub line_3: Hsla,
    pub strong: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub subtle: Hsla,
    /// Processor, memory, network, graphics, disks. Colour is always a load, never a state.
    pub prism: [Hsla; 5],
    pub accent: Hsla,
    pub on_accent: Hsla,
    /// The classic design's: states, and three greys (tree lines and total lines, the last
    /// parts of a meter, the area under a curve).
    pub ok: Hsla,
    pub warn: Hsla,
    pub err: Hsla,
    pub info: Hsla,
    pub ctx: Hsla,
    pub dim: Hsla,
    pub area: Hsla,
    pub font_sans: SharedString,
    pub font_mono: SharedString,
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
        // Ash's frame is its hairline: its control borders need a step of their own
        let line_2 = if p.frame == p.line { mix(p.line, p.fg_muted, 0.14) } else { p.frame };
        Theme {
            name,
            bg: c(p.bg),
            surface: c(p.surface),
            surface_2: c(p.surface_2),
            line: c(p.line),
            line_2: c(line_2),
            line_3: c(line_3(line_2, p.subtle)),
            strong: c(if name == ThemeName::Lumen { p.accent } else { p.fg }),
            fg: c(p.fg),
            fg_muted: c(p.fg_muted),
            subtle: c(p.subtle),
            prism: p.prism.map(c),
            accent: c(p.accent),
            on_accent: c(p.on_accent),
            ok: c(p.ok),
            warn: c(p.warn),
            err: c(p.err),
            info: c(p.info),
            ctx: c(mix(p.fg_muted, p.bg, 0.2)),
            dim: c(mix(p.line, p.fg_muted, 0.3)),
            area: c(mix(p.surface, p.line, 0.6)),
            font_sans: p.sans.into(),
            font_mono: p.mono.into(),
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
        assert_eq!((lumen.accent, lumen.bg, lumen.frame, lumen.subtle), (0xFFFFFF, 0x0A0A0A, 0x2E2E2E, 0x808080));
        assert_eq!(lumen.prism, [0x9B87F5, 0x5B9DFF, 0x4FD1B5, 0xF2C14E, 0xFF6B5B]);
        assert_eq!(line_3(lumen.frame, lumen.subtle), 0x5A5A5A);
        let ash = palette(ThemeName::Ash);
        assert_eq!(ash.prism, [ash.accent, ash.info, ash.ok, ash.warn, ash.err]);
        assert_eq!(ThemeName::from_label("lumen"), Some(ThemeName::Lumen));
        assert_eq!(ThemeName::from_label("dusk"), None);
        assert_eq!(ThemeName::from_label(" Ash\n"), Some(ThemeName::Ash));
        // themes that are gone: the shell's file may still name one
        assert_eq!(ThemeName::from_label("moss"), None);
    }
}
