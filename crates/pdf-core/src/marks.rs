//! Underlines, strike-throughs, marker and links belong to some of a box's letters, and follow them.
//!
//! In a PDF they're only lines and areas that happen to be in the right place. One belongs to some words
//! if its ends line up with them. Everything else stays where it is, such as the lines of a table.

use crate::{
    Color, PageText, Setting, SettingKind, ShapeKind, StreamKind, TextBox,
    layout::{At, Line},
    letters::{around, corners},
};
use hayro::vello_cpu::kurbo::{Affine, Point, Rect, Vec2};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

/// How far from the letters the ends of a line or marker may be, in font sizes.
const OFF: f64 = 0.15;
/// The same for links. Nobody sees where those end.
const LINK_OFF: f64 = 0.3;
/// Things this close are meant to be in the same place, in font sizes.
const SAME: f64 = 0.03;
/// The widest gap that a letter leaves in an underline, in font sizes.
const GAP: f64 = 1.2;
/// Lines are thinner than this, in font sizes.
const THIN: f64 = 0.3;

/// Something that belongs to some letters of a box.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub kind: MarkKind,
    /// Where it was in the file, on one line after the other.
    pub parts: Vec<MarkPart>,
    /// It has the colour of its letters, so it also gets their new one.
    pub(crate) same_color: bool,
    /// It was drawn after its letters.
    pub(crate) above: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// An underline or strike-through.
    Line,
    /// Marker behind the letters.
    Area,
    /// A link, or a highlight from another program: one of [`PageText::notes`].
    Note(usize),
}

/// What a mark was on one line of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkPart {
    pub line: usize,
    /// Which characters of that line it belongs to, as in [`Was::place`](crate::Was::place).
    pub places: Range<usize>,
    /// Which of [`PageText::shapes`] it is, or which of the note's areas.
    pub(crate) shapes: Vec<usize>,
    /// How far it reaches beyond its letters on both sides.
    left: f64,
    right: f64,
    /// How far below the baseline it starts and ends.
    top: f64,
    bottom: f64,
    /// The size of its letters.
    size: f64,
}

/// How a mark changes because its letters did.
pub(crate) struct Moved {
    /// Which of `Origin::marks`.
    pub mark: usize,
    /// The parts that don't stay as they are.
    pub gone: Vec<usize>,
    pub drawn: Vec<Drawn>,
}

pub(crate) struct Drawn {
    /// On the page. For notes, the corners are in the order that PDFs have them.
    pub areas: Vec<[Point; 4]>,
    /// The part that shows how it looks.
    pub like: usize,
    pub color: Option<[u8; 3]>,
    /// None of its letters is still where it was.
    pub is_new: bool,
}

/// One line of a box, as it was in the file.
struct Row {
    baseline: f64,
    size: f64,
    cells: Vec<Cell>,
}

#[derive(Clone, Copy)]
struct Cell {
    left: f64,
    right: f64,
    size: f64,
    /// Extra room after it.
    spacing: f64,
    is_blank: bool,
    /// It reaches down to where an underline is.
    hangs: bool,
    is_letter: bool,
}

/// A line or area near the box that isn't turned compared to its text.
#[derive(Clone, Copy)]
struct Bar {
    id: usize,
    r: Rect,
}

/// Finds everything that belongs to the letters of a box and makes it a part of their style.
pub(crate) fn find(t: &PageText, b: &mut TextBox) -> Vec<Mark> {
    let baselines: Vec<f64> = b.from.iter().flat_map(|from| &from.lines).map(|line| line.baseline).collect();
    let mut rows: Vec<Row> = baselines.iter().map(|&baseline| Row { baseline, size: 0.0, cells: vec![] }).collect();
    let mut starts = vec![usize::MAX; rows.len()];
    for (i, c) in b.chars.iter().enumerate() {
        let (Some(was), style) = (c.was, &b.styles[c.style]) else { continue };
        if was.letter.is_none() && was.width == 0.0 {
            // This stands for the line break. Nothing can be below it.
            continue;
        }
        let row = &mut rows[was.line];
        starts[was.line] = starts[was.line].min(i);
        row.size = row.size.max(style.size);
        row.cells.push(Cell {
            left: was.x,
            right: was.x + was.width,
            size: style.size,
            spacing: style.spacing,
            is_blank: c.text == " ",
            hangs: hangs(&c.text),
            is_letter: c.text.chars().all(char::is_alphabetic),
        });
    }
    let first_letter = b.chars.iter().find_map(|c| c.was?.letter);
    let Some(letter) = first_letter.map(|id| &t.letters[id]) else { return vec![] };
    let own_root = root(t, letter.place.stream);
    let near = near(t, b.frame, &rows, own_root);

    let mut marks: Vec<Mark> = vec![];
    for (n, row) in rows.iter().enumerate() {
        for (kind, part) in row.marks(t, n, &near) {
            let shape = &t.shapes[part.shapes[0]];
            // One that goes on where the line before it ended is the same one.
            let before = marks.iter_mut().find(|m| {
                let last = &m.parts[m.parts.len() - 1];
                m.kind == kind
                    && goes_on(&rows, last, &part)
                    && (last.top / last.size - part.top / part.size).abs() < SAME
                    && (last.bottom / last.size - part.bottom / part.size).abs() < SAME
                    && same_paint(t, last.shapes[0], part.shapes[0])
            });
            if let Some(mark) = before {
                mark.parts.push(part);
                continue;
            }
            let chars = &b.chars[starts[n] + part.places.start..starts[n] + part.places.end];
            let Some(letter) = chars.iter().find(|c| c.text != " ").and_then(|c| c.was?.letter) else { continue };
            let show = &t.shows[t.letters[letter].show];
            let same_color = show.stream == shape.stream
                && color_of(&shape.state.settings, shape.kind == ShapeKind::Line)
                    == color_of(&show.state.settings, false);
            let above = shape.after > t.letters[letter].show;
            marks.push(Mark { kind, parts: vec![part], same_color, above });
        }
    }
    let to_box = b.frame.inverse();
    for (id, note) in
        t.notes.iter().enumerate().filter(|(_, note)| own_root == 0 && (note.is_link || note.areas.len() == 1))
    {
        let areas = note.areas.iter().map(|area| around(&area.map(|p| to_box * p)));
        let find = |(i, area)| rows.iter().enumerate().find_map(|(n, row)| row.below_note(n, i, area));
        let parts: Vec<MarkPart> = areas.enumerate().filter_map(find).collect();
        if !parts.is_empty() {
            marks.push(Mark { kind: MarkKind::Note(id), parts, same_color: false, above: true });
        }
    }

    let mut owned: Vec<Vec<usize>> = vec![vec![]; b.chars.len()];
    for (id, mark) in marks.iter().enumerate() {
        let chars = |part: &MarkPart| starts[part.line] + part.places.start..starts[part.line] + part.places.end;
        for (i, part) in mark.parts.iter().enumerate() {
            // The space between two lines belongs to it too.
            let next = mark.parts.get(i + 1).filter(|next| goes_on(&rows, part, next));
            let end = next.map_or(chars(part).end, |next| chars(next).start);
            owned[chars(part).start..end].iter_mut().for_each(|marks| marks.push(id));
        }
    }
    b.set_marks(owned);
    marks
}

/// The page, or the note that a drawing is in.
fn root(t: &PageText, mut stream: usize) -> usize {
    while let StreamKind::Form { parent, .. } = t.streams[stream].kind {
        stream = parent;
    }
    stream
}

fn near(t: &PageText, frame: Affine, rows: &[Row], own_root: usize) -> Vec<Bar> {
    let extent = |row: &Row| {
        let room = 2.0 * row.size;
        let (first, last) = (row.cells.first()?, row.cells.last()?);
        Some(Rect::new(first.left - room, row.baseline - room, last.right + room, row.baseline + room))
    };
    let Some(all) = rows.iter().filter_map(extent).reduce(|a, b| a.union(b)) else { return vec![] };
    let (on_page, to_box) = (around(&corners(all, frame)), frame.inverse());
    let mut near = vec![];
    for (id, shape) in t.shapes.iter().enumerate() {
        let r = shape.bounds();
        if r.x0 > on_page.x1 || r.x1 < on_page.x0 || r.y0 > on_page.y1 || r.y1 < on_page.y0 {
            continue;
        }
        let corners = shape.corners.map(|p| to_box * p);
        let r = around(&corners);
        let is_corner = |p: Point| {
            let near = |a: f64, b: f64| (a - b).abs() < 0.02;
            (near(p.x, r.x0) || near(p.x, r.x1)) && (near(p.y, r.y0) || near(p.y, r.y1))
        };
        if corners.into_iter().all(is_corner) && root(t, shape.stream) == own_root {
            near.push(Bar { id, r });
        }
    }
    near.sort_by(|a, b| a.r.x0.total_cmp(&b.r.x0));
    near
}

/// Whether one part ends where its line does, and the other starts where the next line does.
fn goes_on(rows: &[Row], a: &MarkPart, b: &MarkPart) -> bool {
    let is_blank = |cell: &Cell| cell.is_blank;
    b.line == a.line + 1
        && rows[a.line].cells[a.places.end..].iter().all(is_blank)
        && rows[b.line].cells[..b.places.start].iter().all(is_blank)
}

fn same_paint(t: &PageText, a: usize, b: usize) -> bool {
    let (a, b) = (&t.shapes[a], &t.shapes[b]);
    a.kind == b.kind && a.stream == b.stream && a.state.settings == b.state.settings
}

/// The instructions that set a colour, written the same for lines and for areas.
fn color_of(settings: &[Setting], is_line: bool) -> Vec<Vec<u8>> {
    let is_color = |s: &&Setting| match s.kind {
        SettingKind::FillSpace | SettingKind::Fill => !is_line,
        SettingKind::StrokeSpace | SettingKind::Stroke => is_line,
        _ => false,
    };
    settings.iter().filter(is_color).map(|s| s.bytes.to_ascii_lowercase()).collect()
}

/// Whether some letter of this text crosses the line below it.
fn hangs(text: &str) -> bool {
    text.nfd().any(|c| {
        matches!(c, 'g' | 'j' | 'p' | 'q' | 'y' | 'J' | 'Q' | 'ƒ' | 'ŋ' | 'þ' | 'ç' | 'ß' | 'ſ')
            || matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '/' | '\\' | '$' | '@' | '_' | '§' | '¶')
            || matches!(c, 'β' | 'γ' | 'ζ' | 'η' | 'μ' | 'µ' | 'ξ' | 'ρ' | 'φ' | 'χ' | 'ψ')
            || matches!(c, 'д' | 'р' | 'у' | 'ф' | 'ц' | 'щ' | 'Д' | 'Ц' | 'Щ' | 'ј')
            // Accents below a letter.
            || matches!(c, '\u{0323}'..='\u{0333}')
    })
}

impl Row {
    /// The lines and areas that belong to letters of this line.
    fn marks(&self, t: &PageText, line: usize, near: &[Bar]) -> Vec<(MarkKind, MarkPart)> {
        let (Some(first), Some(last)) = (self.cells.first(), self.cells.last()) else { return vec![] };
        let is_here = |bar: &&Bar| {
            bar.r.x0 < last.right + OFF * self.size
                && bar.r.x1 > first.left - OFF * self.size
                && bar.r.y0 < self.baseline + 0.7 * self.size
                && bar.r.y1 > self.baseline - 1.5 * self.size
        };
        // One line can be in several pieces, with gaps for the letters that cross it.
        let mut groups: Vec<Vec<Bar>> = vec![];
        for bar in near.iter().filter(is_here) {
            let same = |g: &&mut Vec<Bar>| self.same_line(t, &g[g.len() - 1], bar);
            match groups.iter_mut().rfind(same) {
                Some(group) => group.push(*bar),
                None => groups.push(vec![*bar]),
            }
        }
        let area = |group: &Vec<Bar>| group.iter().map(|bar| bar.r).reduce(|a, b| a.union(b)).unwrap_or_default();
        let areas: Vec<Rect> = groups.iter().map(area).collect();
        let letters: Vec<_> = groups.iter().zip(&areas).map(|(g, r)| self.letters_of(*r, g.len() > 1)).collect();
        let mut found = vec![];
        for (n, (group, &r)) in groups.iter().zip(&areas).enumerate() {
            let Some((kind, places)) = letters[n].clone().filter(|_| group.iter().all(|bar| t.shapes[bar.id].alone))
            else {
                continue;
            };
            // The lines of a table meet other lines, and go on where there's no text.
            let is_next = |other: usize| {
                let o = areas[other];
                let touches = (o.x0 - r.x1).abs().min((o.x1 - r.x0).abs()) <= SAME * self.size;
                touches && (o.y0 - r.y0).abs().max((o.y1 - r.y1).abs()) <= SAME * self.size
            };
            let goes_on = (0..groups.len()).any(|other| other != n && letters[other].is_none() && is_next(other));
            if goes_on || self.meets_others(t, r, near) {
                continue;
            }
            let (first, last) = (self.cells[places.start], self.cells[places.end - 1]);
            let size = self.size_of(&places);
            // Where a letter crosses the end of an underline, it only seems to end early.
            let is_end = |off: f64| group.len() == 1 && off.abs() <= OFF * size;
            let [left, right] = [first.left - r.x0, r.x1 - last.right].map(|off| if is_end(off) { off } else { 0.0 });
            let (top, bottom) = (r.y0 - self.baseline, r.y1 - self.baseline);
            let shapes = group.iter().map(|bar| bar.id).collect();
            found.push((kind, MarkPart { line, places, shapes, left, right, top, bottom, size }));
        }
        found
    }

    /// Leaves out spaces at the end of the line. They go when something else comes after them.
    fn without_end(&self, places: Range<usize>) -> Range<usize> {
        let ink = self.cells.iter().rposition(|c| !c.is_blank).map_or(0, |last| last + 1);
        places.start..places.end.min(ink).max(places.start + 1)
    }

    fn size_of(&self, places: &Range<usize>) -> f64 {
        self.cells[places.clone()].iter().map(|c| c.size).fold(0.0, f64::max)
    }

    /// Whether two pieces are one line with a gap for a letter.
    fn same_line(&self, t: &PageText, a: &Bar, b: &Bar) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= SAME * self.size;
        let gap = b.r.x0 - a.r.x1;
        if a.r.height().max(b.r.height()) > THIN * self.size
            || !near(a.r.y0, b.r.y0)
            || !near(a.r.y1, b.r.y1)
            || !(-SAME * self.size..GAP * self.size).contains(&gap)
            || !same_paint(t, a.id, b.id)
        {
            return false;
        }
        if gap <= SAME * self.size {
            // Lines that meet between two letters belong to different words.
            return !self.cells.iter().any(|c| near(c.right, a.r.x1) || near(c.left, b.r.x0));
        }
        let inside = |c: &&Cell| c.right.min(b.r.x0) - c.left.max(a.r.x1) > 0.0;
        let room = |c: &Cell| c.right.min(b.r.x0) - c.left.max(a.r.x1);
        let blank: f64 = self.cells.iter().filter(inside).filter(|c| c.is_blank).map(room).sum();
        let is_crossed = self.cells.iter().filter(inside).any(|c| c.hangs && room(c) > 0.05 * self.size);
        is_crossed || blank <= 0.1 * self.size
    }

    /// The letters whose ends a line or area lines up with.
    fn letters_of(&self, r: Rect, has_gaps: bool) -> Option<(MarkKind, Range<usize>)> {
        let is_thin = r.height() <= THIN * self.size;
        let mirrored = |c: &Cell| Cell { left: -c.right, right: -c.left, ..*c };
        let reversed: Vec<Cell> = self.cells.iter().rev().map(mirrored).collect();
        let first = start(&self.cells, r.x0, is_thin, has_gaps)?;
        // The room between letters can count as a part of the last one.
        let ends = [0.0, self.cells[first].spacing].map(|room| start(&reversed, room - r.x1, is_thin, has_gaps));
        let last = self.cells.len() - 1 - ends.into_iter().flatten().next()?;
        if first > last || self.cells[first..=last].iter().all(|c| c.is_blank) {
            return None;
        }
        let places = self.without_end(first..last + 1);
        let size = self.size_of(&places);
        let (top, bottom) = ((r.y0 - self.baseline) / size, (r.y1 - self.baseline) / size);
        let middle = (top + bottom) / 2.0;
        let kind = if bottom - top <= THIN {
            let (below, through) = (0.0..0.45, -0.6..-0.1);
            (below.contains(&middle) || through.contains(&middle)).then_some(MarkKind::Line)
        } else {
            (top < -0.5 && bottom > -0.1 && bottom - top < 2.0).then_some(MarkKind::Area)
        };
        kind.map(|kind| (kind, places))
    }

    /// Whether upright lines or the sides of boxes are at the ends of a line or area.
    fn meets_others(&self, t: &PageText, r: Rect, near: &[Bar]) -> bool {
        near.iter().any(|Bar { id, r: o }| {
            let close = |x: f64| (x - r.x0).abs().min((x - r.x1).abs()) <= OFF * self.size;
            let is_side = o.width() < THIN * self.size && close(o.center().x)
                || t.shapes[*id].kind == ShapeKind::Frame && (close(o.x0) || close(o.x1));
            is_side && o.height() > 0.5 * self.size && o.y0 < r.y1 + 1.0 && o.y1 > r.y0 - 1.0
        })
    }

    /// The letters that a note is on, if it's on nothing else.
    fn below_note(&self, line: usize, area: usize, r: Rect) -> Option<MarkPart> {
        let middle = self.baseline - 0.25 * self.size;
        if !(r.y0..r.y1).contains(&middle) || r.height() > 2.2 * self.size {
            return None;
        }
        let inside = |c: &Cell| (r.x0..r.x1).contains(&((c.left + c.right) / 2.0));
        let (first, last) = (self.cells.iter().position(inside)?, self.cells.iter().rposition(inside)?);
        let places = first..last + 1;
        let size = self.size_of(&places);
        let (left, right) = (self.cells[first].left - r.x0, r.x1 - self.cells[last].right);
        let has_ink = self.cells[places.clone()].iter().any(|c| !c.is_blank);
        let places = self.without_end(places);
        (has_ink && left.abs().max(right.abs()) <= LINK_OFF * size).then(|| {
            let (top, bottom) = (r.y0 - self.baseline, r.y1 - self.baseline);
            MarkPart { line, places, shapes: vec![area], left, right, top, bottom, size }
        })
    }
}

/// The first character of a line or area that starts at `x`.
fn start(cells: &[Cell], x: f64, is_thin: bool, has_gaps: bool) -> Option<usize> {
    let off = |i: &usize| (cells[*i].left - x).abs() / cells[*i].size;
    let nearest = (0..cells.len()).min_by(|a, b| off(a).total_cmp(&off(b)))?;
    if off(&nearest) <= SAME {
        return Some(nearest);
    }
    // An underline that seems to start inside a letter, or right behind it, only leaves room for it.
    let is_crossed = |i: &usize| {
        let c = &cells[*i];
        let is_inside = x < c.right - SAME * c.size;
        !c.is_blank && x < c.right + OFF * c.size && (c.hangs || has_gaps && is_inside)
    };
    let next = cells.partition_point(|c| c.left < x);
    if let Some(mut i) = (next.saturating_sub(2)..next).rev().find(is_crossed).filter(|_| is_thin) {
        while i > 0 && cells[i - 1].hangs && cells[i - 1].is_letter {
            i -= 1;
        }
        return Some(i);
    }
    (off(&nearest) <= OFF).then_some(nearest)
}

/// Works out where the marks of a box have to be now.
pub(crate) fn follow(t: &PageText, b: &TextBox, lines: &[Line]) -> Vec<Moved> {
    let marks = b.from.as_ref().map_or(&[][..], |from| &from.marks);
    let new = |(mark, m): (usize, &Mark)| Moved { mark, gone: (0..m.parts.len()).collect(), drawn: vec![] };
    let mut all: Vec<Moved> = marks.iter().enumerate().map(new).collect();
    let is_blank = |(i, _): &(usize, At)| b.chars[*i].text == " ";
    for line in lines {
        let shown: Vec<(usize, At)> =
            line.chars.clone().zip(line.at.iter().copied()).filter(|(_, at)| at.shown).collect();
        let is_wrapped = b.chars.get(line.chars.end).is_some_and(|c| c.text != "\n");
        let last_ink = shown.iter().rfind(|r| !is_blank(r)).map(|r| r.0);
        for (id, mark) in marks.iter().enumerate() {
            let style = |i: usize| &b.styles[b.chars[i].style];
            // Its new colour, if it belongs to this character.
            let look = |i: usize| {
                let color = if let Color::Rgb(rgb) = style(i).color { Some(rgb) } else { None };
                style(i).marks.contains(&id).then(|| color.filter(|_| mark.same_color))
            };
            for run in shown.chunk_by(|x, y| look(x.0) == look(y.0)) {
                let Some(color) = look(run[0].0).filter(|_| !run.iter().all(is_blank)) else { continue };
                // The spaces that a line was wrapped at aren't marked, unless they were before.
                let ends_line = run.last().map(|r| r.0) >= last_ink;
                let ink = run.iter().rposition(|r| !is_blank(r)).map_or(run.len(), |last| last + 1);
                let short = if is_wrapped && ends_line { &run[..ink] } else { run };
                let known = part_at(b, mark, run, line.baseline).or_else(|| part_at(b, mark, short, line.baseline));
                let places = |part: &MarkPart| -> Vec<[Point; 4]> {
                    let place = |&id: &usize| match mark.kind {
                        MarkKind::Note(note) => t.notes[note].areas[id],
                        _ => t.shapes[id].corners,
                    };
                    part.shapes.iter().map(place).collect()
                };
                let is_new = !run.iter().any(|r| r.1.kept && !is_blank(r));
                let drawn = match known {
                    Some((part, by)) => {
                        let old = places(&mark.parts[part]);
                        let areas: Vec<[Point; 4]> = old.iter().map(|area| area.map(|p| by * p)).collect();
                        let off = |(a, b): (&Point, &Point)| (*a - *b).hypot();
                        let off = areas.as_flattened().iter().zip(old.as_flattened()).map(off).fold(0.0, f64::max);
                        if off < 5e-4 && color.is_none() {
                            all[id].gone.retain(|&gone| gone != part);
                            continue;
                        }
                        Drawn { areas, like: part, color, is_new }
                    }
                    None => {
                        let was = b.chars[short[0].0].was;
                        let is_like =
                            |p: &MarkPart| was.is_some_and(|w| w.line == p.line && p.places.contains(&w.place));
                        let like = mark.parts.iter().position(is_like).unwrap_or(0);
                        let (from, end) = (&mark.parts[like], short[short.len() - 1].1);
                        let size = short.iter().map(|r| style(r.0).size).fold(0.0, f64::max);
                        let times = size / from.size;
                        let right = mark.parts[mark.parts.len() - 1].right;
                        let area = Rect::new(
                            short[0].1.x - mark.parts[0].left * times,
                            line.baseline + from.top * times,
                            end.x + end.width + right * times,
                            line.baseline + from.bottom * times,
                        );
                        let [a, b, c, d] = corners(area, b.frame);
                        let is_note = matches!(mark.kind, MarkKind::Note(_));
                        let area = if is_note { [a, b, d, c] } else { [a, b, c, d] };
                        Drawn { areas: vec![area], like, color, is_new }
                    }
                };
                all[id].drawn.push(drawn);
            }
        }
    }
    all.retain(|m| !m.gone.is_empty() || !m.drawn.is_empty());
    all
}

/// The part of a mark that some characters had in the file, and how it moved with them, if they're still
/// the same and next to each other as before.
fn part_at(b: &TextBox, mark: &Mark, run: &[(usize, At)], baseline: f64) -> Option<(usize, Affine)> {
    let (from, first) = (b.from.as_ref()?, b.original(run.first()?.0)?);
    let is_same = |p: &MarkPart| p.line == first.line && p.places == (first.place..first.place + run.len());
    let part = mark.parts.iter().position(is_same)?;
    let by = run[0].1.x - first.x;
    let still = |(n, (i, at)): (usize, &(usize, At))| {
        let was = b.original(*i).filter(|w| w.line == first.line && w.place == first.place + n);
        was.is_some_and(|w| (at.x - w.x - by).abs() < 1e-3 * mark.parts[part].size)
    };
    let moved = Affine::translate(Vec2::new(by, baseline - from.lines[first.line].baseline));
    run.iter().enumerate().all(still).then(|| (part, b.frame * moved * from.frame.inverse()))
}
