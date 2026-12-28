//! Follows a page's instructions the way the drawing engine does, and notes each letter on the way.

use super::{
    Clip, Letter, Note, PageText, Place, Setting, SettingKind as Kind, Shape, Show, State, Stream, StreamKind, around,
    corners, is_upright, paths::Paths,
};
use crate::{
    content::{Op, Operand, read},
    draw::interpreter_settings,
    fonts::pdf::{Code, Form, PdfFont},
};
use hayro::{
    hayro_interpret::{CacheKey, InterpreterSettings, font::StandardFont},
    hayro_syntax::{
        content::{TypedIter, ops::TypedInstruction as T},
        object::{Array, Dict, Name, Object, ObjectIdentifier, Rect as PdfRect, Stream as PdfStream},
        page::{Page, Resources},
    },
    vello_cpu::kurbo::{Affine, Point, Rect, Vec2},
};
use hayro_font::{CharCode, Font, FontCache, FontGlyph, GlyphId, hayro_cmap::BfString};
use std::{collections::HashMap, slice, sync::Arc};

/// The drawing engine stops at this many drawings inside each other.
const DEEPEST: usize = 50;
/// Far more than any real page has. Drawings that use each other over and over stop here.
const MOST_INSTRUCTIONS: usize = 5_000_000;
/// Annotations with one of these flags aren't shown.
const HIDDEN: u32 = 1 << 1 | 1 << 5;

/// What the drawing engine should say about a letter.
pub(super) struct Glyph {
    pub code: u32,
    /// From a thousandth of the font size to the page.
    pub transform: Affine,
    /// A letter drawn with instructions instead of an outline.
    pub drawn: bool,
}

pub(super) fn walk<'a>(page: &Page<'a>) -> Walk<'a> {
    let mut walk = Walk {
        cache: FontCache::new(),
        settings: interpreter_settings(),
        fonts: vec![],
        by_key: HashMap::new(),
        stand_in: None,
        forms: HashMap::new(),
        layers: vec![],
        depth: 0,
        left: MOST_INSTRUCTIONS,
        text: PageText::default(),
        glyphs: vec![],
    };
    let bytes: Arc<[u8]> = page.page_stream().unwrap_or_default().into();
    let ops = read(&bytes).into();
    walk.stream(StreamKind::Page, (bytes, ops), page.resources(), State::default(), Arc::default());
    if let Some(notes) = page.raw().get::<Array<'_>>("Annots") {
        for (index, note) in notes.filter_iter::<Dict<'_>>().enumerate() {
            walk.annotation(index, &note, page.resources());
            walk.text.notes.extend(mark(index, &note));
        }
    }
    walk
}

/// Everything one of the page's fonts can write: what people type, and how it's written.
pub(crate) fn codes(page: &Page<'_>, text: &PageText, font: usize) -> HashMap<String, Code> {
    let mut walk = walk(page);
    let loaded = &mut walk.fonts[font];
    // How often each code is on the page. A font can have several shapes for the same character.
    let mut uses: HashMap<&[u8], usize> = HashMap::new();
    for letter in text.letters.iter().filter(|l| l.font == font) {
        *uses.entry(text.code_of(letter)).or_default() += 1;
    }
    let mut candidates: Vec<Vec<u8>> = uses.keys().map(|c| c.to_vec()).collect();
    candidates.extend(loaded.all_codes());
    candidates.sort();
    candidates.dedup();
    let mut best: HashMap<String, (usize, Code)> = HashMap::new();
    for bytes in candidates {
        let (code, known) = loaded.read(&bytes, 0);
        let used = uses.get(&*bytes).copied().unwrap_or(0);
        if known.text.is_empty() || code.len as usize != bytes.len() {
            continue;
        }
        let Some(mut form) = loaded.form(code, &known, used > 0) else { continue };
        if !text.fonts[font].embedded {
            // This is the shape of whichever font stands in for it.
            form.shape = None;
        }
        if best.get(&known.text).is_none_or(|b| used > b.0) {
            best.insert(known.text, (used, Code { bytes, advance: known.advance.x, form }));
        }
    }
    best.into_iter().map(|(text, (_, code))| (text, code)).collect()
}

/// A drawing's bytes, and the instructions in them.
type Content = (Arc<[u8]>, Arc<[Op]>);

pub(super) struct Walk<'a> {
    cache: FontCache<'a>,
    settings: InterpreterSettings,
    /// As in `text.fonts`.
    fonts: Vec<Loaded<'a>>,
    by_key: HashMap<u128, Option<usize>>,
    stand_in: Option<usize>,
    forms: HashMap<ObjectIdentifier, Content>,
    /// For each open section of the page, whether it's in a layer that can be switched off.
    layers: Vec<bool>,
    depth: usize,
    left: usize,
    pub text: PageText,
    pub glyphs: Vec<Glyph>,
}

struct Loaded<'a> {
    font: Font<'a>,
    /// What the file says about it, unless that's nothing.
    dict: Option<Dict<'a>>,
    /// It holds symbols instead of letters.
    symbols: bool,
    codes: HashMap<CharCode, Known>,
}

/// What a font says about one code.
#[derive(Clone)]
struct Known {
    text: String,
    /// It's a script this app can edit.
    simple: bool,
    advance: Vec2,
    to_origin: Affine,
    drawn: bool,
}

impl<'a> Walk<'a> {
    fn stream(
        &mut self,
        kind: StreamKind,
        (bytes, ops): Content,
        resources: &Resources<'a>,
        start: State,
        around: Arc<Vec<Setting>>,
    ) {
        let id = self.text.streams.len();
        self.text.streams.push(Stream {
            kind,
            bytes: bytes.clone(),
            ops: ops.clone(),
            start: start.clone(),
            around,
            fonts: vec![],
            followed: ops.len(),
        });
        let (mut s, mut saved) = (start, vec![]);
        let (mut paths, mut cutting) = (Paths::default(), false);

        for (at, op) in ops.iter().enumerate() {
            let raw = &bytes[op.range.clone()];
            if self.left == 0 || op.name(&bytes) == b"BI" {
                continue;
            }
            self.left -= 1;
            // hayro's own reading of the instruction, so that odd ones mean the same to both.
            // After a broken outline it stops, and so does this.
            let mut one = TypedIter::new(raw);
            let Some(typed) = one.next() else {
                self.text.streams[id].followed = at;
                break;
            };
            let mut painted = None;
            match typed {
                T::SaveState(_) => saved.push(s.clone()),
                T::RestoreState(_) => {
                    if let Some(last) = saved.pop() {
                        s = last;
                    }
                }
                T::Transform(m) => {
                    s.ctm *= Affine::new([m.0, m.1, m.2, m.3, m.4, m.5].map(|n| n.as_f64()));
                }

                T::BeginText(_) => (s.text, s.line) = (Affine::IDENTITY, Affine::IDENTITY),
                T::SetTextMatrix(m) => {
                    s.line = Affine::new([m.0, m.1, m.2, m.3, m.4, m.5].map(|n| n.as_f64()));
                    s.text = s.line;
                }
                T::NextLine(n) => s.next_line(n.0.as_f64(), n.1.as_f64()),
                T::NextLineAndSetLeading(n) => {
                    s.leading = -n.1.as_f64();
                    s.next_line(n.0.as_f64(), n.1.as_f64());
                }
                T::NextLineUsingLeading(_) => s.next_line(0.0, -s.leading),
                T::TextFont(f) => {
                    s.font = self.font(resources.get_font(f.0));
                    s.size = f.1.as_f64();
                    let names = &mut self.text.streams[id].fonts;
                    if let Some(font) = s.font.filter(|_| names.iter().all(|n| n.0 != **f.0)) {
                        names.push((f.0.to_vec(), font));
                    }
                }
                T::CharacterSpacing(n) => s.char_space = n.0.as_f64(),
                T::WordSpacing(n) => s.word_space = n.0.as_f64(),
                T::HorizontalScaling(n) => s.scale = n.0.as_f64() / 100.0,
                T::TextLeading(n) => s.leading = n.0.as_f64(),
                T::TextRise(n) => s.rise = n.0.as_f64(),
                T::TextRenderingMode(n) => {
                    s.mode = u8::try_from(n.0.as_i64()).ok().filter(|m| *m < 8).unwrap_or(0);
                }

                T::ShowText(_) | T::ShowTexts(_) => {
                    s.font = s.font.or_else(|| self.stand_in());
                    self.show(id, at, op, &mut s);
                }
                T::NextLineAndShowText(_) => {
                    s.next_line(0.0, -s.leading);
                    self.show(id, at, op, &mut s);
                }
                T::ShowTextWithParameters(t) => {
                    (s.word_space, s.char_space) = (t.0.as_f64(), t.1.as_f64());
                    s.next_line(0.0, -s.leading);
                    self.show(id, at, op, &mut s);
                }

                T::MoveTo(p) => paths.move_to(at, (p.0.as_f64(), p.1.as_f64()).into()),
                T::LineTo(p) => paths.line_to(at, (p.0.as_f64(), p.1.as_f64()).into()),
                T::CubicTo(c) => paths.curve_to(at, &points([c.0, c.1, c.2, c.3, c.4, c.5].map(|n| n.as_f64()))),
                T::CubicStartTo(c) => paths.curve_to(at, &points([c.0, c.1, c.2, c.3].map(|n| n.as_f64()))),
                T::CubicEndTo(c) => paths.curve_to(at, &points([c.0, c.1, c.2, c.3].map(|n| n.as_f64()))),
                T::ClosePath(_) => paths.close(at),
                T::RectPath(r) => paths.add_box(at, [r.0, r.1, r.2, r.3].map(|n| n.as_f64())),
                T::ClipNonZero(_) | T::ClipEvenOdd(_) => cutting = true,
                T::EndPath(_) => painted = Some((false, false)),
                T::FillPathNonZero(_) | T::FillPathNonZeroCompatibility(_) | T::FillPathEvenOdd(_) => {
                    painted = Some((true, false));
                }
                T::StrokePath(_) => painted = Some((false, true)),
                T::CloseAndStrokePath(_) => {
                    paths.close(at);
                    painted = Some((false, true));
                }
                T::FillAndStrokeNonZero(_) | T::FillAndStrokeEvenOdd(_) => painted = Some((true, true)),
                T::CloseFillAndStrokeNonZero(_) | T::CloseFillAndStrokeEvenOdd(_) => {
                    paths.close(at);
                    painted = Some((true, true));
                }

                T::ColorSpaceNonStroke(_) => s.set(Kind::FillSpace, raw),
                T::NonStrokeColorDeviceGray(_) | T::NonStrokeColorDeviceRgb(_) | T::NonStrokeColorCmyk(_) => {
                    s.set(Kind::FillSpace, raw);
                }
                T::NonStrokeColor(_) | T::NonStrokeColorNamed(_) => s.set(Kind::Fill, raw),
                T::ColorSpaceStroke(_) => s.set(Kind::StrokeSpace, raw),
                T::StrokeColorDeviceGray(_) | T::StrokeColorDeviceRgb(_) | T::StrokeColorCmyk(_) => {
                    s.set(Kind::StrokeSpace, raw);
                }
                T::StrokeColor(_) | T::StrokeColorNamed(_) => s.set(Kind::Stroke, raw),
                T::LineWidth(n) => {
                    s.line_width = n.0.as_f64();
                    s.set(Kind::LineWidth, raw);
                }
                T::LineCap(_) => s.set(Kind::LineCap, raw),
                T::LineJoin(_) => s.set(Kind::LineJoin, raw),
                T::MiterLimit(_) => s.set(Kind::MiterLimit, raw),
                T::DashPattern(_) => s.set(Kind::Dash, raw),
                T::SetGraphicsState(name) => {
                    s.set(Kind::Named(name.0.to_vec()), raw);
                    if let Some(settings) = resources.get_ext_g_state(name.0) {
                        self.named_settings(&settings, &mut s);
                    }
                }

                T::BeginMarkedContent(_) => self.begin_section(false),
                T::BeginMarkedContentWithProperties(b) => {
                    let named = matches!(b.1, Object::Name(_));
                    self.begin_section(named || matches!(b.1, Object::Dict(d) if d.contains_key("OC")));
                }
                T::EndMarkedContent(_) => drop(self.layers.pop()),
                T::XObject(x) => {
                    let form = resources.get_x_object(x.0).filter(|f| is_form(f));
                    if let Some(form) = form {
                        let number = form.obj_id();
                        let kind =
                            StreamKind::Form { parent: id, op: at, id: (number.obj_number, number.gen_number as u16) };
                        if self.form(kind, &form, resources, s.clone()).is_some() {
                            paths.clear();
                            cutting = false;
                        }
                    }
                }
                _ => {}
            }

            if let Some((fill, stroke)) = painted {
                if fill || stroke {
                    let last = self.text.shapes.last().map(|shape| &shape.state).filter(|last| ***last == s);
                    let state = last.cloned().unwrap_or_else(|| Arc::new(s.clone()));
                    let outline = paths.start_op().unwrap_or(at)..at;
                    let after = self.text.shows.len();
                    let shapes = paths.paint(at, fill, stroke, &s).into_iter().map(|found| Shape {
                        kind: found.kind,
                        stream: id,
                        ops: found.ops,
                        corners: found.corners,
                        outline: outline.clone(),
                        state: state.clone(),
                        after,
                        alone: found.alone && !cutting,
                    });
                    self.text.shapes.extend(shapes);
                }
                if let Some(area) = paths.clip(s.ctm).filter(|_| cutting) {
                    s.cut(area);
                }
                paths.clear();
                cutting = false;
            }
        }
    }

    /// Follows a drawing that has its own list of instructions. `None` if it isn't shown.
    fn form(&mut self, kind: StreamKind, form: &PdfStream<'a>, around_it: &Resources<'a>, mut s: State) -> Option<()> {
        let dict = form.dict();
        let area = dict.get::<[f32; 4]>("BBox")?.map(f64::from);
        let content = self.read(form)?;
        if self.depth == DEEPEST {
            return None;
        }
        let layer = dict.get::<Dict<'_>>("OC").is_some();
        if layer {
            self.begin_section(true);
        }
        self.depth += 1;
        s.ctm *= matrix_of(dict);
        let edges = corners(Rect::new(area[0], area[1], area[2], area[3]), s.ctm);
        s.cut(Clip { bounds: around(&edges), exact: is_upright(&edges) });
        // The names in these instructions belong to the stream around it.
        let around = std::mem::take(&mut s.settings);
        let own = dict.get::<Dict<'_>>("Resources").map(Resources::new);
        self.stream(kind, content, own.as_ref().unwrap_or(around_it), s, around);
        self.depth -= 1;
        if layer {
            self.layers.pop();
        }
        Some(())
    }

    fn read(&mut self, form: &PdfStream<'a>) -> Option<Content> {
        if let Some(known) = self.forms.get(&form.obj_id()) {
            return Some(known.clone());
        }
        let bytes: Arc<[u8]> = form.decoded_data().ok()?.as_ref().into();
        let both = (bytes.clone(), read(&bytes).into());
        self.forms.insert(form.obj_id(), both.clone());
        Some(both)
    }

    /// Follows what a form field or note shows.
    fn annotation(&mut self, index: usize, note: &Dict<'a>, resources: &Resources<'a>) -> Option<()> {
        if note.get::<u32>("F").unwrap_or(0) & HIDDEN != 0 {
            return None;
        }
        let look = match note.get::<Dict<'_>>("AP")?.get::<Object<'_>>("N")? {
            Object::Stream(look) => look,
            Object::Dict(looks) => {
                let current = note.get::<Name<'_>>("AS").and_then(|name| looks.get::<PdfStream<'_>>(name));
                current.or_else(|| looks.get::<PdfStream<'_>>("Off"))?
            }
            _ => return None,
        };
        let r = note.get::<PdfRect>("Rect")?;
        let area = look.dict().get::<[f32; 4]>("BBox")?.map(f64::from);
        let from = around(&corners(Rect::new(area[0], area[1], area[2], area[3]), matrix_of(look.dict())));
        let (sx, sy) = ((r.x1 - r.x0) / from.width(), (r.y1 - r.y0) / from.height());
        let ctm = Affine::new([sx, 0.0, 0.0, sy, r.x0 - sx * from.x0, r.y0 - sy * from.y0]);
        let id = look.obj_id();
        let kind = StreamKind::Annotation { index, id: (id.obj_number, id.gen_number as u16) };
        self.form(kind, &look, resources, State { ctm, ..State::default() })
    }

    fn begin_section(&mut self, layer: bool) {
        self.layers.push(layer || self.layers.last() == Some(&true));
    }

    /// The parts of a named set of settings that matter for text and lines.
    fn named_settings(&mut self, settings: &Dict<'a>, s: &mut State) {
        if let Some(width) = settings.get::<f32>("LW") {
            s.line_width = width as f64;
        }
        if let Some(font) = settings.get::<Array<'_>>("Font") {
            let mut parts = font.iter::<Object<'_>>();
            if let (Some(Object::Dict(font)), Some(Object::Number(size))) = (parts.next(), parts.next()) {
                s.font = self.font(Some(font));
                s.size = size.as_f64();
            }
        }
    }

    fn font(&mut self, dict: Option<Dict<'a>>) -> Option<usize> {
        let Some(dict) = dict else { return self.stand_in() };
        let known = self.by_key.get(&dict.cache_key()).copied();
        let index = known.unwrap_or_else(|| {
            let font = self.cache.font(&dict, &self.settings.font_resolver, &self.settings.cmap_resolver);
            let index = font.map(|font| self.add_font(PdfFont::new(&dict, &font), font, Some(dict.clone())));
            self.by_key.insert(dict.cache_key(), index);
            index
        });
        index.or_else(|| self.stand_in())
    }

    fn stand_in(&mut self) -> Option<usize> {
        if self.stand_in.is_none() {
            let font = self.cache.standard_font(StandardFont::Helvetica, &self.settings.font_resolver);
            self.stand_in = font.map(|font| self.add_font(PdfFont::stand_in(), font, None));
        }
        self.stand_in
    }

    fn add_font(&mut self, about: PdfFont, font: Font<'a>, dict: Option<Dict<'a>>) -> usize {
        let symbols = ["Symbol", "dings"].iter().any(|s| about.name.contains(s));
        self.text.fonts.push(about);
        self.fonts.push(Loaded { font, dict, symbols, codes: HashMap::new() });
        self.fonts.len() - 1
    }

    fn show(&mut self, stream: usize, at: usize, op: &Op, s: &mut State) {
        let (Some(font), Some(operand)) = (s.font, op.operands.last()) else { return };
        let (first, state, show) = (self.text.letters.len(), s.clone(), self.text.shows.len());
        let items = if let Operand::Array(items) = operand { items } else { slice::from_ref(operand) };
        let PdfFont { vertical, missing, .. } = self.text.fonts[font];
        for (item, part) in items.iter().enumerate() {
            let bytes = match part {
                Operand::Str(bytes) => bytes,
                Operand::Number(gap) => {
                    let gap = -gap / 1000.0;
                    s.step(Vec2::new(gap, gap), 0.0, vertical);
                    continue;
                }
                _ => continue,
            };
            // The drawing engine leaves these out, because the stand-in font would show something else.
            let shown = !missing || bytes.is_ascii();
            let mut start = 0;
            while start < bytes.len() {
                let (code, known) = self.fonts[font].read(bytes, start);
                let len = (code.len as usize).max(1);
                let spaces = if (code.value, code.len) == (32, 1) { s.word_space } else { 0.0 };
                let extra = s.char_space + spaces;
                let (matrix, advance) = (s.letter_matrix(), known.advance.x);
                self.glyphs.push(Glyph { code: code.value, transform: matrix * known.to_origin, drawn: known.drawn });
                self.text.letters.push(Letter {
                    text: known.text,
                    place: Place { stream, op: at, item, start, len },
                    show,
                    font,
                    matrix,
                    advance,
                    step: if s.size == 0.0 { advance } else { advance + extra / s.size },
                    color: None,
                    visible: shown,
                    movable: !vertical && !missing && s.mode < 3,
                    editable: known.simple,
                });
                s.step(known.advance, extra, vertical);
                start += len;
            }
        }
        let layered = self.layers.last() == Some(&true);
        let letters = first..self.text.letters.len();
        self.text.shows.push(Show { stream, op: at, state, after: s.text, letters, layered });
    }
}

impl Loaded<'_> {
    fn read(&mut self, bytes: &[u8], at: usize) -> (CharCode, Known) {
        let code = self.font.read_code(bytes, at);
        let font = &self.font;
        let known = self.codes.entry(code).or_insert_with(|| {
            let id = font.map_code(code);
            let (text, drawn) = match font.glyph(id, code) {
                FontGlyph::Outline(glyph) => (glyph.as_unicode(), false),
                FontGlyph::Type3(glyph) => (glyph.as_unicode(), true),
            };
            let text = match text {
                Some(BfString::Char(c)) => cleaned(&c.to_string(), self.symbols),
                Some(BfString::String(s)) => cleaned(&s, self.symbols),
                None => String::new(),
            };
            Known {
                simple: !text.is_empty() && text.chars().all(is_simple),
                text,
                advance: font.code_advance(code) / 1000.0,
                to_origin: Affine::scale(0.001)
                    * Affine::translate(font.origin_displacement(code))
                    * Affine::scale_non_uniform(font.glyph_stretch(id, code), 1.0),
                drawn,
            }
        });
        (code, known.clone())
    }

    /// Every code that could stand for something.
    fn all_codes(&self) -> Vec<Vec<u8>> {
        let is_composite = |d: &Dict<'_>| d.get::<Name<'_>>("Subtype").is_some_and(|n| &*n == b"Type0");
        let Some(dict) = self.dict.as_ref().filter(|d| is_composite(d)) else {
            return (0..=255).map(|b| vec![b]).collect();
        };
        // The font's table of what each code says.
        let table = dict.get::<PdfStream<'_>>("ToUnicode").and_then(|s| s.decoded().ok());
        let Some(table) = table else {
            return (0..=u16::MAX).map(|c| c.to_be_bytes().to_vec()).collect();
        };
        let mut codes = vec![];
        for op in read(&table) {
            let strings = op.operands.iter().map(|o| if let Operand::Str(s) = o { s.as_slice() } else { &[] });
            let strings: Vec<&[u8]> = strings.collect();
            match op.name(&table) {
                b"endbfchar" => codes.extend(strings.chunks(2).map(|entry| entry[0].to_vec())),
                b"endbfrange" => {
                    for entry in strings.chunks(3).filter(|e| e.len() == 3 && e[0].len() == e[1].len()) {
                        let number = |s: &[u8]| s.iter().fold(0u32, |n, b| n << 8 | u32::from(*b));
                        let (first, last, len) = (number(entry[0]), number(entry[1]), entry[0].len().min(4));
                        let some = first..=last.min(first.saturating_add(0xFFFF));
                        codes.extend(some.map(|c| c.to_be_bytes()[4 - len..].to_vec()));
                    }
                }
                _ => {}
            }
        }
        codes
    }

    /// What a letter looks like, or `None` if there's nothing to draw or no width that can be trusted.
    fn form(&self, code: CharCode, known: &Known, used: bool) -> Option<Form> {
        let (id, width) = (self.font.map_code(code), known.advance.x);
        if id == GlyphId::NOTDEF || width <= 0.0 || !used && !self.has_width(code) {
            return None;
        }
        match self.font.glyph(id, code) {
            FontGlyph::Outline(glyph) => {
                let outline = glyph.outline();
                (known.text == " " || !outline.is_empty()).then(|| Form::new(width, &outline, 1000.0))
            }
            FontGlyph::Type3(glyph) => glyph.program().map(|_| Form { width, shape: None }),
        }
    }

    /// Whether the file says how wide this is. Without that, every program guesses something else.
    fn has_width(&self, code: CharCode) -> bool {
        let Some(dict) = &self.dict else { return true };
        let Some(inner) = dict.get::<Array<'_>>("DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next()) else {
            return true;
        };
        let by_number = dict.get::<Name<'_>>("Encoding").is_some_and(|n| &*n == b"Identity-H");
        let Some(widths) = inner.get::<Array<'_>>("W").filter(|_| by_number) else { return true };
        let mut items = widths.iter::<Object<'_>>();
        while let Some(Object::Number(first)) = items.next() {
            let first = first.as_f64() as u64;
            let last = match items.next() {
                Some(Object::Array(some)) => first.saturating_add(some.raw_iter().count() as u64),
                Some(Object::Number(last)) => {
                    items.next();
                    (last.as_f64() as u64).saturating_add(1)
                }
                _ => return false,
            };
            if (first..last).contains(&code.value.into()) {
                return true;
            }
        }
        false
    }
}

/// What a link, or a highlight from another program, covers.
fn mark(index: usize, note: &Dict<'_>) -> Option<Note> {
    let kind = note.get::<Name<'_>>("Subtype")?;
    let is_link = &*kind == b"Link";
    let is_mark = is_link || matches!(&*kind, b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly");
    if !is_mark || note.get::<u32>("F").unwrap_or(0) & HIDDEN != 0 {
        return None;
    }
    let r = note.get::<PdfRect>("Rect")?;
    let all = around(&[(r.x0, r.y0).into(), (r.x1, r.y1).into()]);
    let numbers: Vec<f64> = note.get::<Array<'_>>("QuadPoints").map(|q| q.iter::<f64>().collect()).unwrap_or_default();
    let four = |n: &[f64; 8]| [0, 2, 4, 6].map(|i| Point::new(n[i], n[i + 1]));
    let mut areas: Vec<[Point; 4]> = numbers.as_chunks().0.iter().map(four).collect();
    // Corners outside of the note's own area don't count.
    let room = all.inflate(2.0, 2.0);
    if areas.is_empty() || !areas.as_flattened().iter().all(|p| room.contains(*p)) {
        areas = vec![corners(all, Affine::IDENTITY)];
    }
    Some(Note { index, is_link, areas })
}

fn is_form(object: &PdfStream<'_>) -> bool {
    object.dict().get::<Name<'_>>("Subtype").is_some_and(|n| &*n == b"Form")
}

fn matrix_of(form: &Dict<'_>) -> Affine {
    Affine::new(form.get::<[f64; 6]>("Matrix").unwrap_or(Affine::IDENTITY.as_coeffs()))
}

fn points<const N: usize>(numbers: [f64; N]) -> Vec<Point> {
    numbers.chunks(2).map(|p| Point::new(p[0], p[1])).collect()
}

/// What a letter says, in the characters people type. Empty if it's a symbol only its font knows.
fn cleaned(text: &str, symbols: bool) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            _ if c.is_whitespace() => out.push(' '),
            '\u{AD}' => out.push('-'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            // How macOS stored these when it converted PostScript.
            '\u{F0DE}' if !symbols => out.push_str("fi"),
            '\u{F0DF}' if !symbols => out.push_str("fl"),
            '\u{FFFD}' | '\u{E000}'..='\u{F8FF}' | '\u{F0000}'.. => return String::new(),
            _ if c.is_control() || c as u32 & 0xFFFE == 0xFFFE => return String::new(),
            c => out.push(c),
        }
    }
    out
}

/// Letters that simply stand next to each other from left to right. In other scripts they join up,
/// change places or run the other way.
pub fn is_simple(c: char) -> bool {
    !matches!(c as u32,
        0x0590..=0x109F | 0x1780..=0x18AF | 0x1900..=0x1CFF | 0x200E..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069
        | 0xA800..=0xABFF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x11FFF | 0x1E800..=0x1EFFF)
}
