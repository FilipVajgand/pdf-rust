//! Moves underlines, marker and links along with their letters.

use super::{
    Changes,
    write::{number, write},
};
use crate::{
    Letter, MarkKind, Origin, PageText, Shape, ShapeKind, TextBox,
    blocks::is_blank,
    letters::{Stream, around},
    marks::Moved,
    objects::{get_array, resolve},
};
use hayro::vello_cpu::kurbo::{Point, Rect};
use lopdf::{Dictionary, Object};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    ops::Range,
};

/// What's different about the lines and areas that one instruction paints.
#[derive(Default)]
pub struct Painted {
    /// The instructions that describe all of them.
    outline: Range<usize>,
    gone: BTreeSet<usize>,
    /// What's drawn right after them.
    new: Vec<u8>,
}

impl Changes<'_> {
    /// Draws the marks of a box that changed: first those below its letters, then those above them.
    pub fn marks(&mut self, b: &TextBox, moved: &[Moved], above: bool, text_on_top: bool) {
        let t = self.t;
        for (from, moved) in b.from.iter().flat_map(|from| moved.iter().map(move |moved| (from, moved))) {
            let mark = &from.marks[moved.mark];
            if mark.above != above {
                continue;
            }
            if let MarkKind::Note(note) = mark.kind {
                let old = || t.notes[note].areas.iter().copied().map(Some).collect();
                let areas = self.notes.entry(note).or_insert_with(old);
                moved.gone.iter().for_each(|&part| areas[mark.parts[part].shapes[0]] = None);
                areas.extend(moved.drawn.iter().flat_map(|drawn| &drawn.areas).copied().map(Some));
                continue;
            }
            for shape in moved.gone.iter().flat_map(|&part| &mark.parts[part].shapes).map(|&id| &t.shapes[id]) {
                self.painted(shape).gone.extend(shape.ops.clone());
            }
            for drawn in &moved.drawn {
                let like = &t.shapes[mark.parts[drawn.like].shapes[0]];
                let area = around(drawn.areas.as_flattened());
                let out = draw(t, like, &drawn.areas, drawn.color);
                // Marker can only go above everything else if its letters do too, and if it hides no others.
                let may_be_on_top =
                    mark.kind == MarkKind::Line || drawn.is_new && text_on_top && !self.hides_others(from, area);
                if may_be_on_top && !self.would_be_seen(like, area) {
                    let names = self.names_on_top(like.stream);
                    self.put_on_top(like.stream, Some(like.outline.end), Some(&like.state), area, names, out);
                } else {
                    self.painted(like).new.extend(out);
                }
            }
        }
    }

    fn painted(&mut self, shape: &Shape) -> &mut Painted {
        let new = || Painted { outline: shape.outline.clone(), ..Painted::default() };
        self.painted.entry((shape.stream, shape.outline.end)).or_insert_with(new)
    }

    /// Whether other letters than those of a box are in this area.
    fn hides_others(&self, from: &Origin, area: Rect) -> bool {
        let own: HashSet<usize> = from.letters.iter().copied().collect();
        let is_hidden = |(id, letter): (usize, &Letter)| {
            let middle = letter.matrix * Point::new(letter.advance / 2.0, 0.25);
            letter.visible && !is_blank(letter) && !own.contains(&id) && area.contains(middle)
        };
        self.t.letters.iter().enumerate().any(is_hidden)
    }

    /// Whether something in this area would be visible if it was drawn along with a shape.
    fn would_be_seen(&self, shape: &Shape, area: Rect) -> bool {
        let new = area.intersect(self.t.area);
        let is_inside = shape.state.clip.is_none_or(|clip| {
            let room = clip.bounds.inflate(0.01, 0.01);
            clip.exact && room.contains(new.origin()) && room.contains(Point::new(new.x1, new.y1))
        });
        let overlaps = |a: Rect, b: Rect| a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
        // What's painted over the old one didn't hide that either.
        let hides = |&(after, over): &(usize, Rect)| {
            after > shape.after && overlaps(over, new) && !overlaps(over, shape.bounds())
        };
        is_inside && !self.t.painted.iter().any(hides)
    }

    /// Replaces the instructions of lines and areas that aren't where they were.
    pub fn finish_marks(&mut self) {
        for ((stream, painter), painted) in std::mem::take(&mut self.painted) {
            let list = &self.t.streams[stream];
            let is_outline = |op: &usize| matches!(list.name(*op), b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re");
            let mut out = vec![];
            if !painted.outline.clone().filter(is_outline).all(|op| painted.gone.contains(&op)) {
                out.extend(list.raw(painter));
                out.push(b'\n');
            }
            out.extend(painted.new);
            let changed = self.changed(stream);
            changed.instead.extend(painted.gone.into_iter().filter(|op| *op < painter).map(|op| (op, vec![])));
            changed.instead.insert(painter, out);
        }
        if !self.notes.is_empty() {
            self.changed(0);
        }
    }

    /// The page's notes without those that are part of the page now, and with links in their new places.
    pub fn annotations(&self, page: &Dictionary, flat: &BTreeMap<usize, Vec<u8>>) -> Vec<Object> {
        let doc = &self.source.doc;
        let (mut all, mut count) = (vec![], 0..);
        for note in get_array(doc, page, b"Annots") {
            let Ok(dict) = resolve(doc, note).as_dict() else {
                all.push(note.clone());
                continue;
            };
            let index = count.next().unwrap_or_default();
            if flat.contains_key(&index) {
                continue;
            }
            match self.notes.iter().find(|(id, _)| self.t.notes[**id].index == index) {
                None => all.push(note.clone()),
                Some((_, areas)) => {
                    let places = areas.iter().flatten().enumerate();
                    all.extend(places.map(|(i, area)| in_place(dict, area, i == 0).into()));
                }
            }
        }
        all
    }
}

/// A copy of a note that covers another area.
fn in_place(note: &Dictionary, area: &[Point; 4], is_first: bool) -> Dictionary {
    let mut new = note.clone();
    let r = around(area);
    new.set("Rect", [r.x0, r.y0, r.x1, r.y1].map(number).to_vec());
    let is_corner = |p: &Point| (p.x == r.x0 || p.x == r.x1) && (p.y == r.y0 || p.y == r.y1);
    if note.has(b"QuadPoints") || !area.iter().all(is_corner) {
        new.set("QuadPoints", area.iter().flat_map(|p| [number(p.x), number(p.y)]).collect::<Vec<_>>());
    }
    if !is_first {
        // These may only be on one note.
        new.remove(b"NM");
        new.remove(b"Popup");
    }
    new
}

/// Writes lines or areas that are painted like another one.
fn draw(t: &PageText, like: &Shape, areas: &[[Point; 4]], color: Option<[u8; 3]>) -> Vec<u8> {
    let state = &like.state;
    let to_stream = state.ctm.inverse();
    let is_line = like.kind == ShapeKind::Line;
    let mut out = vec![];
    if let Some(rgb) = color {
        write(&mut out, if is_line { "RG" } else { "rg" }, rgb.map(|c| number(f64::from(c) / 255.0)).to_vec());
    }
    let width = areas.first().map_or(0.0, |a| (a[3] - a[0]).hypot()) / state.ctm.determinant().abs().sqrt();
    if is_line && (width - state.line_width).abs() > 1e-3 * width {
        write(&mut out, "w", vec![number(width)]);
    }
    let is_changed = !out.is_empty();
    for area in areas {
        let [a, b, c, d] = area.map(|p| to_stream * p);
        let r = around(&[a, b, c, d]);
        let is_corner = |p: &Point| {
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6 * r.width().max(r.height());
            (near(p.x, r.x0) || near(p.x, r.x1)) && (near(p.y, r.y0) || near(p.y, r.y1))
        };
        let mut add = |operator, p: Point| write(&mut out, operator, vec![number(p.x), number(p.y)]);
        if is_line {
            add("m", a.midpoint(d));
            add("l", b.midpoint(c));
        } else if [a, b, c, d].iter().all(is_corner) {
            write(&mut out, "re", [r.x0, r.y0, r.width(), r.height()].map(number).to_vec());
        } else {
            add("m", a);
            [b, c, d].into_iter().for_each(|p| add("l", p));
            write(&mut out, "h", vec![]);
        }
    }
    let list: &Stream = &t.streams[like.stream];
    let painter = match list.name(like.outline.end) {
        _ if is_line => "S",
        b"B" | b"B*" | b"b" | b"b*" => "B",
        _ => "f",
    };
    write(&mut out, painter, vec![]);
    if is_changed { [b"q\n", &out[..], b"Q\n"].concat() } else { out }
}
