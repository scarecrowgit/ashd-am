//! Chart painting on GPUI canvases: polylines and filled areas over a series where NaN
//! means "no data" (the line breaks there).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, point, prelude::*, px};

/// Vertical layout of a chart inside its canvas: the plot occupies `top..top+height`.
#[derive(Clone, Copy)]
pub struct Plot {
    pub top: f32,
    pub height: f32,
}

fn points(b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot) -> Vec<Option<Point<Pixels>>> {
    let n = vals.len();
    let w = f32::from(b.size.width);
    let max = if max > 0.0 && max.is_finite() { max } else { 1.0 };
    vals.iter()
        .enumerate()
        .map(|(i, v)| {
            if !v.is_finite() {
                return None;
            }
            let x = if n > 1 { i as f32 / (n - 1) as f32 * w } else { 0.0 };
            let y = plot.top + plot.height - (v / max).clamp(0.0, 1.0) * plot.height;
            Some(point(b.origin.x + px(x), b.origin.y + px(y)))
        })
        .collect()
}

fn segments(pts: &[Option<Point<Pixels>>]) -> Vec<Vec<Point<Pixels>>> {
    let mut out: Vec<Vec<Point<Pixels>>> = Vec::new();
    let mut cur: Vec<Point<Pixels>> = Vec::new();
    for p in pts {
        match p {
            Some(p) => cur.push(*p),
            None => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn line(window: &mut Window, b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot, color: Hsla, width: f32) {
    for seg in segments(&points(b, vals, max, plot)) {
        let seg = if seg.len() == 1 { vec![seg[0], point(seg[0].x + px(1.5), seg[0].y)] } else { seg };
        let mut pb = PathBuilder::stroke(px(width));
        pb.move_to(seg[0]);
        for p in &seg[1..] {
            pb.line_to(*p);
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

pub fn area(window: &mut Window, b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot, color: Hsla) {
    let bottom = b.origin.y + px(plot.top + plot.height);
    for seg in segments(&points(b, vals, max, plot)) {
        if seg.len() < 2 {
            continue;
        }
        let mut pb = PathBuilder::fill();
        pb.move_to(point(seg[0].x, bottom));
        for p in &seg {
            pb.line_to(*p);
        }
        pb.line_to(point(seg[seg.len() - 1].x, bottom));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

pub fn hline(window: &mut Window, b: &Bounds<Pixels>, y: f32, color: Hsla, dashed: bool) {
    let mut pb = PathBuilder::stroke(px(1.));
    if dashed {
        pb = pb.dash_array(&[px(2.), px(4.)]);
    }
    pb.move_to(point(b.origin.x, b.origin.y + px(y)));
    pb.line_to(point(b.origin.x + b.size.width, b.origin.y + px(y)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// A dashed 1px segment between two points given as (fraction of the width, y in px),
/// clipped to the bounds horizontally.
pub fn dashed(window: &mut Window, b: &Bounds<Pixels>, p0: (f32, f32), p1: (f32, f32), color: Hsla) {
    let w = f32::from(b.size.width);
    let (mut a, mut c) = (p0, p1);
    if c.0 <= a.0 || c.0 < 0.0 || a.0 > 1.0 {
        return;
    }
    let lerp = |x: f32| p0.1 + (p1.1 - p0.1) * ((x - p0.0) / (p1.0 - p0.0));
    if a.0 < 0.0 {
        a = (0.0, lerp(0.0));
    }
    if c.0 > 1.0 {
        c = (1.0, lerp(1.0));
    }
    let mut pb = PathBuilder::stroke(px(1.2)).dash_array(&[px(3.), px(3.)]);
    pb.move_to(point(b.origin.x + px(a.0 * w), b.origin.y + px(a.1)));
    pb.line_to(point(b.origin.x + px(c.0 * w), b.origin.y + px(c.1)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// A 1px vertical marker at fraction `f` of the width.
pub fn vline(window: &mut Window, b: &Bounds<Pixels>, f: f32, color: Hsla) {
    let x = b.origin.x + b.size.width * f.clamp(0.0, 1.0);
    window.paint_quad(gpui::fill(Bounds { origin: point(x, b.origin.y), size: gpui::size(px(1.), b.size.height) }, color));
}

/// Max of the finite values (≥ `floor`).
pub fn max_of(vals: &[f32], floor: f32) -> f32 {
    vals.iter().copied().filter(|v| v.is_finite()).fold(floor, f32::max)
}

/// A canvas that only records its bounds (for mouse hit maths).
pub fn bounds_probe(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()
}

/// Fraction 0..1 of `x` across the probed bounds.
pub fn frac_x(cell: &Rc<Cell<Option<Bounds<Pixels>>>>, x: Pixels) -> Option<f32> {
    let b = cell.get()?;
    let w = f32::from(b.size.width);
    if w <= 0.0 {
        return None;
    }
    Some((f32::from(x - b.origin.x) / w).clamp(0.0, 1.0))
}

// loads: the old meter boxes were the last to use it
#[allow(dead_code)]
/// A simple sparkline element of fixed height: `series` scaled to `max`, accent at `cursor`.
pub fn sparkline(vals: Vec<f32>, max: f32, h: f32, color: Hsla, width: f32, cursor: Option<(f32, Hsla)>) -> impl IntoElement {
    sparkline_canvas(vals, max, color, width, cursor).w_full().h(px(h)).flex_none()
}

// loads: the old meter boxes were the last to use it
#[allow(dead_code)]
/// A sparkline that takes whatever height its flex column leaves (at least `min_h`), so a
/// box that is too short shrinks the chart instead of the chart painting over the text.
pub fn sparkline_fill(vals: Vec<f32>, max: f32, min_h: f32, color: Hsla, width: f32, cursor: Option<(f32, Hsla)>) -> impl IntoElement {
    sparkline_canvas(vals, max, color, width, cursor).w_full().flex_1().min_h(px(min_h))
}

// loads: the old meter boxes were the last to use it
#[allow(dead_code)]
/// The plot is laid out from the canvas's real bounds, never from a requested height.
fn sparkline_canvas(vals: Vec<f32>, max: f32, color: Hsla, width: f32, cursor: Option<(f32, Hsla)>) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let h = f32::from(b.size.height);
            if h < 3.0 {
                return;
            }
            line(window, &b, &vals, max, Plot { top: 1.0, height: h - 2.0 }, color, width);
            if let Some((f, c)) = cursor {
                vline(window, &b, f, c);
            }
        },
    )
}
