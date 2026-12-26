//! How strict the small elements of the Lumen design are drawn: their corners and icons.
//!
//! `ASHD_STRICT=0|1|2` is read once at the start, the same switch as in the shell: 0 is the
//! design with its first, round corners, 1 tighter, 2 (also when unset) strict. Round at every
//! level: the mark of "one of several" (a tick box is square), points of light up to 8 px, and
//! what is a circle by itself (the lens of the search icon).

use std::sync::OnceLock;

use gpui::{Pixels, px};

fn parse(v: Option<&str>) -> usize {
    match v.map(str::trim) {
        Some("0") => 0,
        Some("1") => 1,
        _ => 2,
    }
}

pub fn level() -> usize {
    static LEVEL: OnceLock<usize> = OnceLock::new();
    *LEVEL.get_or_init(|| parse(std::env::var("ASHD_STRICT").ok().as_deref()))
}

/// The value of the present level.
fn by(v: [f32; 3]) -> Pixels {
    px(v[level()])
}

/// Dialogs.
pub fn dialog() -> Pixels {
    by([14., 8., 4.])
}
/// Dropdowns.
pub fn menu() -> Pixels {
    by([10., 8., 4.])
}
/// The frame of a pick, the large buttons of a dialog.
pub fn control() -> Pixels {
    by([10., 6., 2.])
}
/// Buttons, the lines of a menu, the frame of the small segmented controls.
pub fn button() -> Pixels {
    by([8., 4., 2.])
}
/// Quiet text buttons, numbered cells, tooltips.
pub fn small() -> Pixels {
    by([5., 4., 2.])
}
/// Key caps.
pub fn key() -> Pixels {
    by([5., 3., 0.])
}
/// A cell of a pick.
pub fn segment() -> Pixels {
    by([7., 3., 0.])
}
/// A cell of a small segmented control.
pub fn small_segment() -> Pixels {
    by([6., 3., 0.])
}
/// The switch and its knob.
pub fn track() -> Pixels {
    by([10., 4., 0.])
}
pub fn knob() -> Pixels {
    by([8., 2., 0.])
}
/// A tick box.
pub fn tick() -> Pixels {
    by([4., 2., 0.])
}
/// The parts of a whole: the two outer ends, the corners between the parts.
pub fn share_end() -> Pixels {
    by([3., 1., 0.])
}
pub fn share_inner() -> Pixels {
    by([1., 1., 0.])
}
/// The ring of the arrows around what has no corners of its own: a picture, a link.
pub fn bare() -> Pixels {
    by([2., 2., 0.])
}
/// The ring of the arrows, 4 px around a control with the corners `r`.
pub fn ring(r: Pixels) -> Pixels {
    if level() == 2 { r } else { r + px(4.) }
}

/// The file of an icon at the present level: `icons/x.svg` names them all.
pub fn icon_file(path: &str) -> Option<String> {
    let name = path.strip_prefix("icons/")?;
    (level() > 0).then(|| format!("icons-{}/{name}", level()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;

    #[test]
    fn strict_unless_told_otherwise() {
        assert_eq!([None, Some("0"), Some("1"), Some("2"), Some(""), Some("round")].map(parse), [2, 0, 1, 2, 2, 2]);
    }

    #[test]
    fn every_icon_has_its_stricter_copies() {
        let icons = |dir: &str| {
            let mut v: Vec<String> = Assets::iter().filter_map(|p| p.strip_prefix(dir).map(str::to_string)).collect();
            v.sort();
            v
        };
        let all = icons("icons/");
        assert!(!all.is_empty());
        assert_eq!((&icons("icons-1/"), &icons("icons-2/")), (&all, &all));
        for name in all {
            let f = Assets::get(&format!("icons-2/{name}")).unwrap();
            let s = std::str::from_utf8(&f.data).unwrap();
            assert!(s.contains(r#"stroke-linecap="square" stroke-linejoin="miter""#) && !s.contains("round") && !s.contains(" rx="), "{name}");
        }
    }
}
