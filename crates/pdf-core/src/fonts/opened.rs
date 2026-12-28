//! Looks inside an installed font.

use super::{installed::FontData, pdf::Form};
use harfrust::{Feature, FontRef, ShapeOptions, ShaperData, Tag, UnicodeBuffer};
use hayro::vello_cpu::kurbo::{BezPath, Shape as _};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};
use ttf_parser::{Face, GlyphId, Language, OutlineBuilder, Permissions, name_id};

/// An installed font that text can be written with.
pub(crate) struct Opened {
    pub data: &'static [u8],
    pub index: u32,
    pub face: Face<'static>,
    shaper: OnceLock<Option<(FontRef<'static>, ShaperData)>>,
    kerning: Mutex<HashMap<(char, char), f64>>,
}

/// One shape of a font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub id: u16,
    pub text: char,
    /// In font sizes.
    pub advance: f64,
}

#[derive(Default)]
struct Outline(BezPath);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to((x1, y1), (x, y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.curve_to((x1, y1), (x2, y2), (x, y));
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

fn outline(face: &Face<'_>, id: GlyphId) -> Option<BezPath> {
    let mut outline = Outline::default();
    face.outline_glyph(id, &mut outline)?;
    Some(outline.0)
}

/// Whether the makers of a font allow it inside documents, cut down to the letters in use.
pub fn may_embed(data: &[u8], index: u32) -> bool {
    let Ok(face) = Face::parse(data, index) else { return false };
    face.tables().os2.is_none()
        || face.permissions() != Some(Permissions::Restricted)
            && face.is_subsetting_allowed()
            && face.is_outline_embedding_allowed()
}

/// The shapes that show this text, or `None` if the font lacks one.
pub(crate) fn shapes(face: &Face<'_>, text: &str) -> Option<Vec<Shape>> {
    let shape = |c: char| {
        let id = face.glyph_index(c).filter(|id| id.0 != 0)?;
        // Some fonts have an entry for a character, but nothing to draw. Those with emoji have colored pictures, which
        // don't work in PDFs.
        let has_ink = || outline(face, id).is_some_and(|outline| outline.area() != 0.0);
        (c.is_whitespace() || has_ink()).then(|| Shape { id: id.0, text: c, advance: advance(face, id) })
    };
    text.chars().filter(|&c| !is_silent(c)).map(shape).collect()
}

fn advance(face: &Face<'_>, id: GlyphId) -> f64 {
    f64::from(face.glyph_hor_advance(id).unwrap_or(0)) / f64::from(face.units_per_em())
}

/// Characters that only say how others should look.
fn is_silent(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}')
}

impl Opened {
    /// `None` if it can't be read or its makers don't allow it in documents.
    pub fn new(data: FontData, index: u32) -> Option<Self> {
        // It stays open until the app quits, like the list of installed fonts.
        let data: &'static [u8] = (**Box::leak(Box::new(data))).as_ref();
        let face = Face::parse(data, index).ok().filter(|_| may_embed(data, index))?;
        Some(Self { data, index, face, shaper: OnceLock::new(), kerning: Mutex::default() })
    }

    pub fn shapes(&self, text: &str) -> Option<Vec<Shape>> {
        shapes(&self.face, text)
    }

    /// The name people know, such as "Georgia Bold".
    pub fn name(&self) -> Option<String> {
        let names = self.face.names().into_iter();
        let mut full =
            names.filter(|n| n.name_id == name_id::FULL_NAME && n.language() == Language::English_UnitedStates);
        // Apple's fonts keep it in an older form.
        full.find_map(|n| {
            let old = || n.name.is_ascii().then(|| String::from_utf8_lossy(n.name).into_owned());
            n.to_string().or_else(old)
        })
    }

    /// What a letter looks like.
    pub fn form(&self, text: &str) -> Option<Form> {
        let id = self.face.glyph_index(text.chars().next()?)?;
        let units = f64::from(self.face.units_per_em());
        Some(Form::new(advance(&self.face, id), &outline(&self.face, id)?, units))
    }

    /// How wide a text is, in font sizes.
    pub fn advance(&self, text: &str) -> Option<f64> {
        let one = |c| Some(advance(&self.face, self.face.glyph_index(c)?));
        text.chars().filter(|&c| !is_silent(c)).map(one).sum()
    }

    /// Whether its strokes end in little feet. The font's own description says so.
    pub fn has_serifs(&self) -> bool {
        let table = self.face.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2"));
        table.and_then(|t| t.get(32..34)).is_some_and(|kind| kind[0] == 2 && (2..=10).contains(&kind[1]))
    }

    /// How much further apart two characters are than their widths say, in font sizes.
    pub fn kerning(&self, left: &str, right: &str) -> f64 {
        let (Some(a), Some(b)) = (left.chars().last(), right.chars().next()) else { return 0.0 };
        let mut known = self.kerning.lock().unwrap_or_else(PoisonError::into_inner);
        *known.entry((a, b)).or_insert_with(|| self.pair(a, b).unwrap_or(0.0))
    }

    fn pair(&self, a: char, b: char) -> Option<f64> {
        let (font, data) = self
            .shaper
            .get_or_init(|| {
                let font = FontRef::from_index(self.data, self.index).ok()?;
                let data = ShaperData::new(&font);
                Some((font, data))
            })
            .as_ref()?;
        let mut text = UnicodeBuffer::new();
        text.push_str(&String::from_iter([a, b]));
        text.guess_segment_properties();
        // Joined letters would have to be split again to put the caret between them.
        let off = [b"liga", b"clig", b"calt", b"dlig"].map(|name| Feature::new(Tag::new(name), 0, ..));
        let shaped = data.shaper(font).build().shape(text, ShapeOptions::new().features(&off));
        let plain = [self.face.glyph_index(a)?, self.face.glyph_index(b)?];
        if !shaped.glyph_infos().iter().map(|i| i.glyph_id).eq(plain.map(|id| u32::from(id.0))) {
            return None;
        }
        let width: i32 = shaped.glyph_positions().iter().map(|p| p.x_advance).sum();
        let width = f64::from(width) / f64::from(self.face.units_per_em());
        Some(width - plain.map(|id| advance(&self.face, id)).iter().sum::<f64>()).filter(|k| k.abs() > 1e-6)
    }
}
