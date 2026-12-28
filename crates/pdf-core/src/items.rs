//! What can be put on a page besides text: pictures, drawings and marker.

use crate::{Bitmap, DrawError, Edit, Page, Picture, draw};
use hayro::vello_cpu::kurbo::{Affine, BezPath, ParamCurveNearest, Point, Rect, Shape, Size, Vec2};
use std::sync::Arc;

/// Nothing gets smaller than this many points, because it couldn't be found again.
const SMALLEST: f64 = 4.0;

/// Something that was put on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// From the item's own space, which starts at one of its corners, to the page.
    pub frame: Affine,
    /// How large it is in its own space.
    pub size: Size,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Picture(Arc<Picture>),
    Ink(Arc<Ink>),
    Highlight(Arc<Highlight>),
}

/// Lines drawn by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Where the pointer went, for each line.
    pub strokes: Vec<Vec<Point>>,
    pub width: f64,
    pub color: [u8; 3],
}

/// Marker over words, or over a part of a picture. What's below can still be seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    /// The corners of each area.
    pub areas: Vec<[Point; 4]>,
    pub color: [u8; 3],
}

impl Highlight {
    pub(crate) fn outline(&self) -> BezPath {
        let mut path = BezPath::new();
        for area in &self.areas {
            let mut corners = *area;
            // Where areas go round different ways, there would be nothing.
            if (corners[1] - corners[0]).cross(corners[2] - corners[1]) < 0.0 {
                corners.reverse();
            }
            path.move_to(corners[0]);
            corners[1..].iter().for_each(|corner| path.line_to(*corner));
            path.close_path();
        }
        path
    }
}

/// The smallest upright area around some points.
fn around(mut points: impl Iterator<Item = Point>) -> Rect {
    let first = points.next().unwrap_or_default();
    points.fold(Rect::from_points(first, first), |area, p| area.union_pt(p))
}

impl Item {
    pub fn picture(picture: &Arc<Picture>) -> Self {
        let size = Size::new(picture.width as f64, picture.height as f64);
        Self { frame: Affine::IDENTITY, size, what: What::Picture(picture.clone()) }
    }

    /// Lines through these points. It's as large as they are, and where they are.
    pub fn ink(strokes: &[Vec<Point>], width: f64, color: [u8; 3]) -> Self {
        let area = around(strokes.iter().flatten().copied()).inflate(width / 2.0, width / 2.0);
        let origin = area.origin().to_vec2();
        let moved = |stroke: &Vec<Point>| stroke.iter().map(|p| *p - origin).collect();
        let strokes = strokes.iter().filter(|s| !s.is_empty()).map(moved).collect();
        let what = What::Ink(Arc::new(Ink { strokes, width, color }));
        Self { frame: Affine::translate(origin), size: area.size(), what }
    }

    /// Marker over these areas, given by their corners. It's where they are.
    pub fn highlight(areas: &[[Point; 4]], color: [u8; 3]) -> Self {
        let area = around(areas.iter().flatten().copied());
        let origin = area.origin().to_vec2();
        let areas = areas.iter().map(|corners| corners.map(|p| p - origin)).collect();
        let what = What::Highlight(Arc::new(Highlight { areas, color }));
        Self { frame: Affine::translate(origin), size: area.size(), what }
    }

    /// The colour of a drawing or of marker.
    pub fn color(&self) -> Option<[u8; 3]> {
        match &self.what {
            What::Picture(_) => None,
            What::Ink(ink) => Some(ink.color),
            What::Highlight(marker) => Some(marker.color),
        }
    }

    /// The same in another colour. Pictures keep theirs.
    pub fn with_color(&self, color: [u8; 3]) -> Self {
        let what = match &self.what {
            What::Picture(_) => self.what.clone(),
            What::Ink(ink) => What::Ink(Arc::new(Ink { color, ..(**ink).clone() })),
            What::Highlight(marker) => What::Highlight(Arc::new(Highlight { color, ..(**marker).clone() })),
        };
        Self { what, ..self.clone() }
    }

    /// How thick the lines of a drawing are on the page, in points.
    pub fn line_width(&self) -> Option<f64> {
        let What::Ink(ink) = &self.what else { return None };
        Some(ink.width * self.scale())
    }

    /// The same drawing with lines this thick. They stay where they are.
    pub fn with_line_width(&self, width: f64) -> Self {
        let What::Ink(ink) = &self.what else { return self.clone() };
        let new = Self::ink(&ink.strokes, width / self.scale(), ink.color);
        Self { frame: self.frame * new.frame, ..new }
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

    /// The places on the page where something is drawn.
    pub(crate) fn painted(&self) -> Vec<Rect> {
        let own = match &self.what {
            What::Picture(_) => vec![self.area()],
            What::Ink(ink) => {
                let lines = ink.strokes.iter().flat_map(|stroke| smooth(stroke).segments().collect::<Vec<_>>());
                lines.map(|line| line.bounding_box().inflate(ink.width / 2.0, ink.width / 2.0)).collect()
            }
            What::Highlight(marker) => marker.areas.iter().map(|area| around(area.iter().copied())).collect(),
        };
        own.into_iter().map(|area| self.frame.transform_rect_bbox(area)).collect()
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
                ink.strokes.iter().any(|stroke| is_near(&smooth(stroke), at, reach))
            }
            What::Highlight(marker) => {
                let outline = marker.outline();
                outline.contains(at) || is_near(&outline, at, reach)
            }
        }
    }

    /// The same with one corner at another place of the page. The opposite one stays where it is, and so does the
    /// shape, unless it's marker.
    pub fn resized(&self, right: bool, bottom: bool, to: Point) -> Self {
        let corner = |right, bottom| {
            Point::new(if right { self.size.width } else { 0.0 }, if bottom { self.size.height } else { 0.0 })
        };
        let fixed = corner(!right, !bottom);
        let (before, after) = (corner(right, bottom) - fixed, self.frame.inverse() * to - fixed);
        let smallest = |side: f64| SMALLEST / (side.abs() * self.scale());
        let by = if let What::Highlight(_) = self.what {
            let side = |after: f64, before: f64| (after / before).max(smallest(before));
            Affine::scale_non_uniform(side(after.x, before.x), side(after.y, before.y))
        } else {
            Affine::scale((after.dot(before) / before.hypot2()).max(smallest(self.size.min_side())))
        };
        let fixed = fixed.to_vec2();
        let frame = self.frame * Affine::translate(fixed) * by * Affine::translate(-fixed);
        Self { frame, ..self.clone() }
    }
}

fn is_near(path: &BezPath, at: Point, reach: f64) -> bool {
    path.segments().any(|s| s.nearest(at, 0.1).distance_sq <= reach * reach)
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
    draw::draw_clear(&page.with(None, Edit::Item(item)), scale as f64 / larger, part)
}
