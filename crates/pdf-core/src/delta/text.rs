//! Writes the text of changed and new boxes.

use super::{
    Changes,
    names::{Names, font_object},
    write::{Line, matrix, number, write, write_matrix},
};
use crate::{
    Color, FontUse, Letter, Setting, State, StreamKind, Style, TextBox,
    blocks::is_blank,
    fonts::embed::Embedded,
    layout::{Line as TextLine, Measure, layout},
    letters::{around, corners},
    marks::follow,
};
use hayro::vello_cpu::kurbo::{Affine, Point, Rect, Vec2};
use lopdf::{Object, Stream, dictionary};
use std::collections::HashSet;

/// A letter that has to be written.
struct Piece {
    /// Its style in the box.
    style: usize,
    font: FontUse,
    code: Vec<u8>,
    /// How far it moves along, in font sizes.
    advance: f64,
    /// Where it goes, in the box.
    at: Point,
    blank: bool,
}

/// Where new text goes.
#[derive(Clone, Copy)]
struct Place {
    /// It's painted like this piece of text in the file, and right after it.
    show: Option<usize>,
    /// Unless something would cover it there.
    is_on_top: bool,
}

/// Letters of one line that are painted in the same colours.
struct Part<'a> {
    b: &'a TextBox,
    pieces: &'a [Piece],
    /// Which one of their layers this is.
    layer: usize,
}

/// What's painted for each letter, from the bottom to the top: the colour, and where that is. Only letters with a
/// shadow have more than one of these.
fn layers(style: &Style) -> Vec<(Color, Vec<Vec2>)> {
    let copies = style.copies.iter().map(|copy| (copy.color, copy.away));
    let all: Vec<(Color, Vec2)> = copies.chain([(style.color, Vec2::ZERO)]).collect();
    all.chunk_by(|a, b| a.0 == b.0).map(|same| (same[0].0, same.iter().map(|one| one.1).collect())).collect()
}

fn colors(style: &Style) -> Vec<Color> {
    layers(style).into_iter().map(|layer| layer.0).collect()
}

impl<'a> Changes<'a> {
    pub fn text(&mut self, b: &'a TextBox) {
        if b.from.is_none() && !b.has_text() {
            return;
        }
        let lines = layout(b, self.fonts).lines;
        let mut kept = HashSet::new();
        for (i, at) in lines.iter().flat_map(|l| l.chars.clone().zip(&l.at)) {
            kept.extend(b.original(i).filter(|_| at.kept).and_then(|was| was.letter));
        }
        let pieces: Vec<Vec<Piece>> = lines.iter().map(|line| self.pieces(b, line)).collect();
        let (mut letters, mut copies) = (&[][..], &[][..]);
        if let Some(from) = &b.from {
            (letters, copies) = (&from.letters, &from.copies);
        }
        let below: Vec<usize> = copies.iter().filter(|c| kept.contains(&c.0)).map(|c| c.1).collect();
        kept.extend(below);
        let gone: Vec<usize> = letters.iter().copied().filter(|id| !kept.contains(id)).collect();
        let blank = |id: &usize| is_blank(&self.t.letters[*id]);
        let marks = follow(self.t, b, &lines);
        if pieces.iter().all(Vec::is_empty) && gone.iter().all(blank) && marks.is_empty() {
            return;
        }
        let stays = kept.iter().any(|id| !blank(id));
        self.removed.extend(gone);
        self.texts.push(b);

        let old: Vec<&Letter> = letters.iter().filter(|id| !blank(id)).map(|&id| &self.t.letters[id]).collect();
        let new: Vec<Rect> = pieces.iter().filter_map(|line| area(b, line)).collect();
        let colors: Vec<Vec<Color>> = b.styles.iter().map(colors).collect();
        // For each kind of letters, where their layers go.
        let mut places: Vec<(&[Color], Vec<Place>)> = vec![];
        for colors in pieces.iter().flatten().map(|piece| &colors[piece.style]) {
            if places.iter().all(|place| place.0 != colors) {
                places.push((colors, self.places(colors, letters, &old, &new)));
            }
        }
        let on_top = !stays && places.iter().all(|(_, all)| all.last().is_some_and(|place| place.is_on_top));
        self.marks(b, &marks, false, on_top);
        for pieces in pieces.iter().flat_map(|line| line.chunk_by(|x, y| colors[x.style] == colors[y.style])) {
            let colors = &colors[pieces[0].style];
            let places = places.iter().find(|place| place.0 == colors).map_or(&[][..], |place| &place.1);
            for (layer, place) in places.iter().enumerate() {
                let part = Part { b, pieces, layer };
                match place.show {
                    Some(show) if !place.is_on_top => self.write_after(show, &part, colors[layer]),
                    show => self.write_on_top(show, &part, colors[layer], &new),
                }
            }
        }
        self.marks(b, &marks, true, on_top);
    }

    /// The letters of a line that aren't in the file, or not in this place.
    fn pieces(&mut self, b: &TextBox, line: &TextLine) -> Vec<Piece> {
        let mut pieces = vec![];
        for (i, at) in line.chars.clone().zip(&line.at) {
            if at.kept || !at.shown {
                continue;
            }
            let c = &b.chars[i];
            let was = b.original(i);
            if was.is_some_and(|w| w.part > 0) {
                // The first part has already written the whole letter.
                continue;
            }
            let (font, code, advance) = if let Some(id) = was.and_then(|w| w.letter) {
                let letter = &self.t.letters[id];
                (FontUse::Pdf(letter.font), Some(self.t.code_of(letter).to_vec()), letter.advance)
            } else {
                let font = b.font(i);
                (font, self.code(font, &c.text), self.fonts.advance(font, &c.text))
            };
            // A font without a space can still leave room for one.
            let Some(code) = code else { continue };
            let at = Point::new(at.x, line.baseline);
            pieces.push(Piece { style: c.style, font, code, advance, at, blank: c.text == " " });
        }
        pieces
    }

    fn code(&mut self, font: FontUse, text: &str) -> Option<Vec<u8>> {
        let face = match font {
            FontUse::Pdf(font) => return self.fonts.code_for(font, text).map(|code| code.bytes.clone()),
            FontUse::Installed(face) => face,
        };
        if self.installed.iter().all(|f| f.0 != face) {
            self.installed.push((face, self.new.reserve(), Embedded::new(face)?));
        }
        self.installed.iter_mut().find(|f| f.0 == face)?.2.code(text)
    }

    /// Where new letters go whose layers have these colours.
    fn places(&self, colors: &[Color], letters: &[usize], old: &[&Letter], new: &[Rect]) -> Vec<Place> {
        let mut places: Vec<Place> = vec![];
        for &color in colors.iter().rev() {
            let above = places.last().and_then(|place| place.show);
            let show = self.last_show(letters, color, above);
            let is_on_top = !show.is_some_and(|show| self.can_go_after(show, old, new));
            places.push(Place { show, is_on_top });
        }
        places.reverse();
        // A shadow must not cover its letters.
        let mut is_on_top = false;
        for place in &mut places {
            is_on_top |= place.is_on_top;
            place.is_on_top = is_on_top;
        }
        places
    }

    /// The last instruction for this box that paints in the same way, and comes before what's `above`.
    fn last_show(&self, letters: &[usize], color: Color, above: Option<usize>) -> Option<usize> {
        let shows = letters.iter().map(|&id| self.t.letters[id].show);
        let shows = shows.filter(|&show| above.is_none_or(|above| show < above));
        match color {
            Color::File { show, .. } => shows.filter(|&other| self.t.same_paint(show, other)).max().or(Some(show)),
            Color::Rgb(_) => shows.max(),
        }
    }

    /// Whether new text right after an instruction would be visible.
    fn can_go_after(&self, show: usize, old: &[&Letter], new: &[Rect]) -> bool {
        let page = self.t.area;
        let new = || new.iter().map(|r| r.intersect(page)).filter(|r| r.area() > 0.0);
        let overlaps = |a: &Rect, b: &Rect| a.intersect(*b).area() > 0.0;
        let clip = |show: usize| self.t.shows[show].state.clip;
        // The letters that were there could be seen. Those in another clip say nothing about this one.
        let was = old.iter().filter(|letter| clip(letter.show) == clip(show)).map(|letter| letter.on_page());
        let was = was.reduce(|a, b| a.union(b)).unwrap_or_default();
        let is_inside = clip(show).is_none_or(|clip| {
            let room = if clip.exact { clip.bounds.union(was) } else { was };
            let room = room.inflate(0.01, 0.01);
            new().all(|r| room.contains(r.origin()) && room.contains(Point::new(r.x1, r.y1)))
        });
        // What didn't hide an old letter below it won't hide the new text either.
        let is_clear = |after, area| old.iter().any(|letter| letter.show < after && letter.is_below(area));
        let later = self.t.painted.iter().filter(|p| p.0 > show && new().any(|r| overlaps(&p.1, &r)));
        is_inside && later.into_iter().all(|&(after, area)| is_clear(after, area))
    }

    fn write_after(&mut self, show: usize, part: &Part<'_>, color: Color) {
        let show = &self.t.shows[show];
        let state = &show.state;
        let mut out = b"q\n".to_vec();
        let usual = [("Tc", state.char_space, 0.0), ("Tw", state.word_space, 0.0), ("Ts", state.rise, 0.0)];
        for (operator, now, usual) in usual.into_iter().chain([("Tz", state.scale * 100.0, 100.0)]) {
            if now != usual {
                write(&mut out, operator, vec![number(usual)]);
            }
        }
        write_color(&mut out, color, state.mode);
        let mut names = self.take_names(show.stream);
        self.write_text(&mut out, &mut names, state.ctm, part);
        out.extend(b"Q\n");
        let changed = self.changed(show.stream);
        changed.names = names;
        changed.after.entry(show.op).or_default().extend(out);
    }

    /// Writes text above everything else on the page, but painted like some other text there.
    fn write_on_top(&mut self, like: Option<usize>, part: &Part<'_>, color: Color, areas: &[Rect]) {
        let show = like.map(|show| &self.t.shows[show]);
        let stream = show.map_or(0, |show| show.stream);
        let mut names = self.names_on_top(stream);
        let mut out = vec![];
        let mode = show.map_or(0, |show| show.state.mode);
        if mode != 0 {
            write(&mut out, "Tr", vec![i64::from(mode).into()]);
        }
        write_color(&mut out, color, mode);
        let ctm = show.map_or(Affine::IDENTITY, |show| show.state.ctm);
        self.write_text(&mut out, &mut names, ctm, part);
        self.uncover(areas, false);
        let room = part.b.usual_size.max(1.0);
        let all = areas.iter().copied().reduce(|a, b| a.union(b)).unwrap_or_default().inflate(room, room);
        self.put_on_top(stream, show.map(|show| show.op), show.map(|show| &show.state), all, names, out);
    }

    /// The names that something on top can use if it's like something in this stream.
    pub fn names_on_top(&mut self, stream: usize) -> Names {
        match stream {
            // On the page these are shared with everything else there. In a drawing it's a copy.
            0 => self.take_names(0),
            _ => Names::of(self.source, self.page, self.t, stream),
        }
    }

    /// Draws something above everything else on the page, but in the same surroundings as instruction `op`
    /// of a stream. It has to fit into `area`.
    pub fn put_on_top(
        &mut self,
        stream: usize,
        op: Option<usize>,
        state: Option<&State>,
        area: Rect,
        mut names: Names,
        mut out: Vec<u8>,
    ) {
        let (t, mut at) = (self.t, stream);
        out = match state {
            Some(state) => self.like_at(at, op, &state.settings, t.streams[at].start.ctm.inverse() * state.ctm, out),
            None => self.like_at(at, op, &[], Affine::IDENTITY, out),
        };
        // A drawing has names and settings of its own, so this becomes a drawing too.
        loop {
            let (parent, op) = match t.streams[at].kind {
                StreamKind::Page => break,
                StreamKind::Form { parent, op, .. } => (parent, Some(op)),
                StreamKind::Annotation { .. } => (0, None),
            };
            let (outside, inside) = (t.streams[parent].start.ctm, t.streams[at].start.ctm);
            let room = inside.inverse().transform_rect_bbox(area.inflate(0.1, 0.1));
            let mut dict = dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => [room.x0, room.y0, room.x1, room.y1].map(number).to_vec(),
                "Matrix" => matrix(outside.inverse() * inside),
                "Resources" => names.dict,
            };
            if let Some(layer) = self.layer(at) {
                dict.set("OC", layer);
            }
            let form = self.new.add(Stream::new(dict, out));
            names = self.names_on_top(parent);
            let mut draw = vec![];
            write(&mut draw, "Do", vec![Object::Name(names.add(&self.source.doc, b"XObject", form))]);
            out = self.like_at(parent, op, &t.streams[at].around, Affine::IDENTITY, draw);
            at = parent;
        }
        let page = self.changed(0);
        page.names = names;
        page.on_top.extend(out);
    }

    /// Puts some instructions in the same surroundings as instruction `op` of a stream.
    fn like_at(
        &self,
        stream: usize,
        op: Option<usize>,
        settings: &[Setting],
        moved: Affine,
        inner: Vec<u8>,
    ) -> Vec<u8> {
        let layers = op.map(|op| self.t.streams[stream].layers_around(op)).unwrap_or_default();
        let mut out = vec![];
        for layer in &layers {
            out.extend(*layer);
            out.push(b'\n');
        }
        out.extend(b"q\n");
        if moved != Affine::IDENTITY {
            write_matrix(&mut out, "cm", moved);
        }
        for setting in settings {
            out.extend(&setting.bytes);
            out.push(b'\n');
        }
        out.extend(inner);
        out.extend(b"Q\n");
        layers.iter().for_each(|_| out.extend(b"EMC\n"));
        out
    }

    /// Writes letters where `ctm` is the way from the instructions' own space to the page.
    fn write_text(&mut self, out: &mut Vec<u8>, names: &mut Names, ctm: Affine, part: &Part<'_>) {
        let b = part.b;
        write(out, "BT", vec![]);
        let mut current = None;
        let goes_on = |x: &Piece, y: &Piece| x.style == y.style && x.font == y.font && x.at.y == y.at.y;
        for run in part.pieces.chunk_by(goes_on) {
            let style = &b.styles[run[0].style];
            let em = style.size * style.stretch;
            let Some(font) = self.font(names, run[0].font) else { continue };
            let layer = layers(style).into_iter().nth(part.layer);
            for away in layer.into_iter().flat_map(|layer| layer.1) {
                let start = run[0].at + away;
                let letter =
                    Affine::new([em, 0.0, style.slant * style.size, -style.size, start.x, start.y - style.rise]);
                let letter = ctm.inverse() * b.frame * letter;
                let c = letter.as_coeffs();
                let height = letter.determinant().abs() / c[0].hypot(c[1]);
                let size = (height * 1e4).round() / 1e4;
                if !(letter.is_finite() && size > 0.0) {
                    continue;
                }
                if current.replace((run[0].font, size)) != Some((run[0].font, size)) {
                    write(out, "Tf", vec![Object::Name(font.clone()), number(size)]);
                }
                write_matrix(out, "Tm", letter * Affine::scale(1.0 / size));
                let (mut line, mut pen) = (Line::default(), 0.0);
                for piece in run {
                    let back = ((pen - (piece.at.x - run[0].at.x) / em) * 1e5).round() / 100.0;
                    if back.abs() >= 0.05 {
                        line.back(back);
                        pen -= back / 1000.0;
                    }
                    line.text(&piece.code);
                    pen += piece.advance;
                }
                line.write(out);
            }
        }
        write(out, "ET", vec![]);
    }

    /// The name of a font, which it gets if it doesn't have one yet.
    fn font(&self, names: &mut Names, font: FontUse) -> Option<Vec<u8>> {
        if let Some(known) = names.fonts.iter().find(|f| f.0 == font) {
            return Some(known.1.clone());
        }
        let doc = &self.source.doc;
        let object = match font {
            FontUse::Pdf(font) => font_object(doc, self.page, self.t, font)?,
            FontUse::Installed(face) => self.installed.iter().find(|f| f.0 == face)?.1.into(),
        };
        let name = names.add(doc, b"Font", object);
        names.fonts.push((font, name.clone()));
        Some(name)
    }
}

/// Sets a colour that was chosen here, for letters and their outlines.
fn write_color(out: &mut Vec<u8>, color: Color, mode: u8) {
    if let Color::Rgb(rgb) = color {
        let rgb = rgb.map(|c| number(f64::from(c) / 255.0));
        write(out, "rg", rgb.to_vec());
        if matches!(mode, 1 | 2) {
            write(out, "RG", rgb.to_vec());
        }
    }
}

/// Roughly the area that some letters of one line cover on the page.
fn area(b: &TextBox, pieces: &[Piece]) -> Option<Rect> {
    let areas = pieces.iter().filter(|p| !p.blank).map(|p| {
        let style = &b.styles[p.style];
        let (x, y) = (p.at.x, p.at.y - style.rise);
        let right = x + p.advance * style.size * style.stretch;
        Rect::new(x, y - 0.75 * style.size, right.max(x + 0.05), y + 0.2 * style.size)
    });
    areas.reduce(|a, b| a.union(b)).map(|area| around(&corners(area, b.frame)))
}
