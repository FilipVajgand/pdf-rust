//! The lines and box edges between pieces of text.

use super::rows::Segment;
use crate::{Shape, ShapeKind};
use hayro::vello_cpu::kurbo::{Affine, Rect};

/// Anything thinner is a line, not a box.
const THICKEST_LINE: f64 = 3.0;

pub(super) struct Edges {
    upright: Vec<Edge>,
    level: Vec<Edge>,
}

struct Edge {
    at: f64,
    from: f64,
    to: f64,
    /// The coloured box it belongs to. That could also be a marker behind a few words.
    fill: Option<Rect>,
}

impl Edges {
    pub fn new(shapes: &[Shape], to_level: Affine) -> Self {
        let mut edges = Self { upright: vec![], level: vec![] };
        for shape in shapes {
            let points = shape.corners.map(|p| to_level * p);
            let area = Rect::from_points(points[0], points[2]).union(Rect::from_points(points[1], points[3]));
            let (w, h) = (area.width(), area.height());
            if h > 2.0 * w && w <= THICKEST_LINE {
                edges.upright.push(Edge { at: area.center().x, from: area.y0, to: area.y1, fill: None });
            } else if w > 2.0 * h && h <= THICKEST_LINE {
                edges.level.push(Edge { at: area.center().y, from: area.x0, to: area.x1, fill: None });
            } else if shape.kind != ShapeKind::Line {
                let fill = (shape.kind == ShapeKind::Fill).then_some(area);
                edges.upright.extend([area.x0, area.x1].map(|at| Edge { at, from: area.y0, to: area.y1, fill }));
                edges.level.extend([area.y0, area.y1].map(|at| Edge { at, from: area.x0, to: area.x1, fill }));
            }
        }
        edges.upright.sort_by(|a, b| a.at.total_cmp(&b.at));
        edges.level.sort_by(|a, b| a.at.total_cmp(&b.at));
        edges
    }

    fn upright(&self, from: f64, to: f64) -> &[Edge] {
        let start = self.upright.partition_point(|e| e.at < from);
        let end = self.upright.partition_point(|e| e.at <= to);
        &self.upright[start..end.max(start)]
    }

    /// Something separates two letters on the line at `y`, one ending at `from` and the next starting at `to`.
    pub fn between(&self, from: f64, to: f64, y: f64, em: f64) -> bool {
        // At least as high as the text. Other lines only happen to end here.
        let whole = |e: &&Edge| e.from <= y - 0.65 * em && e.to >= y;
        self.upright(from - 0.1 * em, to + 0.1 * em).iter().filter(whole).any(|e| {
            e.fill.is_none_or(|fill| {
                // A marker is as high as the text and ends right at the letters. A cell has some room.
                let room = if e.at == fill.x1 { e.at - from } else { to - e.at };
                room > 0.2 * em || fill.height() > 1.8 * em
            })
        })
    }

    /// The left and right edge of the table cell or frame around some text.
    pub fn cell(&self, s: &Segment) -> Option<(f64, f64)> {
        let middle = s.y - 0.3 * s.size;
        let around = |e: &&Edge| {
            let marker = e.fill.is_some_and(|f| {
                f.height() < 1.8 * s.size && f.x0 > s.left - 0.2 * s.size && f.x1 < s.right + 0.2 * s.size
            });
            e.from <= middle && e.to >= middle && !marker
        };
        let left = self.upright(f64::MIN, s.left + 0.05 * s.size).iter().rev().find(around)?;
        let right = self.upright(s.right - 0.05 * s.size, f64::MAX).iter().find(around)?;
        Some((left.at, right.at))
    }

    /// Something separates a line from the one below it.
    pub fn separate(&self, upper: &Segment, lower: &Segment) -> bool {
        let em = upper.size.max(lower.size);
        let (left, right) = (upper.left.min(lower.left), upper.right.max(lower.right));
        let start = self.level.partition_point(|e| e.at < upper.y + 0.02 * em);
        let end = self.level.partition_point(|e| e.at < lower.y - 0.5 * em);
        self.level[start..end.max(start)].iter().filter(|e| e.from < right && e.to > left).any(|e| {
            // Underlines and markers don't stick out. Table lines and cells do.
            e.from < left - 0.3 * em || e.to > right + 0.3 * em || e.fill.is_none() && e.at > upper.y + 0.45 * em
        })
    }
}
