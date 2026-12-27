//! Areas and lines on pages. Text can be turned, so these can be too.

use gpui::*;
use pdf_core::kurbo::{self, Affine, BezPath, PathEl, Rect};

pub fn to_kurbo(at: Point<Pixels>) -> kurbo::Point {
    kurbo::Point::new(f32::from(at.x) as f64, f32::from(at.y) as f64)
}

pub fn to_gpui(at: kurbo::Point) -> Point<Pixels> {
    point(px(at.x as f32), px(at.y as f32))
}

/// How much larger something gets.
pub fn scale_of(to: Affine) -> f64 {
    to.determinant().abs().sqrt().max(1e-6)
}

fn corners(area: Rect, to: Affine) -> [Point<Pixels>; 4] {
    [(area.x0, area.y0), (area.x1, area.y0), (area.x1, area.y1), (area.x0, area.y1)]
        .map(|corner| to_gpui(to * kurbo::Point::from(corner)))
}

/// The upright area around another one.
pub fn to_bounds(area: Rect, to: Affine) -> Bounds<Pixels> {
    let corners = corners(area, to);
    let low = |a: Pixels, b: Pixels| a.min(b);
    let (xs, ys) = (corners.map(|c| c.x), corners.map(|c| c.y));
    Bounds::from_corners(
        point(xs.into_iter().fold(xs[0], low), ys.into_iter().fold(ys[0], low)),
        point(xs.into_iter().fold(xs[0], |a, b| a.max(b)), ys.into_iter().fold(ys[0], |a, b| a.max(b))),
    )
}

/// Whether its sides still go straight up and across.
fn is_upright(to: Affine) -> bool {
    let [a, b, c, d, ..] = to.as_coeffs();
    let small = 1e-3 * scale_of(to);
    (b.abs() < small && c.abs() < small) || (a.abs() < small && d.abs() < small)
}

/// Whether text runs up or down in the window.
pub fn is_sideways(to: Affine) -> bool {
    let [a, b, ..] = to.as_coeffs();
    b.abs() > a.abs()
}

/// The pointer over text.
pub fn text_cursor(to: Affine) -> CursorStyle {
    if is_sideways(to) { CursorStyle::IBeamCursorForVerticalLayout } else { CursorStyle::IBeam }
}

fn path(mut path: PathBuilder, corners: [Point<Pixels>; 4], color: Hsla, window: &mut Window) {
    path.move_to(corners[0]);
    corners[1..].iter().for_each(|corner| path.line_to(*corner));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub fn paint_area(area: Rect, to: Affine, color: Hsla, window: &mut Window) {
    if is_upright(to) {
        window.paint_quad(fill(to_bounds(area, to), color));
    } else {
        path(PathBuilder::fill(), corners(area, to), color, window);
    }
}

/// Paints an outline this many screen points thick.
pub fn paint_frame(area: Rect, to: Affine, width: f32, color: Hsla, window: &mut Window) {
    if is_upright(to) {
        let bounds = to_bounds(area, to);
        window.paint_quad(quad(bounds, px(2.), transparent_black(), px(width), color, BorderStyle::Solid));
    } else {
        path(PathBuilder::stroke(px(width)), corners(area, to), color, window);
    }
}

/// Paints a line with round ends, this many screen points thick.
pub fn paint_line(line: &BezPath, to: Affine, width: f64, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width as f32,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    let at = |p: kurbo::Point| to_gpui(to * p);
    for step in line.elements() {
        match *step {
            PathEl::MoveTo(p) => path.move_to(at(p)),
            PathEl::LineTo(p) => path.line_to(at(p)),
            PathEl::QuadTo(a, p) => path.curve_to(at(p), at(a)),
            PathEl::CurveTo(a, b, p) => path.cubic_bezier_to(at(p), at(a), at(b)),
            PathEl::ClosePath => path.close(),
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub fn to_hsla([r, g, b]: [u8; 3]) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}

pub fn paint_dot(at: Point<Pixels>, radius: f64, color: Hsla, window: &mut Window) {
    let r = px(radius as f32);
    let bounds = Bounds::from_corners(at - point(r, r), at + point(r, r));
    window.paint_quad(quad(bounds, r, white(), px(1.5), color, BorderStyle::Solid));
}
