//! Chart painting on GPUI canvases: polylines and filled areas over a series where NaN
//! means "no data" (the line breaks there).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, Hsla, Path, PathBuilder, Pixels, Point, Rgba, Window, canvas, linear_color_stop, linear_gradient, point, prelude::*, px};

/// Vertical layout of a chart inside its canvas: the plot occupies `top..top+height`.
#[derive(Clone, Copy)]
pub struct Plot {
    pub top: f32,
    pub height: f32,
}

impl Plot {
    /// Where `v` lies under the top of the canvas.
    pub fn y(self, v: f32, max: f32) -> f32 {
        let max = if max > 0.0 && max.is_finite() { max } else { 1.0 };
        self.top + self.height - (v / max).clamp(0.0, 1.0) * self.height
    }
}

fn points(b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot) -> Vec<Option<Point<Pixels>>> {
    let n = vals.len();
    let w = f32::from(b.size.width);
    vals.iter()
        .enumerate()
        .map(|(i, v)| {
            if !v.is_finite() {
                return None;
            }
            let x = if n > 1 { i as f32 / (n - 1) as f32 * w } else { 0.0 };
            Some(point(b.origin.x + px(x), b.origin.y + px(plot.y(*v, max))))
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

/// A polyline; a single point becomes a short dash.
fn stroke(seg: &[Point<Pixels>], width: f32) -> Option<Path<Pixels>> {
    let mut pb = PathBuilder::stroke(px(width));
    pb.move_to(seg[0]);
    for p in &seg[1..] {
        pb.line_to(*p);
    }
    if seg.len() == 1 {
        pb.line_to(point(seg[0].x + px(1.5), seg[0].y));
    }
    pb.build().ok()
}

pub fn line(window: &mut Window, b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot, color: Hsla, width: f32) {
    for seg in segments(&points(b, vals, max, plot)) {
        if let Some(path) = stroke(&seg, width) {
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

/// `color` at `a` over `bg`, opaque: where the pieces of a stroke meet, a see-through colour
/// would show the joints.
pub fn over(bg: Hsla, color: Hsla, a: f32) -> Hsla {
    let (b, c) = (Rgba::from(bg), Rgba::from(color));
    let m = |x: f32, y: f32| x + (y - x) * a;
    Rgba { r: m(b.r, c.r), g: m(b.g, c.g), b: m(b.b, c.b), a: 1.0 }.into()
}

/// How a line of light looks at `x` (0..1 of the way to the cursor): dim on the left, full there.
fn glow(bg: Hsla, color: Hsla, x: f32) -> Hsla {
    over(bg, color, 0.3 + 0.7 * x.clamp(0.0, 1.0))
}

/// A line that brightens from the left edge to `cut` (a fraction of the width: the cursor).
pub fn lit_line(window: &mut Window, b: &Bounds<Pixels>, vals: &[f32], max: f32, plot: Plot, (color, bg): (Hsla, Hsla), width: f32, cut: f32) {
    let reach = (f32::from(b.size.width) * cut).max(1.0);
    for seg in segments(&points(b, vals, max, plot)) {
        let at = |p: Point<Pixels>| f32::from(p.x - b.origin.x) / reach;
        let ends = (glow(bg, color, at(seg[0])), glow(bg, color, at(seg[seg.len() - 1])));
        if let Some(path) = stroke(&seg, width) {
            window.paint_path(path, linear_gradient(90., linear_color_stop(ends.0, 0.), linear_color_stop(ends.1, 1.)));
        }
    }
}

/// How strong the light of a core is at `v` %: its opacity, `None` for an idle one.
pub fn core_light(v: f32) -> Option<f32> {
    const STEPS: [(f32, f32); 6] = [(3., 0.09), (8., 0.18), (16., 0.3), (32., 0.48), (60., 0.72), (86., 0.95)];
    STEPS.iter().rev().find(|(from, _)| v >= *from).map(|(_, light)| *light)
}

/// The height of a plot with one line per core, when `h` is what it should have: a core needs
/// at least a pixel.
pub fn cores_height(h: f32, cores: usize) -> f32 {
    h.max(cores as f32 + 1.0)
}

/// Every core over time, a line of light each: the first at the top, all of one thickness.
/// `color` up to bucket `idx`, `rest` after it.
pub fn cores(window: &mut Window, b: &Bounds<Pixels>, cores: &[Vec<f32>], idx: usize, color: Hsla, rest: Hsla) {
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let pitch = (h / cores.len().max(1) as f32).floor().max(1.0);
    let thick = (pitch * 0.667).round().max(1.0);
    let top = (h - pitch * cores.len() as f32).max(0.0).floor();
    for (c, vals) in cores.iter().enumerate() {
        let n = vals.len();
        let x = |i: usize| (i as f32 / n as f32 * w).round();
        // neighbours of one strength are one quad
        let look = |i: usize| core_light(vals[i]).map(|a| (a, i <= idx));
        let mut from = 0;
        for i in 1..=n {
            if i < n && look(i) == look(from) {
                continue;
            }
            if let Some((a, past)) = look(from) {
                let origin = point(b.origin.x + px(x(from)), b.origin.y + px(top + c as f32 * pitch));
                let color = Hsla { a, ..if past { color } else { rest } };
                window.paint_quad(gpui::fill(Bounds { origin, size: gpui::size(px(x(i) - x(from)), px(thick)) }, color));
            }
            from = i;
        }
    }
}

/// The point where the cursor crosses a line: 7 px, in a ring of the page.
pub fn dot(window: &mut Window, at: Point<Pixels>, color: Hsla, bg: Hsla) {
    for (r, c) in [(6.5, bg), (3.5, color)] {
        let b = Bounds { origin: point(at.x - px(r), at.y - px(r)), size: gpui::size(px(2. * r), px(2. * r)) };
        window.paint_quad(gpui::fill(b, c).corner_radii(px(r)));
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

/// A simple sparkline element of fixed height: `series` scaled to `max`, accent at `cursor`.
pub fn sparkline(vals: Vec<f32>, max: f32, h: f32, color: Hsla, width: f32, cursor: Option<(f32, Hsla)>) -> impl IntoElement {
    sparkline_canvas(vals, max, color, width, cursor).w_full().h(px(h)).flex_none()
}

/// A sparkline that takes whatever height its flex column leaves (at least `min_h`), so a
/// box that is too short shrinks the chart instead of the chart painting over the text.
pub fn sparkline_fill(vals: Vec<f32>, max: f32, min_h: f32, color: Hsla, width: f32, cursor: Option<(f32, Hsla)>) -> impl IntoElement {
    sparkline_canvas(vals, max, color, width, cursor).w_full().flex_1().min_h(px(min_h))
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_of_a_core() {
        assert_eq!((core_light(0.0), core_light(f32::NAN)), (None, None));
        assert_eq!((core_light(3.0), core_light(59.9), core_light(100.0)), (Some(0.09), Some(0.48), Some(0.95)));
        assert_eq!((cores_height(73., 24), cores_height(73., 128)), (73., 129.));
    }

    #[test]
    fn colours_mix_opaque() {
        let mid = Rgba::from(over(gpui::black(), gpui::white(), 0.5));
        assert!((mid.r - 0.5).abs() < 0.01 && mid.a == 1.0);
    }

    #[test]
    fn a_plot_keeps_its_line_inside() {
        let p = Plot { top: 6., height: 30. };
        assert_eq!((p.y(0., 100.), p.y(100., 100.), p.y(500., 100.), p.y(1., 0.)), (36., 6., 6., 6.));
    }
}
