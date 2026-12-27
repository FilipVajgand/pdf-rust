//! Fonts inside PDFs.

use super::installed::{FaceId, installed, without_subset_tag};
use hayro::{
    hayro_syntax::object::{Array, Dict, Name},
    vello_cpu::kurbo::{BezPath, Shape},
};
use hayro_font::Font;
use lopdf::ObjectId;
use std::{collections::HashMap, sync::OnceLock};

/// A font as a PDF describes it.
#[derive(Clone, Debug, Default)]
pub struct PdfFont {
    /// Its object in the file, if it has one of its own.
    pub id: Option<ObjectId>,
    /// Its name, without the tag that says it only holds some of its letters.
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    /// All letters are equally wide.
    pub mono: bool,
    /// It's written from top to bottom.
    pub vertical: bool,
    /// The file uses this font without saying what it is, so Helvetica stands in.
    pub missing: bool,
    /// The file holds its shapes.
    pub(crate) embedded: bool,
    /// What it can write. This is only looked up when someone types.
    pub(crate) codes: OnceLock<HashMap<String, Code>>,
    /// The installed fonts that look most like it, best first.
    pub(crate) ranked: OnceLock<Vec<FaceId>>,
}

/// How a font in a PDF writes something.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub bytes: Vec<u8>,
    /// How far it moves along, in font sizes.
    pub advance: f64,
    pub(crate) form: Form,
}

/// What a letter looks like, in font sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Form {
    pub width: f64,
    /// How tall it is and how much ink it takes, if that's known.
    pub shape: Option<(f64, f64)>,
}

impl Form {
    pub fn new(width: f64, outline: &BezPath, units: f64) -> Self {
        let shape = (outline.bounding_box().y1 / units, outline.area().abs() / (units * units));
        Self { width, shape: Some(shape) }
    }

    /// How different two letters look.
    pub fn distance(&self, other: &Self) -> f64 {
        let shape = self.shape.zip(other.shape).map_or(0.0, |(a, b)| (a.0 - b.0).abs() + (a.1 - b.1).abs());
        (self.width - other.width).abs() + shape
    }
}

impl PdfFont {
    pub(crate) fn new(dict: &Dict<'_>, font: &Font<'_>) -> Self {
        let name = dict.get::<Name<'_>>("BaseFont").map(|n| plain_name(n.as_str()).to_owned());
        let id = dict.obj_id().map(|id| (id.obj_number, id.gen_number as u16));
        let inner = dict.get::<Array<'_>>("DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next());
        let about = inner.as_ref().unwrap_or(dict).get::<Dict<'_>>("FontDescriptor").unwrap_or_default();
        let number = |key: &str| about.get::<f64>(key).unwrap_or(0.0);
        let embedded = ["FontFile", "FontFile2", "FontFile3"].iter().any(|key| about.contains_key(*key));
        let vertical = !font.is_horizontal();
        let mut new = Self { id, name: name.unwrap_or_default(), vertical, embedded, ..Self::default() };
        new.set_look(number("Flags") as u32, number("FontWeight"), number("ItalicAngle"));
        new
    }

    pub(crate) fn stand_in() -> Self {
        Self { name: "Helvetica".into(), missing: true, ..Self::default() }
    }

    /// Works out what it looks like. Many programs leave out half of the description, so names count too.
    fn set_look(&mut self, flags: u32, weight: f64, angle: f64) {
        const SERIF: &str = "serif, roman, times, georgia, garamond, palatino, baskerville, cambria, didot, bodoni, caslon, \
            minion, century, bookman, charter, hoefler, constantia, merriweather, lora, playfair, antiqua, \
            slab, rockwell, cochin, perpetua, utopia, libertine, stix, nimbusrom, sabon, bembo, goudy, tiempos, \
            courier, mincho, songti, batang";
        let lower = self.name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        // "Myriad-Roman" is just the upright Myriad.
        let family = lower.split([',', '-']).next().unwrap_or_default();
        let is_serif = SERIF.split(", ").any(|w| family.contains(w));
        // TeX's own fonts have names such as "CMBX10": where it's from, its style, and its size.
        let letters = self.name.trim_end_matches(|c: char| c.is_ascii_digit());
        let is_tex = letters.len() < self.name.len() && letters.bytes().all(|b| b.is_ascii_uppercase());
        let tex = ["CM", "SF", "EC"].iter().find_map(|p| letters.strip_prefix(p)).filter(|_| is_tex);
        let is = |styles: &[&str]| tex.is_some_and(|t| styles.iter().any(|s| t.contains(s)));

        let flag = |bit: u32| flags & 1 << (bit - 1) != 0;
        self.mono = flag(1) || has(&["mono", "courier", "consol", "typewriter", "menlo"]) || is(&["TT"]);
        self.bold = flag(19) || weight >= 600.0 || has(&["bold", "black", "heavy", "demi"]) || is(&["BX"]);
        // Italics lean by a negative angle. macOS gives upright fonts a positive one if the text is slanted.
        self.italic = flag(7) || angle < 0.0 || has(&["italic", "oblique"]) || is(&["TI", "SL", "MI"]);
        let sans = has(&["sans", "gothic", "grotesk", "arial", "helvetica"]) || is(&["SS"]);
        self.serif = !sans && (flag(2) || is_serif || tex.is_some());
    }

    /// The name people know, such as "Georgia Bold".
    pub fn title(&self) -> String {
        if let Some(face) = installed().by_exact_name(&self.name) {
            return installed().name(face);
        }
        let mut words = String::new();
        let mut rest = self.name.chars().peekable();
        while let Some(c) = rest.next() {
            // "LTStd" is "LT Std", and "SourceSans" is "Source Sans".
            let starts_word = c.is_uppercase()
                && (words.ends_with(char::is_lowercase)
                    || words.ends_with(char::is_uppercase) && rest.peek().is_some_and(|c| c.is_lowercase()));
            if matches!(c, ',' | '-' | '_' | ' ') || starts_word {
                words.push(' ');
            }
            words.extend(Some(c).filter(|c| !matches!(c, ',' | '-' | '_' | ' ')));
        }
        // These only say that it's the plain one.
        let plain = ["MT", "PS", "PSMT", "Regular", "Roman", "Normal"];
        let words: Vec<&str> = words.split_whitespace().collect();
        let kept = words.iter().enumerate().filter(|(i, w)| *i == 0 || !plain.contains(w)).map(|w| *w.1);
        let title = kept.collect::<Vec<_>>().join(" ");
        if title.is_empty() { "font".into() } else { title }
    }
}

impl PdfFont {
    /// What the font and its bold and italic versions are called together.
    pub(crate) fn family(&self) -> String {
        if let Some(face) = installed().by_exact_name(&self.name) {
            return installed().face(face).family.clone();
        }
        const LOOKS: [&str; 9] = ["Bold", "Italic", "Oblique", "It", "Obl", "Semi", "Semibold", "Demi", "Demibold"];
        let title = self.title();
        let mut words: Vec<&str> = title.split(' ').collect();
        while words.len() > 1 && words.last().is_some_and(|last| LOOKS.contains(last)) {
            words.pop();
        }
        words.join(" ")
    }
}

/// A font's name without the leftovers of the programs that wrote it.
fn plain_name(name: &str) -> &str {
    let name = without_subset_tag(name);
    let name = name.strip_suffix("-Identity-H").or(name.strip_suffix("-Identity-V")).unwrap_or(name);
    name.split(['@', '~']).next().unwrap_or(name)
}
