//! What a highlighter covers when it's dragged over text.

use crate::{
    PageBox,
    layout::{ABOVE, BELOW},
};
use hayro::vello_cpu::kurbo::{Point, Rect};
use std::ops::Range;

/// A drag that starts this close to some text is meant for it, in font sizes.
const NEAR: f64 = 1.0;

/// The letters between two places on a page: the area of each line, by its corners on the page. `None` if the
/// first place isn't at some text.
pub fn letters_between(boxes: &[PageBox], from: Point, to: Point) -> Option<Vec<[Point; 4]>> {
    let first = nearest(boxes, from).filter(|b| b.distance(from) <= NEAR * b.text.usual_size * b.scale())?;
    let last = nearest(boxes, to)?;
    let (start, end) = (first.chars_at(from), last.chars_at(to));
    if std::ptr::eq(first, last) {
        return Some(first.areas(start.start.min(end.start)..start.end.max(end.end)));
    }
    // Which one comes first for someone who reads them?
    let around = |b: &PageBox| (first.text.frame.inverse() * b.text.frame).transform_rect_bbox(b.bounds);
    let (a, b) = (first.bounds, around(last));
    let shared = a.y1.min(b.y1) - a.y0.max(b.y0);
    let is_row = shared > 0.5 * a.height().min(b.height());
    let is_before = if is_row { a.center().x < b.center().x } else { a.center().y < b.center().y };
    let part = |b: &PageBox, at: Range<usize>, to_end: bool| {
        b.areas(if to_end { at.start..b.text.chars.len() } else { 0..at.end })
    };
    let mut areas = [part(first, start, is_before), part(last, end, !is_before)].concat();
    let spanned = a.union(b);
    let is_between =
        |b: &&PageBox| !std::ptr::eq(*b, first) && !std::ptr::eq(*b, last) && spanned.contains(around(b).center());
    areas.extend(boxes.iter().filter(is_between).flat_map(|b| b.areas(0..b.text.chars.len())));
    Some(areas)
}

/// The same for the word at a place on a page.
pub fn word_at(boxes: &[PageBox], at: Point) -> Option<Vec<[Point; 4]>> {
    let b = nearest(boxes, at).filter(|b| b.distance(at) == 0.0)?;
    let letter = b.arranged.char_at(b.text.frame.inverse() * at)?;
    Some(b.areas(b.text.word_around(letter)))
}

/// The box at a place, or the closest one. If there are several, the smallest.
fn nearest(boxes: &[PageBox], at: Point) -> Option<&PageBox> {
    let size = |b: &PageBox| b.bounds.area() * b.scale().powi(2);
    boxes.iter().min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)).then(size(a).total_cmp(&size(b))))
}

impl PageBox {
    /// How many points one of its units is on the page.
    fn scale(&self) -> f64 {
        self.text.frame.determinant().abs().sqrt()
    }

    /// How far a place on the page is from it, in points.
    fn distance(&self, to: Point) -> f64 {
        let (at, b) = (self.text.frame.inverse() * to, self.bounds);
        (at - Point::new(at.x.clamp(b.x0, b.x1), at.y.clamp(b.y0, b.y1))).hypot() * self.scale()
    }

    /// The character at a place on the page. Beside the text there's none, but this says where it would be.
    fn chars_at(&self, at: Point) -> Range<usize> {
        let at = self.text.frame.inverse() * at;
        match self.arranged.char_near(at) {
            Some((i, off)) if off == 0.0 => i..i + 1,
            _ => {
                let place = self.arranged.nearest(&self.text, at).index;
                place..place
            }
        }
    }

    /// Where some of its characters are, without the spaces at the ends of each line.
    fn areas(&self, chars: Range<usize>) -> Vec<[Point; 4]> {
        let of_line = |line: &crate::Line| {
            let covered = line.chars.clone().zip(&line.at).filter(|(i, at)| chars.contains(i) && at.shown);
            let covered = covered.filter(|(i, _)| !self.text.chars[*i].text.trim().is_empty());
            let area = covered.map(|(i, at)| {
                let style = &self.text.styles[self.text.chars[i].style];
                let y = line.baseline - style.rise;
                Rect::new(at.x, y - ABOVE * style.size, at.x + at.width, y + BELOW * style.size)
            });
            let r = area.reduce(|a, b| a.union(b))?;
            let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
            Some(corners.map(|p| self.text.frame * Point::from(p)))
        };
        self.arranged.lines.iter().filter_map(of_line).collect()
    }
}
