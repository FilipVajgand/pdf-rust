//! Arranges the characters of a text box in lines.
//!
//! Lines that haven't changed stay exactly as they were, and wrapping stops once the lines start at the
//! same places as before.

use crate::blocks::Align;
use crate::textbox::{FontUse, Style, TextBox, Was};
use hayro::vello_cpu::kurbo::Rect;
use std::ops::Range;

/// How much the spaces of a stretched paragraph may shrink to keep a word on its line.
const SQUEEZE: f64 = 0.2;
/// How far letters reach above and below their line, in font sizes.
pub(crate) const ABOVE: f64 = 0.8;
pub(crate) const BELOW: f64 = 0.25;
/// Nobody sees a letter move by less than this many points.
const SAME: f64 = 5e-4;

/// Knows how wide characters are.
pub trait Measure {
    /// In font sizes.
    fn advance(&self, font: FontUse, text: &str) -> f64;

    /// How much further apart two characters are than their widths say, in font sizes.
    fn kerning(&self, _font: FontUse, _left: &str, _right: &str) -> f64 {
        0.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// There's always at least one.
    pub lines: Vec<Line>,
    /// The outline of the box.
    pub bounds: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// With the space it was wrapped at, but without a line break.
    pub chars: Range<usize>,
    pub baseline: f64,
    pub top: f64,
    pub bottom: f64,
    /// Where each character is.
    pub at: Vec<At>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct At {
    pub x: f64,
    pub width: f64,
    /// It's still where it was in the file, so nothing has to be drawn.
    pub kept: bool,
    /// False for a hyphen in a word that fits on its line now.
    pub shown: bool,
}

pub fn layout(b: &TextBox, m: &dyn Measure) -> Layout {
    let run = Run::new(b, m);
    let mut lines: Vec<Line> = vec![];
    let mut start = 0;
    loop {
        let end = b.chars[start..].iter().position(|c| c.text == "\n").map_or(b.chars.len(), |n| start + n);
        for chars in run.wrap(start..end, lines.is_empty()) {
            let last = chars.end == end;
            lines.push(run.place(chars, &lines, last));
        }
        if end == b.chars.len() {
            break;
        }
        start = end + 1;
    }
    let ends = |l: &Line| {
        let inked = l.chars.clone().zip(&l.at).filter(|(i, at)| at.shown && b.chars[*i].text != " ");
        let start = l.at.first().map_or(run.held(0.0, 0.0), |at| at.x);
        (start, inked.map(|(_, at)| at.x + at.width).fold(start, f64::max))
    };
    let text = lines.iter().map(ends).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or_default();
    let (x0, x1) = b.width.map_or(text, |w| {
        let left = run.held(w, 0.0);
        (left.min(text.0), (left + w).max(text.1))
    });
    let top = lines.iter().map(|l| l.top).fold(f64::MAX, f64::min);
    let bottom = lines.iter().map(|l| l.bottom).fold(f64::MIN, f64::max);
    Layout { bounds: Rect::new(x0, top, x1, bottom), lines }
}

struct Run<'a> {
    b: &'a TextBox,
    m: &'a dyn Measure,
    originals: Vec<Option<&'a Was>>,
    /// Whether each character still has the one after it that it had in the file.
    linked: Vec<bool>,
}

impl<'a> Run<'a> {
    fn new(b: &'a TextBox, m: &'a dyn Measure) -> Self {
        let originals: Vec<Option<&Was>> = (0..b.chars.len()).map(|i| b.original(i)).collect();
        let next = |p: &[Option<&Was>]| p[0].zip(p[1]).is_some_and(|(a, b)| a.line == b.line && a.place + 1 == b.place);
        let mut linked: Vec<bool> = originals.windows(2).map(next).collect();
        linked.resize(b.chars.len(), false);
        Self { b, m, originals, linked }
    }

    fn is_space(&self, i: usize) -> bool {
        self.b.chars[i].text == " "
    }

    fn style(&self, i: usize) -> &Style {
        &self.b.styles[self.b.chars[i].style]
    }

    /// How wide a character is.
    fn width(&self, i: usize) -> f64 {
        // A space takes its room from what's after it, and stretched ones are too wide for a new line.
        let space = self.is_space(i) && (!self.linked[i] || self.b.align == Align::Justify);
        if let Some(was) = self.originals[i].filter(|_| !space) {
            return was.width;
        }
        let style = self.style(i);
        let usual = self.b.space.filter(|_| self.is_space(i));
        usual.unwrap_or_else(|| self.m.advance(self.b.font(i), &self.b.chars[i].text)) * style.size * style.stretch
    }

    /// The distance between the end of a character and the start of the next one.
    fn gap(&self, i: usize) -> f64 {
        let space = self.b.align == Align::Justify && (self.is_space(i) || self.is_space(i + 1));
        if let (true, false, Some(a), Some(b)) = (self.linked[i], space, self.originals[i], self.originals[i + 1]) {
            return b.x - a.x - a.width;
        }
        let (this, next) = (&self.b.chars[i], &self.b.chars[i + 1]);
        let font = self.b.font(i);
        let same = this.style == next.style && font == self.b.font(i + 1);
        let kerning = if same { self.m.kerning(font, &this.text, &next.text) } else { 0.0 };
        self.style(i).spacing + kerning * self.style(i).size * self.style(i).stretch
    }

    /// Splits a piece of text without line breaks into lines.
    fn wrap(&self, all: Range<usize>, first: bool) -> Vec<Range<usize>> {
        let Some(width) = self.b.width else { return vec![all] };
        let breaks = self.breaks(all.clone());
        let mut lines = vec![];
        let mut start = all.start;
        loop {
            let indent = if first && lines.is_empty() { self.b.indent } else { 0.0 };
            let old = self.old_end(start, &all);
            let end = old.unwrap_or_else(|| self.fit(start..all.end, &breaks, width - indent));
            lines.push(start..end);
            if end >= all.end {
                return lines;
            }
            start = end;
        }
    }

    /// Whether a line may start at each of these characters.
    fn breaks(&self, all: Range<usize>) -> Vec<bool> {
        let mut text = String::new();
        let mut starts = vec![];
        for c in &self.b.chars[all.clone()] {
            starts.push(text.len());
            // A line can end after this kind of hyphen, but never needs to.
            text += if c.soft { "\u{AD}" } else { &c.text };
        }
        let mut breaks = vec![false; all.len() + 1];
        for (place, _) in unicode_linebreak::linebreaks(&text) {
            if let Ok(i) = starts.binary_search(&place) {
                breaks[i] = true;
            }
        }
        breaks
    }

    /// Where a line ends if it's still the way it was.
    fn old_end(&self, start: usize, all: &Range<usize>) -> Option<usize> {
        let from = self.b.from.as_ref().filter(|f| f.width == self.b.width)?;
        let was = self.originals.get(start).copied().flatten().filter(|w| w.place == 0)?;
        let mut end = start + from.lines[was.line].count;
        if end > all.end || !self.linked[start..end - 1].iter().all(|&l| l) {
            return None;
        }
        if end < all.end && self.linked[end - 1] {
            end += 1;
        }
        if end == all.end {
            return Some(end);
        }
        // If the next word is shorter than it was, it could fit on this line now.
        let next = from.lines.get(was.line + 1)?;
        let word = end..(end..all.end).find(|&i| self.is_space(i)).unwrap_or(all.end);
        let width: f64 = word.clone().map(|i| self.width(i) + if i + 1 < word.end { self.gap(i) } else { 0.0 }).sum();
        (width > next.word - SAME).then_some(end)
    }

    /// Where a line has to end so that it isn't wider than this.
    fn fit(&self, all: Range<usize>, breaks: &[bool], width: f64) -> usize {
        let first = self.b.chars[..all.start].iter().rposition(|c| c.text == "\n").map_or(0, |i| i + 1);
        let mut best = None;
        let (mut x, mut squeeze) = (0.0, 0.0);
        for i in all.clone() {
            let soft = self.b.chars[i].soft;
            let right = x + self.width(i);
            let fits = right <= width + squeeze + SAME;
            if self.is_space(i) {
                squeeze += if self.b.align == Align::Justify { SQUEEZE * self.width(i) } else { 0.0 };
            } else if !fits && !soft && i > all.start {
                return best.unwrap_or(i);
            }
            if breaks[i + 1 - first] && (fits || self.is_space(i)) {
                best = Some(i + 1);
            }
            if i + 1 < all.end && !soft {
                x = right + self.gap(i);
            }
        }
        all.end
    }

    /// Which line of the file these characters are, if nothing about it has changed.
    fn old_line(&self, chars: &Range<usize>) -> Option<usize> {
        let from = self.b.from.as_ref().filter(|f| f.align == self.b.align && f.width == self.b.width)?;
        let was = self.originals.get(chars.start).copied().flatten().filter(|w| w.place == 0 && !chars.is_empty())?;
        let linked = self.linked[chars.start..chars.end - 1].iter().all(|&l| l);
        (linked && chars.len() >= from.lines[was.line].count).then_some(was.line)
    }

    /// Puts the characters of one line in their places.
    fn place(&self, chars: Range<usize>, before: &[Line], last: bool) -> Line {
        let hidden = |i: usize| self.b.chars[i].soft && i + 1 != chars.end;
        let mut at: Vec<At> = vec![];
        if self.old_line(&chars).is_some() {
            let was = |i: usize| self.originals[i].expect("the line hasn't changed");
            at.extend(chars.clone().map(|i| At { x: was(i).x, width: was(i).width, kept: true, shown: true }));
        } else {
            let mut x = 0.0;
            for i in chars.clone() {
                let width = if hidden(i) { 0.0 } else { self.width(i) };
                at.push(At { x, width, kept: true, shown: !hidden(i) });
                x += width + if i + 1 < chars.end && !hidden(i) { self.gap(i) } else { 0.0 };
            }
            self.align(&chars, &mut at, before.len(), last);
        }
        let (size, rise) = self.reach(&chars);
        let baseline = self.baseline(before, size);
        self.mark_kept(&chars, &mut at, baseline);
        Line { baseline, top: baseline - rise.max(0.0) - ABOVE * size, bottom: baseline + BELOW * size, at, chars }
    }

    /// Moves the characters of a changed line to where the text is held, and stretches the spaces.
    fn align(&self, chars: &Range<usize>, at: &mut [At], line: usize, last: bool) {
        let inked = chars.clone().zip(&*at).rposition(|(i, at)| at.shown && !self.is_space(i));
        let Some(end) = inked else { return at.iter_mut().for_each(|at| at.x += self.held(0.0, 0.0)) };
        // That isn't always the last one: some scripts have marks that go above or below other letters.
        let right = at[..=end].iter().map(|at| at.x + at.width).fold(0.0, f64::max);
        let from = self.b.from.as_ref().filter(|f| f.align == self.b.align);
        let was = |i: usize| self.originals[i].filter(|_| from.is_some());
        let indent = if line == 0 { self.b.indent } else { 0.0 };
        let start = match self.b.align {
            // The first and last letter of a line don't move if they were the first and last before.
            Align::Left | Align::Justify => was(chars.start).filter(|w| w.place == 0).map_or(indent, |w| w.x),
            Align::Right => {
                let same = |w: &&Was| from.is_some_and(|f| f.lines[w.line].count == w.place + 1);
                was(chars.start + end).filter(same).map_or(0.0, |w| w.x + w.width) - right
            }
            Align::Center => {
                let old = from.and_then(|f| f.lines.get(line)).map_or(0.0, |l| (l.left + l.right) / 2.0);
                old - right / 2.0
            }
        };
        let spaces = (0..end).filter(|&n| self.is_space(chars.start + n)).count();
        let room = self.b.width.filter(|_| self.b.align == Align::Justify && spaces > 0);
        let stretch = room.map_or(0.0, |width| (width - start - right) / spaces as f64);
        // The last line of a paragraph isn't stretched.
        let stretch = if last { stretch.min(0.0) } else { stretch };
        let mut moved = start;
        for (n, at) in at.iter_mut().enumerate() {
            at.x += moved;
            if n < end && self.is_space(chars.start + n) {
                at.width += stretch;
                moved += stretch;
            }
        }
    }

    /// Where the left edge is for something this wide that starts at x.
    fn held(&self, width: f64, x: f64) -> f64 {
        match self.b.align {
            Align::Left | Align::Justify => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        }
    }

    /// The largest size on a line, and how far above it the highest letter stands.
    fn reach(&self, chars: &Range<usize>) -> (f64, f64) {
        let sizes = chars.clone().map(|i| (self.style(i).size, self.style(i).rise + ABOVE * self.style(i).size));
        let (size, top) = sizes.fold((0f64, 0f64), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        if chars.is_empty() {
            // An empty line is as high as its line break, or as the text before it.
            let near = self.b.chars.get(chars.end).or(chars.start.checked_sub(1).map(|i| &self.b.chars[i]));
            return (self.b.styles[near.map_or(self.b.style, |c| c.style)].size, 0.0);
        }
        (size, top - ABOVE * size)
    }

    fn baseline(&self, before: &[Line], size: f64) -> f64 {
        let (b, line) = (self.b, before.len());
        let from = b.from.as_ref().filter(|f| (f.line_gap - b.line_gap).abs() < SAME);
        let old = |n: usize| from.and_then(|f| f.lines.get(n)).map(|l| l.baseline);
        let Some(above) = before.last() else { return old(0).unwrap_or(0.0) };
        let gap = old(line).zip(old(line - 1)).map_or(b.line_gap, |(this, above)| this - above);
        // Bigger letters need more room, unless they were that big in the file.
        let usual = b.usual_size;
        let (known, limit) = match from.and_then(|f| f.lines.get(line)) {
            Some(old) => (old.size.max(usual), 1.5),
            None => (usual, 1.01),
        };
        let more = if size > limit * known { (size - known) * b.line_gap / usual } else { 0.0 };
        above.baseline + gap + more
    }

    fn mark_kept(&self, chars: &Range<usize>, at: &mut [At], baseline: f64) {
        let from = self.b.from.as_ref().filter(|f| {
            let same = f.frame.as_coeffs().into_iter().zip(self.b.frame.as_coeffs()).all(|(a, b)| (a - b).abs() < 1e-9);
            same && f.lines.iter().any(|l| (l.baseline - baseline).abs() < SAME)
        });
        for (i, at) in chars.clone().zip(at.iter_mut()) {
            let stays = |w: &&Was| {
                from.is_some_and(|f| (f.lines[w.line].baseline - baseline).abs() < SAME) && (w.x - at.x).abs() < SAME
            };
            at.kept = at.shown && self.originals[i].is_some_and(|w| stays(&w));
        }
    }
}
