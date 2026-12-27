//! What can be put on a page besides text: pictures and drawings.

use crate::{Bitmap, DrawError, Edit, Page, Picture, draw};
use hayro::vello_cpu::kurbo::{Affine, BezPath, ParamCurveNearest, Point, Rect, Size, Vec2};
use std::sync::Arc;

/// Nothing gets smaller than this many points, because it couldn't be found again.
const SMALLEST: f64 = 4.0;

/// Something that was put on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// From the item's own space to the page. Its own space starts at its top left and runs downwards.
    pub frame: Affine,
    /// How large it is in its own space.
    pub size: Size,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Picture(Arc<Picture>),
    Ink(Arc<Ink>),
}

/// Lines drawn by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Where the pointer went, for each line.
    pub strokes: Vec<Vec<Point>>,
    pub width: f64,
    pub color: [u8; 3],
}

impl Item {
    pub fn picture(picture: &Arc<Picture>) -> Self {
        let size = Size::new(picture.width as f64, picture.height as f64);
        Self { frame: Affine::IDENTITY, size, what: What::Picture(picture.clone()) }
    }

    /// Lines through these points. It's as large as they are.
    pub fn ink(strokes: &[Vec<Point>], width: f64, color: [u8; 3]) -> Self {
        let mut points = strokes.iter().flatten();
        let first = points.next().copied().unwrap_or_default();
        let area = points.fold(Rect::from_origin_size(first, Size::ZERO), |area, p| area.union_pt(*p));
        let area = area.inflate(width / 2.0, width / 2.0);
        let moved = |stroke: &Vec<Point>| stroke.iter().map(|p| *p - area.origin().to_vec2()).collect();
        let strokes = strokes.iter().filter(|s| !s.is_empty()).map(moved).collect();
        Self { frame: Affine::IDENTITY, size: area.size(), what: What::Ink(Arc::new(Ink { strokes, width, color })) }
    }

    /// Puts it on a page. The area is in points from the page's top left, as you see it.
    pub fn placed(mut self, page: &Page, area: Rect) -> Self {
        let size = Affine::scale_non_uniform(area.width() / self.size.width, area.height() / self.size.height);
        self.frame = page.to_view().inverse() * Affine::translate(area.origin().to_vec2()) * size;
        self
    }

    /// Its outline, in its own space.
    pub fn area(&self) -> Rect {
        Rect::from_origin_size(Point::ZERO, self.size)
    }

    /// How many points a unit of its own space is on the page.
    fn scale(&self) -> f64 {
        self.frame.determinant().abs().sqrt()
    }

    /// Whether it's at a place on the page, or no more than `reach` points away from it.
    pub fn is_at(&self, at: Point, reach: f64) -> bool {
        let (at, reach) = (self.frame.inverse() * at, reach / self.scale());
        if !self.area().inflate(reach, reach).contains(at) {
            return false;
        }
        match &self.what {
            What::Picture(_) => true,
            What::Ink(ink) => {
                let reach = reach + ink.width / 2.0;
                let is_near = |path: BezPath| path.segments().any(|s| s.nearest(at, 0.1).distance_sq <= reach * reach);
                ink.strokes.iter().any(|stroke| is_near(smooth(stroke)))
            }
        }
    }

    /// The same with one corner at another place of the page. The opposite one stays where it is, and the
    /// shape stays the same.
    pub fn resized(&self, right: bool, bottom: bool, to: Point) -> Self {
        let corner = |right, bottom| {
            Point::new(if right { self.size.width } else { 0.0 }, if bottom { self.size.height } else { 0.0 })
        };
        let fixed = corner(!right, !bottom);
        let (before, after) = (corner(right, bottom) - fixed, self.frame.inverse() * to - fixed);
        let smallest = SMALLEST / (self.size.min_side() * self.scale());
        let by = (after.dot(before) / before.hypot2()).max(smallest);
        let fixed = fixed.to_vec2();
        let frame = self.frame * Affine::translate(fixed) * Affine::scale(by) * Affine::translate(-fixed);
        Self { frame, ..self.clone() }
    }
}

/// A line without corners through some points, or a dot if there's only one.
pub fn smooth(points: &[Point]) -> BezPath {
    let mut path = BezPath::new();
    let [first, rest @ ..] = points else { return path };
    path.move_to(*first);
    for pair in rest.windows(2) {
        path.quad_to(pair[0], pair[0].midpoint(pair[1]));
    }
    // Some programs don't draw lines without any length.
    path.line_to(rest.last().copied().unwrap_or(*first + Vec2::new(0.01, 0.0)));
    path
}

/// Draws an item alone, the way it looks on a page that's seen like this. The rest is transparent.
pub fn draw_item(item: &Item, to_view: Affine, scale: f32) -> Result<Bitmap, DrawError> {
    let area = (to_view * item.frame).transform_rect_bbox(item.area());
    // It's drawn on an empty page of this size.
    let (page, side) = (Page::empty(), Page::EMPTY_SIDE);
    let larger = side / area.width().max(area.height());
    let to_page = page.to_view().inverse() * Affine::scale(larger) * Affine::translate(-area.origin().to_vec2());
    let item = Item { frame: to_page * to_view * item.frame, ..item.clone() };
    let pixels = |side: f64| ((side * scale as f64).round() as u32).max(1);
    let part = draw::Part { x: 0, y: 0, width: pixels(area.width()), height: pixels(area.height()) };
    draw::draw_clear(&page.with(Edit::Item(item)), scale as f64 / larger, part)
}
