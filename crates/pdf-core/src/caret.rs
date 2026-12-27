//! Places in text: where the caret stands, what a click hits, where words start and end.

use crate::{
    Layout, TextBox,
    layout::{ABOVE, BELOW},
};
use hayro::vello_cpu::kurbo::{Point, Rect};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// A place between two characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    /// How many characters are in front of it.
    pub index: usize,
    /// Where a line was wrapped, its end and the start of the next one are the same place in the text.
    /// This means the end.
    pub at_end: bool,
}

impl From<usize> for Caret {
    fn from(index: usize) -> Self {
        Self { index, at_end: false }
    }
}

impl Layout {
    /// The line that the caret is on.
    pub fn line_of(&self, at: Caret) -> usize {
        let line = self.lines.iter().rposition(|l| l.chars.start <= at.index).unwrap_or(0);
        let wrapped = line > 0 && self.lines[line - 1].chars.end == at.index;
        if at.at_end && wrapped { line - 1 } else { line }
    }

    /// The caret in the box's own space, as an area without a width. It's as tall as the letter in front of
    /// it, because that's what typed text will look like.
    pub fn caret(&self, b: &TextBox, at: Caret) -> Rect {
        let line = &self.lines[self.line_of(at)];
        let place = at.index.clamp(line.chars.start, line.chars.end) - line.chars.start;
        let end = line.at.last().map_or(0.0, |at| at.x + at.width);
        let x = line.at.get(place).map_or(end, |at| at.x);
        let near = place.checked_sub(1).or((!line.at.is_empty()).then_some(0)).map(|n| line.chars.start + n);
        let near = near.or(at.index.checked_sub(1)).and_then(|i| b.chars.get(i));
        let style = &b.styles[near.map_or(b.style, |c| c.style)];
        let y = line.baseline - style.rise;
        Rect::new(x, y - ABOVE * style.size, x, y + BELOW * style.size)
    }

    fn line_near(&self, y: f64) -> usize {
        self.lines.windows(2).take_while(|two| y > (two[0].bottom + two[1].top) / 2.0).count()
    }

    /// The place that a click means.
    pub fn nearest(&self, b: &TextBox, to: Point) -> Caret {
        self.nearest_on(b, self.line_near(to.y), to.x)
    }

    /// The place on a line that's nearest to `x`.
    pub fn nearest_on(&self, b: &TextBox, line: usize, x: f64) -> Caret {
        let l = &self.lines[line];
        let edges = l.chars.clone().zip(&l.at).flat_map(|(i, at)| [(i, at.x), (i + 1, at.x + at.width)]);
        let off = |edge: &(usize, f64)| (edge.1 - x).abs();
        let nearest = edges.min_by(|a, b| off(a).total_cmp(&off(b))).map_or(l.chars.start, |edge| edge.0);
        let wrapped = self.lines.get(line + 1).is_some_and(|next| next.chars.start == nearest);
        // The space at the end of a wrapped line can't be seen.
        match wrapped {
            true if b.chars[nearest - 1].text == " " => Caret::from(nearest - 1),
            at_end => Caret { index: nearest, at_end },
        }
    }

    /// The character at a position, or the nearest one on that line.
    pub fn char_at(&self, at: Point) -> Option<usize> {
        self.char_near(at).map(|(i, _)| i)
    }

    /// The same, and how far beside the position it is.
    pub(crate) fn char_near(&self, at: Point) -> Option<(usize, f64)> {
        let line = &self.lines[self.line_near(at.y)];
        let shown = line.chars.clone().zip(&line.at).filter(|(_, at)| at.shown);
        let off = |place: &crate::At| (place.x - at.x).max(at.x - place.x - place.width).max(0.0);
        shown.map(|(i, place)| (i, off(place))).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The areas that show which characters are selected.
    pub fn selection(&self, b: &TextBox, range: Range<usize>) -> Vec<Rect> {
        let of_line = |(n, l): (usize, &crate::Line)| {
            let (start, end) = (range.start.max(l.chars.start), range.end.min(l.chars.end));
            // A line break can't be seen either, so the line gets a bit longer.
            let breaks = (l.chars.start..=l.chars.end).contains(&range.start.max(l.chars.start))
                && range.end > l.chars.end
                && b.chars.get(l.chars.end).is_some_and(|c| c.text == "\n");
            if start >= end && !breaks {
                return None;
            }
            let chosen = &l.at[start - l.chars.start..end.max(start) - l.chars.start];
            let empty = self.caret(b, Caret { index: l.chars.end, at_end: true }).x0;
            let x0 = chosen.iter().map(|at| at.x).reduce(f64::min).unwrap_or(empty);
            let x1 = chosen.iter().map(|at| at.x + at.width).reduce(f64::max).unwrap_or(empty);
            let more = if breaks { 0.25 * (l.bottom - l.top) } else { 0.0 };
            let next = self.lines.get(n + 1).filter(|next| range.end > next.chars.start);
            Some(Rect::new(x0, l.top, x1 + more, next.map_or(l.bottom, |next| next.top)))
        };
        self.lines.iter().enumerate().filter_map(of_line).collect()
    }
}

impl TextBox {
    /// The place before this one. A hyphen that only splits a word at the end of a line isn't a character
    /// that you can stand behind.
    pub fn before(&self, i: usize) -> usize {
        let mut i = i.saturating_sub(1);
        while i > 0 && self.chars[i].soft {
            i -= 1;
        }
        i
    }

    /// The place after this one.
    pub fn after(&self, i: usize) -> usize {
        let hyphens = self.chars[i.min(self.chars.len())..].iter().take_while(|c| c.soft).count();
        (i + hyphens + 1).min(self.chars.len())
    }

    /// Words, and what's between them.
    fn parts(&self) -> Vec<(Range<usize>, bool)> {
        let (mut text, mut starts) = (String::new(), vec![]);
        for (i, c) in self.chars.iter().enumerate().filter(|(_, c)| !c.soft) {
            starts.push((text.len(), i));
            text += &c.text;
        }
        let place = |byte: usize| {
            let after = starts.partition_point(|s| s.0 < byte);
            starts.get(after).map_or(self.chars.len(), |s| s.1)
        };
        let part = |(at, part): (usize, &str)| {
            (place(at)..place(at + part.len()), part.contains(|c: char| c.is_alphanumeric()))
        };
        text.split_word_bound_indices().map(part).filter(|(range, _)| !range.is_empty()).collect()
    }

    /// Where the word before this place starts.
    pub fn word_start(&self, i: usize) -> usize {
        let words = self.parts().into_iter().filter(|(_, is_word)| *is_word);
        words.map(|(range, _)| range.start).take_while(|&start| start < i).last().unwrap_or(0)
    }

    /// Where the word after this place ends.
    pub fn word_end(&self, i: usize) -> usize {
        let mut words = self.parts().into_iter().filter(|(_, is_word)| *is_word);
        words.find(|(range, _)| range.end > i).map_or(self.chars.len(), |(range, _)| range.end)
    }

    /// The word that this character belongs to, or the spaces.
    pub fn word_around(&self, i: usize) -> Range<usize> {
        let part = self.parts().into_iter().find(|(range, _)| range.contains(&i));
        part.map_or(i.min(self.chars.len())..i.min(self.chars.len()), |(range, _)| range)
    }
}
