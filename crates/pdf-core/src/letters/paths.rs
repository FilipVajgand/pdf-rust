//! Finds the straight lines and boxes among a page's shapes.

use super::{Clip, ShapeKind, State, around, corners, is_upright};
use hayro::vello_cpu::kurbo::{Affine, Point, Rect};
use std::ops::Range;

/// Longer outlines are drawings, not lines around text.
const MOST_CORNERS: usize = 8;

/// The outline being described, in the stream's own space.
#[derive(Default)]
pub(super) struct Paths(Vec<Part>);

struct Part {
    ops: Range<usize>,
    /// Only the first few.
    points: Vec<Point>,
    bounds: Rect,
    curved: bool,
    closed: bool,
    /// It starts with an instruction of its own, not at the corner of the one before.
    own_start: bool,
}

pub(super) struct Found {
    pub kind: ShapeKind,
    pub ops: Range<usize>,
    pub corners: [Point; 4],
    /// As in [`Shape`](super::Shape).
    pub alone: bool,
}

impl Paths {
    pub fn move_to(&mut self, op: usize, p: Point) {
        self.0.retain(|part| part.points.len() > 1);
        self.start(op, p, true);
    }

    fn start(&mut self, op: usize, p: Point, own_start: bool) {
        let bounds = Rect::from_points(p, p);
        self.0.push(Part { ops: op..op + 1, points: vec![p], bounds, curved: false, closed: false, own_start });
    }

    pub fn line_to(&mut self, op: usize, p: Point) {
        self.extend(op, &[p], false);
    }

    pub fn curve_to(&mut self, op: usize, points: &[Point]) {
        self.extend(op, points, true);
    }

    fn extend(&mut self, op: usize, points: &[Point], curved: bool) {
        // After a finished box or loop, the next line starts at its first corner.
        if let Some(from) = self.0.last().filter(|p| p.closed).map(|p| p.points[0]) {
            self.start(op, from, false);
        }
        let Some(part) = self.0.last_mut() else { return };
        part.ops.end = op + 1;
        part.curved |= curved;
        for &p in points {
            part.bounds = part.bounds.union_pt(p);
            if part.points.len() <= MOST_CORNERS {
                part.points.push(p);
            }
        }
    }

    pub fn close(&mut self, op: usize) {
        if let Some(part) = self.0.last_mut() {
            part.ops.end = op + 1;
            part.closed = true;
        }
    }

    pub fn add_box(&mut self, op: usize, r: [f64; 4]) {
        let [x, y, w, h] = r;
        let points = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(Point::from);
        let bounds = around(&points);
        let points = points.to_vec();
        self.0.push(Part { ops: op..op + 1, points, bounds, curved: false, closed: true, own_start: true });
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The area these outlines enclose, if there are any.
    pub fn clip(&self, ctm: Affine) -> Option<Clip> {
        let bounds = self.0.iter().map(|p| around(&corners(p.bounds, ctm))).reduce(|a, b| a.union(b))?;
        let exact = matches!(&self.0[..], [one] if one.quad().is_some_and(|q| is_upright(&q.map(|p| ctm * p))));
        Some(Clip { bounds, exact })
    }

    /// The first of its instructions.
    pub fn start_op(&self) -> Option<usize> {
        self.0.first().map(|part| part.ops.start)
    }

    /// The lines and boxes that painting these outlines with instruction `op` gives.
    pub fn paint(&self, op: usize, fill: bool, stroke: bool, state: &State) -> Vec<Found> {
        let mut found = vec![];
        for (i, part) in self.0.iter().enumerate() {
            let is_last = self.0.get(i + 1).is_none_or(|next| next.own_start);
            // Some instructions paint and also close the last outline.
            let is_closed_here = part.ops.contains(&op) && self.0.len() > 1;
            let one_line = fill || part.points.len() == 2;
            let alone = part.own_start && is_last && !is_closed_here && one_line && !part.curved;
            let mut add =
                |kind, points: [Point; 4]| found.push(Found { kind, ops: part.ops.clone(), corners: points, alone });
            let kind = if fill { ShapeKind::Fill } else { ShapeKind::Frame };
            if part.curved {
                // Round corners and circles count as the box around them.
                if fill || part.closed {
                    add(kind, corners(part.bounds, state.ctm));
                }
            } else if let Some(quad) = part.quad().filter(|_| fill || part.closed) {
                add(kind, quad.map(|p| state.ctm * p));
            } else if stroke && part.points.len() <= MOST_CORNERS {
                for ends in part.points.windows(2) {
                    add(ShapeKind::Line, thick_line(state.ctm * ends[0], state.ctm * ends[1], state));
                }
            }
        }
        found
    }
}

impl Part {
    /// Its corners, if it's a box, possibly turned or slanted.
    fn quad(&self) -> Option<[Point; 4]> {
        let near = |a: Point, b: Point| (a - b).hypot() < 1e-3;
        let points = match &self.points[..] {
            [all @ .., last] if all.len() == 4 && near(all[0], *last) => all,
            all => all,
        };
        let quad: [Point; 4] = points.try_into().ok()?;
        (!self.curved && near(quad[0] + (quad[2] - quad[1]), quad[3])).then_some(quad)
    }
}

fn thick_line(a: Point, b: Point, state: &State) -> [Point; 4] {
    let along = b - a;
    let half = state.line_width * state.ctm.determinant().abs().sqrt() / 2.0;
    let side = if along.hypot() > 0.0 { along.turn_90() / along.hypot() * half } else { along };
    [a + side, b + side, b - side, a - side]
}
