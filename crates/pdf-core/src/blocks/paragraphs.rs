//! Joins lines into paragraphs, and finds out on which side each text is held.
//!
//! Where it isn't clear, lines stay apart: that way, editing one never moves another.

use super::edges::Edges;
use super::rows::{Segment, first_word, is_dot, is_number};
use super::{Align, Block, BlockLine, LEAST_SPACE, SPACE, Spot};
use crate::PageText;
use hayro::vello_cpu::kurbo::{Affine, Rect};
use std::collections::HashMap;

/// Lines further apart than this don't belong together, in font sizes.
const FURTHEST: f64 = 2.5;
/// How many lines above and below are looked at.
const NEAR: usize = 200;
/// A line with fewer words than this can be a text of its own, such as "Seat 12A".
const FEW_WORDS: usize = 4;

/// Lines below each other that look alike, evenly spaced and lined up.
struct Stack {
    lines: Vec<usize>,
    /// What lines up.
    left: bool,
    center: bool,
    right: bool,
    /// The distance between lines.
    gap: Option<f64>,
}

pub(super) fn blocks(page: &PageText, mut segments: Vec<Segment>, edges: &Edges, to_level: Affine) -> Vec<Block> {
    segments.sort_by(|a, b| a.y.total_cmp(&b.y));
    let area = to_level.transform_rect_bbox(page.area);
    let margins = segments.iter().fold((f64::MAX, f64::MIN), |m, s| (m.0.min(s.left), m.1.max(s.right)));
    let mut guess = Guess { page, segments: &segments, edges, area, margins, below: vec![], above: vec![] };
    guess.below = (0..segments.len()).map(|i| guess.neighbour(i, true)).collect();
    guess.above = (0..segments.len()).map(|i| guess.neighbour(i, false)).collect();
    let to_page = to_level.inverse();
    let mut blocks = vec![];
    for stack in guess.stacks() {
        for lines in guess.split(&stack) {
            let align = if lines.len() == 1 { guess.align_of(lines[0]) } else { guess.align(&lines, &stack) };
            blocks.push(guess.block(&lines, &stack, align, to_page));
        }
    }
    blocks
}

/// One box for all of these lines, and which of them end where they do on purpose. A single one is held at the
/// given side.
pub(super) fn join(page: &PageText, segments: Vec<Segment>, align: Align, to_page: Affine) -> (Block, Vec<bool>) {
    let to_level = to_page.inverse();
    let area = to_level.transform_rect_bbox(page.area);
    let edges = Edges::new(&[], to_level);
    let guess =
        Guess { page, segments: &segments, edges: &edges, area, margins: (0.0, 0.0), below: vec![], above: vec![] };
    let lines: Vec<usize> = (0..segments.len()).collect();
    let near = |p: &[Segment], of: fn(&Segment) -> f64| (of(&p[0]) - of(&p[1])).abs() < 0.1 * p[0].size;
    let all_near = |from: usize, of: fn(&Segment) -> f64| segments[from..].windows(2).all(|p| near(p, of));
    let (center, right) = (all_near(0, |s| (s.left + s.right) / 2.0), all_near(0, |s| s.right));
    // The first line of a paragraph may start further right. Text that lines up nowhere is held at its left.
    let left = all_near(1, |s| s.left) || !(center || right);
    let stack = Stack { lines, left, center, right, gap: None };
    let align = match align {
        _ if segments.len() > 1 => guess.align(&stack.lines, &stack),
        Align::Justify => Align::Left,
        align => align,
    };
    let pairs = || stack.lines.windows(2);
    // In an address, most lines end before they're full.
    let is_list = 2 * pairs().filter(|p| guess.fits(&stack, p[0], p[1])).count() >= segments.len() - 1;
    let is_short = |line: usize| guess.read(&segments[line].spots).split_whitespace().count() < FEW_WORDS;
    let is_break = |p: &[usize]| {
        let (a, b) = (&segments[p[0]], &segments[p[1]]);
        let gap = (b.y - a.y) / a.size.max(b.size);
        guess.fits(&stack, p[0], p[1])
            || (is_list || is_short(p[0])) && guess.goes_on(p[0], p[1]) <= 0
            || !(0.7..FURTHEST).contains(&gap)
    };
    (guess.block(&stack.lines, &stack, align, to_page), pairs().map(is_break).collect())
}

struct Guess<'a> {
    page: &'a PageText,
    /// From top to bottom.
    segments: &'a [Segment],
    edges: &'a Edges,
    /// The page.
    area: Rect,
    /// How far the text goes to the left and right.
    margins: (f64, f64),
    /// The only piece of text right below or above each one.
    below: Vec<Option<usize>>,
    above: Vec<Option<usize>>,
}

impl Guess<'_> {
    fn stacks(&self) -> Vec<Stack> {
        let mut used = vec![false; self.segments.len()];
        let mut stacks = vec![];
        for first in 0..self.segments.len() {
            if used[first] {
                continue;
            }
            let mut stack = Stack { lines: vec![first], left: true, center: true, right: true, gap: None };
            let mut last = first;
            while let Some(next) = self.next(last) {
                if !self.add(&mut stack, next) {
                    // The last line could also be the indented start of the paragraph below.
                    let before = stack.lines.len().checked_sub(2).map(|i| stack.lines[i]);
                    let mut other = Stack { lines: vec![last], left: true, center: true, right: true, gap: None };
                    if before.is_some_and(|b| self.fits(&stack, b, last)) && self.add(&mut other, next) {
                        used[last] = false;
                        stack.lines.pop();
                    }
                    break;
                }
                used[next] = true;
                last = next;
            }
            stacks.push(stack);
        }
        stacks
    }

    /// The line below, if there's nothing else between the two.
    fn next(&self, line: usize) -> Option<usize> {
        self.below[line].filter(|&next| self.above[next] == Some(line))
    }

    /// The only piece of text right below or above this one. `None` if there are several, as in a table.
    fn neighbour(&self, own: usize, below: bool) -> Option<usize> {
        let s = &self.segments[own];
        let others: Box<dyn Iterator<Item = usize>> =
            if below { Box::new(own + 1..self.segments.len()) } else { Box::new((0..own).rev()) };
        let mut found: Option<usize> = None;
        for i in others.take(NEAR) {
            let o = &self.segments[i];
            let (em, away) = (s.size.max(o.size), (o.y - s.y).abs());
            if away < 0.3 * em || o.left >= s.right || o.right <= s.left {
                continue;
            }
            match found {
                None if away > FURTHEST * em => return None,
                None => found = Some(i),
                Some(first) if (o.y - self.segments[first].y).abs() < 0.3 * em => return None,
                Some(_) => break,
            }
        }
        found
    }

    /// Adds a line to a stack if it fits in.
    fn add(&self, stack: &mut Stack, next: usize) -> bool {
        let last = stack.lines[stack.lines.len() - 1];
        let (a, b) = (&self.segments[last], &self.segments[next]);
        let em = a.size.max(b.size);
        let gap = b.y - a.y;
        // Browsers put lines on whole pixels, which matters for small text.
        let even = gap > 0.7 * em && stack.gap.is_none_or(|g| (gap - g).abs() < (0.08 * em).max(0.8));
        // The end of a paragraph can be in another style, such as a link.
        let goes_on = || stack.lines.len() > 1 && (a.size - b.size).abs() < 0.04 * em && !self.ends_sentence(a);
        if !even || !(self.look_alike(a, b) || goes_on()) {
            return false;
        }
        if self.edges.separate(a, b) || self.has_marker(next) || self.has_dots(last) {
            return false;
        }
        // A heading is further away from its text than the text's own lines are from each other.
        let closer =
            |after: usize| self.segments[after].y - b.y < 0.85 * gap && self.look_alike(b, &self.segments[after]);
        if stack.lines.len() == 1 && self.next(next).is_some_and(closer) {
            return false;
        }
        let near = |a: f64, b: f64| (a - b).abs() < 0.1 * em;
        // The first line of a paragraph may start further right.
        let indented = stack.lines.len() == 1 && (0.3 * em..5.0 * em).contains(&(a.left - b.left));
        let left = stack.left && (near(a.left, b.left) || indented);
        let center = stack.center && near(a.left + a.right, b.left + b.right);
        let right = stack.right && near(a.right, b.right);
        if !(left || center || right) {
            return false;
        }
        *stack = Stack { left, center, right, gap: Some(gap), lines: std::mem::take(&mut stack.lines) };
        stack.lines.push(next);
        true
    }

    /// Both have the same font, size and colour, or the second goes on in the style the first one ends with.
    fn look_alike(&self, a: &Segment, b: &Segment) -> bool {
        let same = |a: &Spot, b: &Spot| (a.size - b.size).abs() < 0.04 * a.size && self.style(a) == self.style(b);
        let goes_on = a.inked().next_back().zip(b.inked().next()).is_some_and(|(end, start)| same(end, start));
        goes_on || self.main_letter(a).zip(self.main_letter(b)).is_some_and(|(a, b)| same(a, b))
    }

    fn style(&self, spot: &Spot) -> (&str, usize, Option<[u8; 4]>) {
        let letter = &self.page.letters[spot.id];
        let name = self.page.fonts[letter.font].name.as_str();
        // Several fonts in a file can be parts of the same one.
        (name, if name.is_empty() { letter.font } else { 0 }, letter.color)
    }

    /// A letter in the style that most of a line has.
    fn main_letter<'s>(&self, s: &'s Segment) -> Option<&'s Spot> {
        let mut count: HashMap<_, (usize, &Spot)> = HashMap::new();
        s.inked().for_each(|spot| count.entry(self.style(spot)).or_insert((0, spot)).0 += 1);
        count.into_values().max_by_key(|(n, spot)| (*n, spot.id)).map(|(_, spot)| spot)
    }

    /// Cuts a stack into paragraphs and single lines.
    fn split(&self, stack: &Stack) -> Vec<Vec<usize>> {
        let mut parts = vec![vec![stack.lines[0]]];
        for pair in stack.lines.windows(2) {
            if self.fits(stack, pair[0], pair[1]) {
                parts.push(vec![]);
            }
            parts.last_mut().expect("there's always one").push(pair[1]);
        }
        let single = |part: Vec<usize>| part.into_iter().map(|line| vec![line]).collect();
        let lines = |part: Vec<usize>| if self.is_paragraph(&part, stack) { vec![part] } else { single(part) };
        parts.into_iter().flat_map(lines).collect()
    }

    /// The first word of a line would have fitted on the one above, so the break is there on purpose.
    fn fits(&self, stack: &Stack, above: usize, below: usize) -> bool {
        let (a, b) = (&self.segments[above], &self.segments[below]);
        let used = if stack.left { a.right - self.edge(stack) } else { a.right - a.left };
        let full = self.full_width(stack);
        // Programs don't all measure text the same way, so it takes more than that if the text goes on.
        let slack = if self.goes_on(above, below) > 0 { 0.25 * full } else { 0.0 };
        used + SPACE * a.size + word_width(b) + slack <= full
    }

    /// Weighs what speaks for one text that wraps, and what for separate lines such as an address.
    fn is_paragraph(&self, lines: &[usize], stack: &Stack) -> bool {
        let (em, edge, full) = (self.segments[lines[0]].size, self.edge(stack), self.full_width(stack));
        let one_word = |&i: &usize| first_word(&self.segments[i].spots).len() == self.segments[i].inked().count();
        let words = lines.iter().all(one_word);
        let is_text = lines.iter().any(|&i| self.read(&self.segments[i].spots).contains(char::is_alphabetic));
        if lines.len() < 2 || words && lines.len() > 2 || !is_text {
            return false;
        }
        let mut score: i32 = lines.windows(2).map(|p| self.goes_on(p[0], p[1])).sum();
        let room = lines.windows(2).map(|p| self.was_full(p[0], p[1], stack)).sum::<i32>().max(-3);
        score += room;
        if room >= 0 {
            score += i32::from(full > 20.0 * em) + i32::from(full > 30.0 * em);
        }
        score += i32::from(lines.len() > 3) + i32::from(lines.len() > 5);
        // Many lines that are all about as long are a block of text.
        let width = |&i: &usize| {
            if stack.left { self.segments[i].right - edge } else { self.segments[i].right - self.segments[i].left }
        };
        if lines.len() > 3 && lines[..lines.len() - 1].iter().all(|i| width(i) > 0.75 * full) {
            score += 2;
        }
        // Lines that are stretched to the same width have different spaces.
        let long = lines.iter().filter(|i| width(i) > full - 0.1 * em);
        let spaces: Vec<f64> = long.filter_map(|&i| mean_space(&self.segments[i])).collect();
        if stack.left && spaces.windows(2).any(|p| (p[0] - p[1]).abs() > 0.003) {
            score += 2;
        }
        // In a table, every row has something beside it at the same place.
        let is_row = |p: &[usize]| self.beside(p[0]) < f64::MAX && self.same_beside(p[0], p[1]);
        let far = stack.gap.is_some_and(|g| g > 1.8 * em);
        score -= 2 * (i32::from(words) + i32::from(far) + i32::from(lines.windows(2).all(is_row)));
        score > 0
    }

    /// Whether a text goes on after a line break, as far as its words show. Below 0, it doesn't.
    fn goes_on(&self, a: usize, b: usize) -> i32 {
        let (a, b) = (&self.segments[a], &self.segments[b]);
        let (above, below) = (self.read(&a.spots), self.read(&b.spots));
        let word = self.read(&b.spots[first_word(&b.spots)]);
        let mut end = above.trim_end().chars().rev();
        if matches!(end.next(), Some('-' | '‐')) && end.next().is_some_and(char::is_alphabetic) {
            return 2;
        }
        let address = word.contains('@') || word.starts_with("www.") || word.contains("://");
        let first = |text: &str| text.chars().find(|c| c.is_alphanumeric());
        match first(&word) {
            _ if is_number(&word) => -2,
            // Such as "Seat: 12A" above "Class: Economy", or two prices.
            _ if has_label(&above) && has_label(&below) => -3,
            Some(c) if c.is_numeric() && first(&above).is_some_and(char::is_numeric) => -3,
            Some(c) if c.is_lowercase() && !address => 2,
            Some(_) if !self.ends_sentence(a) => -1,
            _ => 0,
        }
    }

    fn read(&self, spots: &[Spot]) -> String {
        self.page.read(&spots.iter().map(|s| s.id).collect::<Vec<_>>())
    }

    fn ends_sentence(&self, s: &Segment) -> bool {
        let last = s.inked().next_back().and_then(|s| self.page.letters[s.id].text.chars().last());
        last.is_some_and(|c| ".!?:;…)\"”’»".contains(c))
    }

    /// Whether a line ends because there was no more room. Below 0, there was.
    fn was_full(&self, line: usize, next: usize, stack: &Stack) -> i32 {
        let (s, edge) = (&self.segments[line], self.edge(stack));
        let em = s.size;
        let needed = s.right + SPACE * em + word_width(&self.segments[next]);
        let (beside, cell) = (self.beside(line), self.edges.cell(s).map_or(f64::MAX, |c| c.1));
        let filled = |limit: f64| s.right - edge > 0.6 * (limit - edge);
        if !stack.left {
            let room = self.edges.cell(s).map_or(0.85 * self.area.width(), |(x0, x1)| x1 - x0);
            return 2 * i32::from(beside == f64::MAX && needed - s.left > room);
        }

        // Other lines that start at the same place show how far the text goes there.
        let others = self.around(line).filter(|i| !stack.lines.contains(i)).map(|i| &self.segments[i]);
        let others = others.filter(|o| (o.left - edge).abs() < 0.1 * em && (o.size - em).abs() < 0.15 * em);
        let reach = others.map(|o| o.right).filter(|&right| right < beside.min(cell)).reduce(f64::max);
        if let Some(reach) = reach.filter(|&r| r > s.right - 2.0 * em) {
            return if needed <= reach { -2 } else { 2 * i32::from(filled(reach)) };
        }
        // Otherwise it's the cell around it, the text beside it, or the margin of the page.
        if cell < beside || beside < f64::MAX && !self.same_beside(line, next) {
            let (limit, padding) = if cell < beside { (cell, 1.5) } else { (beside, 5.0) };
            return if needed > limit {
                2 * i32::from(filled(limit))
            } else {
                -i32::from(needed + padding * em < limit)
            };
        }
        let margin = edge - self.area.x0;
        let has_margins = beside == f64::MAX && (0.0..0.25 * self.area.width()).contains(&margin);
        match self.area.x1 - margin {
            limit if !has_margins || s.right > limit + em => 0,
            limit => {
                if needed > limit {
                    1
                } else {
                    -1
                }
            }
        }
    }

    /// Where the next text to the right of a line starts.
    fn beside(&self, line: usize) -> f64 {
        let s = &self.segments[line];
        self.in_row(line).filter(|o| o.left >= s.right).map(|o| o.left).fold(f64::MAX, f64::min)
    }

    fn same_beside(&self, a: usize, b: usize) -> bool {
        (self.beside(a) - self.beside(b)).abs() < 0.1 * self.segments[a].size
    }

    /// There's a bullet or a number in front of this line.
    fn has_marker(&self, line: usize) -> bool {
        let s = &self.segments[line];
        self.in_row(line).filter(|o| o.right <= s.left && s.left - o.right < 4.0 * s.size).any(|o| {
            let text: String = o.inked().map(|s| self.page.letters[s.id].text.as_str()).collect();
            let mut letters = text.chars();
            let bullet = letters.next().is_none_or(|c| !c.is_alphanumeric()) && letters.next().is_none();
            bullet || is_number(&text)
        })
    }

    /// Dots lead from this line to something further right.
    fn has_dots(&self, line: usize) -> bool {
        let is_dots = |o: &Segment| o.inked().all(|s| is_dot(self.page, s));
        self.in_row(line).any(|o| o.left >= self.segments[line].right && is_dots(o))
    }

    /// Everything else at the same height.
    fn in_row(&self, line: usize) -> impl Iterator<Item = &Segment> {
        let s = &self.segments[line];
        self.around(line).map(|i| &self.segments[i]).filter(|o| (o.y - s.y).abs() < 0.5 * s.size)
    }

    fn around(&self, line: usize) -> impl Iterator<Item = usize> + use<> {
        (line.saturating_sub(NEAR)..(line + NEAR).min(self.segments.len())).filter(move |&i| i != line)
    }

    /// Where the lines start. The first one may be indented.
    fn edge(&self, stack: &Stack) -> f64 {
        self.segments[stack.lines[1.min(stack.lines.len() - 1)]].left
    }

    /// The width of the longest line.
    fn full_width(&self, stack: &Stack) -> f64 {
        let edge = self.edge(stack);
        let width = |s: &Segment| if stack.left { s.right - edge } else { s.right - s.left };
        stack.lines.iter().map(|&i| width(&self.segments[i])).fold(0.0, f64::max)
    }

    fn block(&self, lines: &[usize], stack: &Stack, align: Align, to_page: Affine) -> Block {
        let first = &self.segments[lines[0]];
        let single = lines.len() == 1;
        let edge = if single { first.left } else { self.segments[lines[1]].left };
        let full = self.full_width(stack);

        let held = match align {
            Align::Left | Align::Justify => edge,
            Align::Center => (first.left + first.right) / 2.0,
            Align::Right => first.right,
        };
        let line = |&i: &usize| {
            let s = &self.segments[i];
            let letters = s.spots.iter().map(|spot| spot.id).collect();
            BlockLine { letters, baseline: s.y - first.y, left: s.left - held, right: s.right - held }
        };
        Block {
            lines: lines.iter().map(line).collect(),
            frame: to_page * Affine::translate((held, first.y)),
            align,
            width: (!single).then_some(full),
            indent: if matches!(align, Align::Left | Align::Justify) { first.left - edge } else { 0.0 },
            copies: vec![],
        }
    }

    fn align(&self, lines: &[usize], stack: &Stack) -> Align {
        let (edge, full) = (self.segments[lines[1]].left, self.full_width(stack));
        if !stack.left {
            return if stack.center { Align::Center } else { Align::Right };
        }
        let em = self.segments[lines[0]].size;
        let is_full = |s: &Segment| (s.right - edge - full).abs() < 0.1 * em;
        let (_, but_last) = lines.split_last().expect("a paragraph has lines");
        let others = || self.around(lines[0]).filter(|i| !lines.contains(i)).map(|i| &self.segments[i]);
        let known = lines.len() > 2 || others().any(|o| (o.left - edge).abs() < 0.1 * em && is_full(o));
        if known && but_last.iter().all(|&i| is_full(&self.segments[i])) { Align::Justify } else { Align::Left }
    }

    /// The side a single line is held at, going by what's above and below it, the cell around it, or the page.
    fn align_of(&self, line: usize) -> Align {
        let s = &self.segments[line];
        let near = |a: f64, b: f64| (a - b).abs() < (0.05 * s.size).max(0.3);
        let (mut left, mut center, mut right) = (0, 0, 0);
        for below in [false, true] {
            let mut others: Vec<usize> = self.around(line).filter(|&i| (i > line) == below).collect();
            others.sort_by_key(|i| i.abs_diff(line));
            let others = others.into_iter().map(|i| &self.segments[i]).filter(|o| o.left < s.right && o.right > s.left);
            // With the same width, all edges line up, and that says nothing.
            let others = others.filter(|o| !near((o.right - o.left) / 3.0, (s.right - s.left) / 3.0));
            for (n, o) in others.enumerate() {
                // What's right above or below counts most. Further away it can be a coincidence.
                let weight = if n == 0 { 2 } else { 1 };
                if near(o.left, s.left) {
                    left += weight;
                } else if n < 8 && near(o.right, s.right) {
                    right += weight;
                } else if n < 8 && near((o.left + o.right) / 2.0, (s.left + s.right) / 2.0) {
                    center += weight;
                }
            }
        }
        let most = left.max(right).max(center);
        if most == left && left > 0 {
            return Align::Left;
        } else if most > 1 {
            return if most == right { Align::Right } else { Align::Center };
        }
        let em = s.size;
        let cell = self.edges.cell(s).map(|(x0, x1)| (s.left - x0, x1 - s.right));
        match cell {
            Some((before, after)) if (before - after).abs() < 0.15 * em && before > 0.5 * em => Align::Center,
            Some((before, after)) if after < 1.2 * em && before > 1.5 * em && before > 2.0 * after => Align::Right,
            Some(_) => Align::Left,
            None if near((s.left + s.right) / 2.0, self.area.center().x) => Align::Center,
            // Such as a page number at the right margin.
            None if s.left > (self.margins.0 + self.margins.1) / 2.0 && near(s.right, self.margins.1) => Align::Right,
            None => Align::Left,
        }
    }
}

/// Starts with something like "Seat:".
fn has_label(text: &str) -> bool {
    text.split_whitespace().take(4).any(|word| word.len() > 1 && word.ends_with(':'))
}

/// How wide the spaces of a line are, in font sizes.
fn mean_space(s: &Segment) -> Option<f64> {
    let inked: Vec<&Spot> = s.inked().collect();
    let gaps = inked.windows(2).map(|p| (p[1].x - p[0].right) / s.size).filter(|&gap| gap > LEAST_SPACE);
    let (count, sum) = gaps.fold((0, 0.0), |(count, sum), gap| (count + 1, sum + gap));
    (count > 0).then(|| sum / f64::from(count))
}

fn word_width(s: &Segment) -> f64 {
    let word = first_word(&s.spots);
    s.spots[word].iter().map(|spot| spot.right).fold(s.left, f64::max) - s.left
}
