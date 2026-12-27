//! Splits boxes into lines and joins them, where the app has guessed wrong which letters belong together.
//!
//! The result is the box that a better guess would have found in the file, with the same text typed into it.

use crate::{
    Char, Mark, Origin, Page, PageFonts, PageText, Style, TextBox,
    blocks::{Align, is_blank},
    layout::{Line, layout},
};
use hayro::vello_cpu::kurbo::{Affine, Point, Vec2};
use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
};

/// A line of a box as it was in the file, with what it says now.
struct Piece<'a> {
    /// Which of the boxes it's from.
    source: usize,
    b: &'a TextBox,
    from: &'a Origin,
    line: usize,
    chars: Vec<&'a Char>,
    /// The space between this line and the next, if it's still there.
    end: Option<&'a Char>,
}

impl Page {
    /// The lines that a box has in the file, each as a box of its own. What was typed since then stays on its
    /// line. Empty if there's only one.
    pub fn split(&self, b: &TextBox) -> Vec<TextBox> {
        let t = self.source.page_text(self.index);
        let pieces = pieces(0, b);
        if pieces.len() < 2 { vec![] } else { pieces.chunks(1).map(|piece| gather(&t, piece)).collect() }
    }

    /// One box for the text of several, in the place of the first. `None` if they aren't turned the same way.
    pub fn join(&self, boxes: &[&TextBox]) -> Option<TextBox> {
        let direction = |b: &TextBox| {
            let [a, b, c, d, ..] = b.frame.as_coeffs();
            [a, b, c, d, 0.0, 0.0]
        };
        let first = direction(boxes.first()?);
        let is_same = |b: &&TextBox| direction(b).iter().zip(first).all(|(a, b)| (a - b).abs() < 1e-3);
        if boxes.len() < 2 || !boxes.iter().all(is_same) {
            return None;
        }
        let fonts = PageFonts::new(&self.source, self.index);
        let pieces: Vec<Piece> = boxes.iter().enumerate().flat_map(|(source, b)| pieces(source, b)).collect();
        let mut added: Vec<&TextBox> = boxes.iter().copied().filter(|b| b.from.is_none()).collect();
        let height = |b: &TextBox| (Affine::new(first).inverse() * b.frame * Point::ORIGIN).y;
        added.sort_by(|a, b| height(a).total_cmp(&height(b)));
        let mut new = if pieces.is_empty() { added.remove(0).clone() } else { gather(fonts.text(), &pieces) };
        take_in(&mut new, &added, &fonts);
        Some(new)
    }
}

/// The lines of a box that's from the file.
fn pieces(source: usize, b: &TextBox) -> Vec<Piece<'_>> {
    let Some(from) = &b.from else { return vec![] };
    let new = |line| Piece { source, b, from, line, chars: vec![], end: None };
    let mut all: Vec<Piece> = (0..from.lines.len()).map(new).collect();
    let mut line = 0;
    for c in &b.chars {
        if let Some(was) = c.was {
            line = was.line;
            if was.place == from.lines[line].count {
                all[line].end = Some(c);
                line += 1;
                continue;
            }
        }
        all[line].chars.push(c);
    }
    all
}

impl<'a> Piece<'a> {
    fn letters(&self) -> &'a [usize] {
        &self.from.letters[self.from.lines[self.line].letters.clone()]
    }

    fn is_unchanged(&self) -> bool {
        let is_same = |(place, c): (usize, &&Char)| c.was.is_some_and(|was| was.place == place && was.style == c.style);
        self.chars.len() == self.from.lines[self.line].count && self.chars.iter().enumerate().all(is_same)
    }

    /// Whether the other piece is the next line of the same box.
    fn is_before(&self, other: &Piece) -> bool {
        self.source == other.source && self.line + 1 == other.line
    }
}

/// Makes one box from lines of others.
fn gather(t: &PageText, pieces: &[Piece]) -> TextBox {
    let lines: Vec<(&[usize], Align)> = pieces.iter().map(|p| (p.letters(), p.from.align)).collect();
    let joined = t.join(&lines, pieces[0].from.frame);
    let mut block = joined.block;
    for p in pieces {
        block.copies.extend(p.from.copies.iter().filter(|copy| p.letters().contains(&copy.0)));
    }
    let mut new = Gathered::new(TextBox::from_block(t, &block), pieces);
    let order: Vec<(usize, &Piece)> =
        joined.rows.iter().enumerate().flat_map(|(row, all)| all.iter().map(move |&p| (row, &pieces[p]))).collect();
    let mut wraps = false;
    for (n, &(row, piece)) in order.iter().enumerate() {
        if let Some(&(row_before, before)) = n.checked_sub(1).map(|n| &order[n]) {
            new.connect(t, before, piece, row != row_before && joined.breaks[row_before]);
            wraps |= row != row_before && new.chars.last().is_some_and(|c| c.text != "\n");
        }
        new.add(t, piece);
    }
    let first = order[0].1;
    let Gathered { mut b, chars, .. } = new;
    b.chars = chars;
    if !wraps {
        // Lines that aren't a paragraph are as wide as their text.
        b.width = None;
        b.from.iter_mut().for_each(|from| from.width = None);
    }
    if first.b.frame != first.from.frame {
        b.frame = first.b.frame * first.from.frame.inverse() * b.frame;
    }
    b.space = b.space.or(first.b.space);
    b.adjust_size();
    b
}

/// A box that's being put together.
struct Gathered {
    /// As it would be without the changes.
    b: TextBox,
    chars: Vec<Char>,
    /// Where each letter is in it.
    places: HashMap<usize, Range<usize>>,
    /// What became of the styles of each source.
    styles: HashMap<(usize, usize), usize>,
}

impl Gathered {
    fn new(b: TextBox, pieces: &[Piece]) -> Self {
        let mut places: HashMap<usize, Range<usize>> = HashMap::new();
        for (i, c) in b.chars.iter().enumerate() {
            if let Some(id) = c.was.and_then(|was| was.letter) {
                places.entry(id).or_insert(i..i).end = i + 1;
            }
        }
        let mut styles = HashMap::new();
        for (piece, c) in pieces.iter().flat_map(|p| p.chars.iter().map(move |c| (p, c))) {
            if let Some((was, place)) = c.was.and_then(|was| Some((was, places.get(&was.letter?)?))) {
                styles.entry((piece.source, was.style)).or_insert(b.chars[place.start + was.part].style);
            }
        }
        Self { b, chars: vec![], places, styles }
    }

    /// The characters that a piece has in the file.
    fn span(&self, t: &PageText, piece: &Piece) -> RangeInclusive<usize> {
        let mut inked = piece.letters().iter().filter(|id| !is_blank(&t.letters[**id])).map(|id| &self.places[id]);
        let first = inked.next().expect("a line has letters");
        first.start..=inked.next_back().unwrap_or(first).end - 1
    }

    fn add(&mut self, t: &PageText, piece: &Piece) {
        let span = self.span(t, piece);
        if piece.is_unchanged() {
            return self.chars.extend_from_slice(&self.b.chars[span]);
        }
        for c in &piece.chars {
            let c = self.adopt(piece, c, span.clone());
            self.chars.push(c);
        }
    }

    /// Puts something between two pieces that are next to each other now.
    fn connect(&mut self, t: &PageText, before: &Piece, piece: &Piece, is_break: bool) {
        let between = self.span(t, before).end() + 1..*self.span(t, piece).start();
        if before.is_before(piece) {
            // Whatever is there now.
            if let Some(end) = before.end {
                let mut end = self.adopt(before, end, between.start..=between.start);
                end.was = self.b.chars[between].first().and_then(|c| c.was);
                self.chars.push(end);
            }
            return;
        }
        let Some(last) = self.chars.last().filter(|c| c.text != "\n") else { return };
        if is_break {
            self.chars.push(Char { text: "\n".into(), was: None, instead: None, soft: false, ..last.clone() });
        } else if last.text != " " {
            self.chars.extend_from_slice(&self.b.chars[between]);
        }
    }

    /// Finds out what a character of a source is here.
    fn adopt(&mut self, piece: &Piece, c: &Char, span: RangeInclusive<usize>) -> Char {
        let to_new = self.b.frame.inverse() * piece.from.frame;
        let was = c.was.and_then(|was| match was.letter {
            Some(id) => self.places.get(&id).map(|place| place.start + was.part),
            // A gap that people see as a space.
            None => {
                let x = (to_new * Point::new(was.x, 0.0)).x;
                let is_it = |i: &usize| {
                    self.b.chars[*i].was.is_some_and(|here| here.letter.is_none() && (here.x - x).abs() < 1e-3)
                };
                span.into_iter().find(is_it)
            }
        });
        let known = was.map(|i| &self.b.chars[i]);
        let is_same = c.was.is_some_and(|was| was.style == c.style);
        let (soft, style) = (known.is_some_and(|c| c.soft), known.filter(|_| is_same).map(|c| c.style));
        let was = known.and_then(|c| c.was);
        let style = style.unwrap_or_else(|| self.style(piece, c.style));
        Char { text: c.text.clone(), style, was, instead: c.instead, soft }
    }

    /// What became of a style.
    fn style(&mut self, piece: &Piece, style: usize) -> usize {
        if let Some(&known) = self.styles.get(&(piece.source, style)) {
            return known;
        }
        let marks = &self.b.from.as_ref().expect("it's from the file").marks;
        let is_same = |a: &Mark, b: &Mark| {
            let shapes = |m: &Mark| m.parts.iter().flat_map(|part| part.shapes.clone()).collect::<Vec<_>>();
            a.kind == b.kind && shapes(a).iter().any(|shape| shapes(b).contains(shape))
        };
        let old = &piece.b.styles[style];
        let mut new = Style { marks: vec![], ..old.clone() };
        for mark in old.marks.iter().map(|&mark| &piece.from.marks[mark]) {
            new.marks.extend(marks.iter().position(|here| is_same(here, mark)));
        }
        new.marks.sort_unstable();
        new.marks.dedup();
        let new = self.b.style_index(new);
        self.styles.insert((piece.source, style), new);
        new
    }
}

/// Some added texts beside each other, and the line of the box that they're level with.
struct Row<'a> {
    y: f64,
    line: Option<usize>,
    /// Each with where it starts.
    texts: Vec<(f64, &'a TextBox)>,
}

/// Puts the text of boxes that were added on the page into another one, where it is between that one's lines.
/// Those stay where they are.
fn take_in(b: &mut TextBox, added: &[&TextBox], fonts: &PageFonts) {
    let old = layout(b, fonts);
    let row = |(line, l): (usize, &Line)| Row { y: l.baseline, line: Some(line), texts: vec![] };
    let mut rows: Vec<Row> = old.lines.iter().enumerate().map(row).collect();
    for text in added {
        let first = &layout(text, fonts).lines[0];
        let start = first.at.first().map_or(0.0, |at| at.x);
        let at = b.frame.inverse() * text.frame * Point::new(start, first.baseline);
        let is_level = |row: &&mut Row| (row.y - at.y).abs() < 0.3 * b.usual_size;
        match rows.iter_mut().find(is_level) {
            Some(row) => row.texts.push((at.x, text)),
            None => rows.push(Row { y: at.y, line: None, texts: vec![(at.x, text)] }),
        }
    }
    rows.sort_by(|a, b| a.y.total_cmp(&b.y));
    rows.iter_mut().for_each(|row| row.texts.sort_by(|a, b| a.0.total_cmp(&b.0)));

    // From the end to the start, so that places further up stay the same.
    let mut first = 0;
    for n in (0..rows.len()).rev() {
        let texts: Vec<(f64, &TextBox)> = rows[n].texts.clone();
        let above = rows[..=n].iter().rev().find_map(|row| row.line);
        let Some((line, ink)) = above.map(|i| (i, end_of_ink(b, &old.lines[i]))) else {
            first += put_in(b, 0, "", &texts, "\n");
            continue;
        };
        if rows[n].line.is_some() {
            let at = &old.lines[line].at;
            let middle = at.first().zip(at.last()).map_or(0.0, |(a, b)| (a.x + b.x + b.width) / 2.0);
            let (before, after) = texts.split_at(texts.partition_point(|text| text.0 < middle));
            put_in(b, ink, " ", after, "");
            let count = put_in(b, old.lines[line].chars.start, "", before, " ");
            first += if line == 0 { count } else { 0 };
            continue;
        }
        // The line above ends here now. If it was wrapped, there's a space.
        let place = if line + 1 == old.lines.len() { old.lines[line].chars.end } else { ink };
        if b.chars.get(place).is_some_and(|c| c.text == " ") {
            b.replace(place..place + 1, "\n", None);
        }
        put_in(b, place, "\n", &texts, "");
    }

    let new = layout(b, fonts);
    let line = &new.lines[new.line_of(first.into())];
    let mut by = Vec2::new(0.0, old.lines[0].baseline - line.baseline);
    // A text on one line starts where its first word was.
    let start = |line: &Line| line.at.first().map_or(0.0, |at| at.x);
    if let Some(row) = rows.iter().find(|row| row.line == Some(0))
        && let Some((x, _)) = row.texts.first().filter(|text| text.0 < start(&old.lines[0]))
        && (old.lines.len(), b.align) == (1, Align::Left)
    {
        by.x = x - start(&old.lines[0]);
    }
    b.frame *= Affine::translate(by);
}

/// Where a line ends, without the space at its end.
fn end_of_ink(b: &TextBox, line: &Line) -> usize {
    line.chars.end - usize::from(b.chars[line.chars.clone()].last().is_some_and(|c| c.text == " "))
}

/// Puts some texts into a box, with spaces between them. Returns how many characters that were.
fn put_in(b: &mut TextBox, at: usize, before: &str, texts: &[(f64, &TextBox)], after: &str) -> usize {
    if texts.is_empty() {
        return 0;
    }
    let count = b.chars.len();
    let mut place = b.replace(at..at, before, None);
    for (n, (_, text)) in texts.iter().enumerate() {
        place = b.replace(place..place, if n > 0 { " " } else { "" }, None);
        for c in &text.chars {
            place = b.replace(place..place, &c.text, Some(text.styles[c.style].clone()));
            b.chars[place - 1].instead = c.instead;
        }
    }
    b.replace(place..place, after, None);
    b.chars.len() - count
}
