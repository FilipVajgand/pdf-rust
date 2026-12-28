//! Draws form fields.

use super::{Field, Kind, New, Text};
use crate::{
    content::{self, Op, Operand},
    delta::write::{Line, number, write},
    fonts::{
        choose::closest,
        installed::{FaceId, installed},
    },
    objects::{get, get_area, get_array, get_dict, is_name, resolve},
};
use hayro::vello_cpu::kurbo::{Point, Rect};
use lopdf::{Dictionary, Object, Stream, dictionary};
use std::{collections::HashSet, ops::Range};
use unicode_linebreak::linebreaks;

/// The size of text that may have any size, and the smallest one that it gets to fit into its field.
const USUAL: f64 = 12.0;
const SMALLEST: f64 = 4.0;
/// From one line to the next, in font sizes.
const LINE: f64 = 1.15;
/// The background of what's chosen from a list, as in Acrobat.
const CHOSEN: [f64; 3] = [0.6, 0.757, 0.855];

/// What text is written with.
struct Pen {
    face: FaceId,
    /// The same font in the file, if that has everything.
    own: Option<Object>,
    /// `None` stands for whatever fits.
    size: Option<f64>,
    color: Color,
}

/// The line around a field.
struct Border {
    color: Color,
    width: f64,
    dashes: Option<Vec<Object>>,
    /// It's only below the text.
    is_below: bool,
}

/// One number for gray, three for red, green and blue, or four for print colors.
struct Color(Vec<Object>);

impl Color {
    fn fill(&self, out: &mut Vec<u8>) {
        write(out, ["g", "rg", "k"][self.0.len() / 2], self.0.clone());
    }

    fn stroke(&self, out: &mut Vec<u8>) {
        write(out, ["G", "RG", "K"][self.0.len() / 2], self.0.clone());
    }
}

impl<'a> Field<'a> {
    /// The field with this text. What else is in the old drawing stays.
    pub fn draw(&self, text: &Text, old: Option<&Stream>, new: &mut New) -> Stream {
        let border = self.border();
        let edge = border.as_ref().map_or(1.0, |border| border.width.max(1.0));
        let mut look = old.cloned().unwrap_or_else(|| self.frame(border));
        let area = get_area(self.doc, &look.dict, b"BBox").unwrap_or_default();
        let mut resources = get_dict(self.doc, &look.dict, b"Resources").cloned().unwrap_or_default();
        let mut fonts = get_dict(self.doc, &resources, b"Font").cloned().unwrap_or_default();
        let name = (0..).map(|n| format!("Text{n}")).find(|name| !fonts.has(name.as_bytes())).unwrap_or_default();

        let mut written = b"\n".to_vec();
        let is_empty = text.lines.iter().all(|line| line.trim().is_empty());
        if let Some(pen) = self.pen(text).filter(|_| !is_empty) {
            let placed = pen.place(text, area, edge, self.whole(b"Q"));
            written.extend(b"q\n");

            for chosen in placed.chosen {
                Color(CHOSEN.map(Object::from).to_vec()).fill(&mut written);
                write_area(&mut written, chosen, "f");
            }
            written.extend(b"BT\n");
            pen.color.fill(&mut written);
            write(&mut written, "Tf", vec![Object::Name(name.clone().into_bytes()), number(placed.size)]);
            let mut last = Point::ZERO;
            for (at, text) in placed.runs {
                let Some(code) = pen.code(&text, new).filter(|code| !code.is_empty()) else { continue };
                write(&mut written, "Td", vec![number(at.x - last.x), number(at.y - last.y)]);
                let mut line = Line::default();
                line.text(&code);
                line.write(&mut written);
                last = at;
            }
            written.extend(b"ET\nQ\n");
            if let Some(font) = pen.own.or_else(|| new.fonts.get(&pen.face).map(|font| font.0.into())) {
                fonts.set(name, font);
                resources.set("Font", fonts);
                look.dict.set("Resources", resources);
            }
        }
        let mut drawn = look.get_plain_content().unwrap_or_default();
        match marked(&drawn) {
            Some(range) => drop(drawn.splice(range, written)),
            None => drawn = [b"q\n", &drawn[..], b"\nQ\n/Tx BMC", &written, b"EMC\n"].concat(),
        }
        look.set_plain_content(drawn);
        _ = look.compress();
        look
    }

    /// The field without text: its background and border.
    fn frame(&self, border: Option<Border>) -> Stream {
        let turn = get_dict(self.doc, self.note, b"MK").and_then(|look| get(self.doc, look, b"R")?.as_i64().ok());
        let turn = turn.unwrap_or(0).rem_euclid(360);
        let area = get_area(self.doc, self.note, b"Rect").unwrap_or_default();
        let (wide, high) = (area.width(), area.height());
        let (wide, high) = if turn % 180 == 90 { (high, wide) } else { (wide, high) };
        let mut look = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => [0.0, 0.0, wide, high].map(number).to_vec(),
        };
        let matrix = match turn {
            90 => [0, 1, -1, 0, 0, 0],
            180 => [-1, 0, 0, -1, 0, 0],
            270 => [0, -1, 1, 0, 0, 0],
            _ => [1, 0, 0, 1, 0, 0],
        };
        look.set("Matrix", matrix.map(Object::from).to_vec());

        let mut out = vec![];
        if let Some(paper) = self.color(b"BG") {
            paper.fill(&mut out);
            write_area(&mut out, Rect::new(0.0, 0.0, wide, high), "f");
        }
        if let Some(border) = border {
            let half = border.width / 2.0;
            let top = if border.is_below { half } else { high - half };
            border.color.stroke(&mut out);
            write(&mut out, "w", vec![number(border.width)]);
            if let Some(dashes) = border.dashes {
                write(&mut out, "d", vec![dashes.into(), 0.into()]);
            }
            write_area(&mut out, Rect::new(half, half, wide - half, top), "S");
        }
        Stream::new(look, out)
    }

    fn border(&self) -> Option<Border> {
        let color = self.color(b"BC")?;
        let style = get_dict(self.doc, self.note, b"BS");
        let width = match style {
            Some(style) => get(self.doc, style, b"W"),
            None => get_array(self.doc, self.note, b"Border").get(2).map(|width| resolve(self.doc, width)),
        };
        let width = width.and_then(|width| width.as_float().ok()).map_or(1.0, f64::from);
        let is = |kind: &[u8]| style.is_some_and(|style| is_name(self.doc, style, b"S", kind));
        let dashes = || {
            let all = get_array(self.doc, style?, b"D");
            let is_length = |n: &Object| resolve(self.doc, n).as_float().is_ok_and(|n| n >= 1.0);
            Some(all.to_vec()).filter(|all| !all.is_empty() && all.iter().all(is_length))
        };
        let dashes = is(b"D").then(|| dashes().unwrap_or_else(|| vec![3.into()]));
        (width > 0.0).then(|| Border { color, width, dashes, is_below: is(b"U") })
    }

    /// Whether there's something to see without any text.
    pub fn has_frame(&self) -> bool {
        self.color(b"BG").or_else(|| self.color(b"BC")).is_some()
    }

    fn color(&self, key: &[u8]) -> Option<Color> {
        let parts = get_array(self.doc, get_dict(self.doc, self.note, b"MK")?, key);
        let parts: Vec<Object> = parts.iter().map(|part| resolve(self.doc, part).clone()).collect();
        let is_color = matches!(parts.len(), 1 | 3 | 4) && parts.iter().all(|part| part.as_float().is_ok());
        is_color.then_some(Color(parts))
    }

    fn pen(&self, text: &Text) -> Option<Pen> {
        let says = self.get(b"DA").and_then(|says| says.as_str().ok()).unwrap_or_default();
        let (mut name, mut size, mut color) = (vec![], None, Color(vec![0.into()]));
        for op in content::read(says) {
            let numbers: Vec<f64> = (0..op.operands.len()).filter_map(|i| op.number(i)).collect();
            match (op.name(says), op.operands.as_slice()) {
                (b"Tf", [Operand::Name(font), Operand::Number(n)]) => {
                    (name, size) = (font.clone(), Some(*n).filter(|&n| n > 0.0));
                }
                (b"g" | b"rg" | b"k", _) if matches!(numbers.len(), 1 | 3 | 4) => {
                    color = Color(numbers.into_iter().map(number).collect());
                }
                _ => {}
            }
        }
        let doc = self.doc;
        let find = |of: &'a Dictionary| get_dict(doc, get_dict(doc, of, b"DR")?, b"Font")?.get(&name).ok();
        let entry = find(self.note).or_else(|| find(self.form?));
        let about = entry.and_then(|entry| resolve(doc, entry).as_dict().ok());
        let base = about.and_then(|about| get(doc, about, b"BaseFont")?.as_name().ok()).unwrap_or(&name);
        let same = installed().by_name(&String::from_utf8_lossy(base), false, false);
        let like = same.or_else(|| installed().by_name("Helvetica", false, false))?;
        let letters: HashSet<char> = text.lines.iter().flat_map(|line| line.chars()).collect();
        let needed: Vec<String> = letters.iter().map(char::to_string).collect();
        let needed: Vec<&str> = needed.iter().map(String::as_str).collect();
        let face = closest(like, &needed).unwrap_or(like);

        // These have the same codes in all fonts.
        let is_common = |c: &char| *c == ' ' || c.is_ascii_graphic() && !matches!(c, '\'' | '`');
        let is_plain = |about: &Dictionary| {
            let is = |kind: &[u8]| is_name(doc, about, b"Subtype", kind);
            let files = [&b"FontFile"[..], b"FontFile2", b"FontFile3"];
            let is_inside = |about: &Dictionary| files.iter().any(|file| about.has(file));
            (is(b"Type1") || is(b"TrueType")) && !get_dict(doc, about, b"FontDescriptor").is_some_and(is_inside)
        };
        let is_usable = same == Some(face) && letters.iter().all(is_common) && about.is_some_and(is_plain);
        Some(Pen { face, own: entry.filter(|_| is_usable).cloned(), size, color })
    }
}

/// Text in its place.
struct Placed {
    size: f64,
    /// Where each piece starts.
    runs: Vec<(Point, String)>,
    /// The areas of what's chosen from a list.
    chosen: Vec<Rect>,
}

impl Pen {
    /// How wide a text is, in font sizes.
    fn width(&self, text: &str) -> f64 {
        installed().open(self.face).and_then(|font| font.advance(text)).unwrap_or(0.0)
    }

    /// The bytes that write a text.
    fn code(&self, text: &str, new: &mut New) -> Option<Vec<u8>> {
        if self.own.is_some() { Some(text.into()) } else { new.font(self.face)?.1.code(text) }
    }

    /// Text gets smaller if there isn't enough room, rather than being cut off.
    fn place(&self, text: &Text, area: Rect, edge: f64, align: i64) -> Placed {
        let font = installed().open(self.face);
        let has = |c: &char| font.is_some_and(|font| font.shapes(c.encode_utf8(&mut [0; 4])).is_some());
        let lines: Vec<String> = text.lines.iter().map(|line| line.chars().filter(has).collect()).collect();
        let room = area.inflate(-2.0 * edge, -2.0 * edge);
        let (wide, high) = (room.width().max(1.0), room.height().max(1.0));
        let start = |line: &str, size: f64| {
            let left_over = wide - self.width(line) * size;
            room.x0 + left_over * [0.0, 0.5, 1.0].get(align as usize).unwrap_or(&0.0)
        };
        // Even the tallest letters aren't cut off then.
        let mut size = self.size.map_or(USUAL, |size| size.min(1.2 * area.height()));
        let least = SMALLEST.min(size);
        let middle = |size: f64| area.center().y - 0.36 * size;
        let below = |i: usize, size: f64| room.y1 - (0.95 + LINE * i as f64) * size;
        let mut chosen = vec![];
        let runs = match &text.kind {
            Kind::Line => {
                let line = lines.concat();
                if self.size.is_none() {
                    size = size.min(high / LINE);
                }
                size = size.min(wide / self.width(&line).max(0.01)).max(least);
                vec![(Point::new(start(&line, size), middle(size)), line)]
            }
            Kind::Cells(cells) => {
                let letters: Vec<String> = lines.concat().chars().map(String::from).collect();
                let cells = letters.len().max(*cells);
                let cell = area.width() / cells as f64;
                let widest = letters.iter().map(|letter| self.width(letter)).fold(0.01, f64::max);
                size = size.min(cell / widest).max(least);
                let skipped = [0, (cells - letters.len()) / 2, cells - letters.len()];
                let first = skipped.get(align as usize).unwrap_or(&0);
                let at = |(i, letter): (usize, String)| {
                    let x = area.x0 + cell * (first + i) as f64 + (cell - self.width(&letter) * size) / 2.0;
                    (Point::new(x, middle(size)), letter)
                };
                letters.into_iter().enumerate().map(at).collect()
            }
            Kind::Lines => {
                let broken = |size: f64| -> Vec<String> {
                    let most = (high / (LINE * size)) as usize + 1;
                    let all = lines.iter().flat_map(|line| self.wrap(line, wide / size, most));
                    all.take(most).collect()
                };
                let mut fitting = broken(size);
                while size > least && fitting.len() as f64 * LINE * size > high {
                    size = (size * 0.95).max(least);
                    fitting = broken(size);
                }
                let at = |(i, line): (usize, String)| (Point::new(start(&line, size), below(i, size)), line);
                fitting.into_iter().enumerate().map(at).collect()
            }
            Kind::List(items) => {
                let most = (high / (LINE * size)) as usize + 1;
                let line = |i: usize| {
                    let y = below(i, size) - 0.25 * size;
                    Rect::new(area.x0 + edge, y, area.x1 - edge, y + LINE * size)
                };
                chosen = items.iter().filter(|&&i| i < most).map(|&i| line(i)).collect();
                let at = |(i, line): (usize, String)| (Point::new(start(&line, size), below(i, size)), line);
                lines.into_iter().take(most).enumerate().map(at).collect()
            }
        };
        Placed { size, runs, chosen }
    }

    /// Breaks a line where it gets too long, but not much more often than `most` times. `room` is in font sizes.
    fn wrap(&self, line: &str, room: f64, most: usize) -> Vec<String> {
        let (mut lines, mut start, mut end, mut wide) = (vec![], 0, 0, 0.0);
        for (next, _) in linebreaks(line) {
            let word = &line[end..next];
            if end > start && wide + self.width(word.trim_end()) > room {
                lines.push(&line[start..end]);
                (start, wide) = (end, 0.0);
                if lines.len() > most {
                    break;
                }
            }
            wide += self.width(word);
            end = next;
        }
        lines.push(&line[start..end]);
        // Some words are longer than a line.
        let mut parts = vec![];
        for line in lines {
            let (mut part, mut wide) = (String::new(), 0.0);
            for c in line.trim_end().chars() {
                let more = self.width(c.encode_utf8(&mut [0; 4]));
                if wide + more > room && !part.is_empty() {
                    parts.push(std::mem::take(&mut part));
                    wide = 0.0;
                }
                part.push(c);
                wide += more;
            }
            parts.push(part);
        }
        parts
    }
}

fn write_area(out: &mut Vec<u8>, area: Rect, then: &str) {
    write(out, "re", [area.x0, area.y0, area.width(), area.height()].map(number).to_vec());
    out.extend([then.as_bytes(), b"\n"].concat());
}

/// The codes of all letters in a drawing. `None` if there's a chance that it shows text in another way.
pub fn codes(drawing: &[u8]) -> Option<Vec<u8>> {
    /// A background and a border don't take more.
    const MOST_SHAPES: usize = 10;
    let (mut codes, mut shapes) = (vec![], 0);
    for op in content::read(drawing) {
        match op.name(drawing) {
            b"Do" | b"BI" | b"sh" | b"c" | b"v" | b"y" => return None,
            b"re" | b"m" => shapes += 1,
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                for operand in &op.operands {
                    match operand {
                        Operand::Str(bytes) => codes.extend(bytes),
                        Operand::Array(items) => {
                            let strings =
                                items.iter().filter_map(|i| if let Operand::Str(s) = i { Some(s) } else { None });
                            codes.extend(strings.flatten());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    (shapes <= MOST_SHAPES || !codes.is_empty()).then_some(codes)
}

/// The part of a drawing that's marked as the text people fill in.
pub fn marked(drawing: &[u8]) -> Option<Range<usize>> {
    let all = content::read(drawing);
    let is_text = |op: &Op| matches!(op.operands.first(), Some(Operand::Name(name)) if name == b"Tx");
    let start = all.iter().position(|op| matches!(op.name(drawing), b"BMC" | b"BDC") && is_text(op))?;
    let mut depth = 0;
    for op in &all[start..] {
        match op.name(drawing) {
            b"BMC" | b"BDC" => depth += 1,
            b"EMC" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(all[start].range.end..op.range.start);
        }
    }
    None
}
