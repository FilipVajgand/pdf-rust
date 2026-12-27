//! Puts an installed font into a PDF, with just the letters that are used.

use super::{
    installed::{FaceId, installed},
    opened::Opened,
};
use crate::objects::NewObjects;
use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat, dictionary};
use std::hash::{DefaultHasher, Hash, Hasher};
use subsetter::GlyphRemapper;
use ttf_parser::{GlyphId, RawFace, Tag};

pub struct Embedded {
    id: FaceId,
    font: &'static Opened,
    /// From the font's own numbers to those in the file.
    glyphs: GlyphRemapper,
    /// What each of them says, starting with number 1.
    texts: Vec<char>,
}

impl Embedded {
    /// `None` if the font can't be read or doesn't allow this.
    pub fn new(id: FaceId) -> Option<Self> {
        Some(Self { id, font: installed().open(id)?, glyphs: GlyphRemapper::new(), texts: vec![] })
    }

    /// The bytes that write some text with this font, or `None` if it lacks something.
    pub fn code(&mut self, text: &str) -> Option<Vec<u8>> {
        let mut bytes = vec![];
        for shape in self.font.shapes(text)? {
            let glyph = self.glyphs.remap(shape.id);
            if usize::from(glyph) > self.texts.len() {
                self.texts.push(shape.text);
            }
            bytes.extend(glyph.to_be_bytes());
        }
        Some(bytes)
    }

    /// Adds the font to a file as object `id`.
    pub fn finish(self, id: ObjectId, new: &mut NewObjects) {
        let face = &self.font.face;
        let about = installed().face(self.id);
        let scale = 1000.0 / f64::from(face.units_per_em());
        let scaled = |n: i16| Object::Real(rounded(f64::from(n) * scale));
        let used: Vec<u16> = self.glyphs.remapped_gids().collect();
        let name = format!("{}+{}", tag(&used), about.postscript);

        let mut widths: Vec<Object> = vec![];
        for &glyph in &used {
            let width = face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0);
            widths.push(Object::Real(rounded(f64::from(width) * scale)));
        }
        // The library that cuts it down keeps the outlines as they are, whichever kind they are.
        let cut = subsetter::subset(self.font.data, self.font.index, &self.glyphs).unwrap_or_default();
        let compact = RawFace::parse(&cut, 0).ok().and_then(|f| f.table(Tag::from_bytes(b"CFF ")));
        let (kind, key, mut file) = match compact {
            Some(cff) => {
                let about = dictionary! { "Subtype" => "CIDFontType0C" };
                ("CIDFontType0", "FontFile3", Stream::new(about, cff.to_vec()))
            }
            None => {
                let about = dictionary! { "Length1" => cut.len() as i64 };
                ("CIDFontType2", "FontFile2", Stream::new(about, cut))
            }
        };
        _ = file.compress();
        let file = new.add(file);

        let bounds = face.global_bounding_box();
        let mut descriptor = dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => name.as_str(),
            "Flags" => flags(self.font, about.mono, about.italic),
            "FontBBox" => [bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max].map(scaled).to_vec(),
            "ItalicAngle" => face.italic_angle(),
            "Ascent" => scaled(face.ascender()),
            "Descent" => scaled(face.descender()),
            "CapHeight" => scaled(face.capital_height().unwrap_or(face.ascender())),
            // Fonts don't say how thick their stems are. This is what their weight suggests.
            "StemV" => (10.0 + 0.244 * (f64::from(about.weight) - 50.0)) as f32,
            "FontWeight" => i64::from(about.weight),
        };
        descriptor.set(key, file);
        let descriptor = new.add(descriptor);
        let text = |s: &str| Object::String(s.as_bytes().to_vec(), StringFormat::Literal);
        let mut inner = dictionary! {
            "Type" => "Font",
            "Subtype" => kind,
            "BaseFont" => name.as_str(),
            "CIDSystemInfo" => dictionary! { "Registry" => text("Adobe"), "Ordering" => text("Identity"), "Supplement" => 0 },
            "FontDescriptor" => descriptor,
            "W" => vec![0.into(), widths.into()],
        };
        if kind == "CIDFontType2" {
            inner.set("CIDToGIDMap", "Identity");
        }
        let inner = new.add(inner);
        let mut table = Stream::new(Dictionary::new(), to_unicode(&self.texts));
        _ = table.compress();
        let table = new.add(table);
        let font = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => if kind == "CIDFontType0" { format!("{name}-Identity-H") } else { name },
            "Encoding" => "Identity-H",
            "DescendantFonts" => vec![inner.into()],
            "ToUnicode" => table,
        };
        new.objects.insert(id, font.into());
    }
}

/// Three digits after the point are far more than anyone could see, and keep files small.
fn rounded(n: f64) -> f64 {
    (n * 1000.0).round() / 1000.0
}

/// Six letters that tell different cut-down copies of a font apart.
fn tag(glyphs: &[u16]) -> String {
    let mut hasher = DefaultHasher::new();
    glyphs.hash(&mut hasher);
    let hash = hasher.finish();
    (0..6).map(|i| char::from(b'A' + (hash >> (i * 8)) as u8 % 26)).collect()
}

fn flags(font: &Opened, mono: bool, italic: bool) -> i64 {
    i64::from(mono) | i64::from(font.has_serifs()) << 1 | 1 << 2 | i64::from(italic) << 6
}

/// Says which character each code stands for, so that the text can be searched and copied.
fn to_unicode(texts: &[char]) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) \
         /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(usize, &char)> = (1..).zip(texts).collect();
    // A table may have at most 100 lines.
    for some in entries.chunks(100) {
        out += &format!("{} beginbfchar\n", some.len());
        for (code, c) in some {
            let hex: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
            out += &format!("<{code:04X}> <{hex}>\n");
        }
        out += "endbfchar\n";
    }
    out += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
    out.into_bytes()
}
