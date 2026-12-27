//! Decides which font writes what.

use super::{
    choose::{Wanted, choose, ranked},
    installed::{FaceId, installed},
    pdf::{Code, Form},
};
use crate::{
    PageText, Source,
    draw::guarded,
    layout::Measure,
    letters::codes,
    textbox::{FontUse, Style, TextBox, UNREADABLE, clean, is_wide},
};
use std::{fmt, ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// The fonts that text on a page can be written with: those of the page, and those on this Mac.
#[derive(Clone)]
pub struct PageFonts {
    source: Arc<Source>,
    index: usize,
    text: Arc<PageText>,
}

/// Whether a font is bold, and whether it's italic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
}

/// A character needed another font.
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub missing: String,
    /// The font that lacks it.
    pub from: String,
    /// It's one that's in the PDF.
    pub in_file: bool,
    /// The font of the word now. `None` if no font has the character, so it was left out.
    pub to: Option<String>,
}

impl fmt::Display for Swap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { missing, from, in_file, to } = self;
        let Some(to) = to else { return write!(f, "No font on this Mac has “{missing}”.") };
        let from_here = if *in_file { "this PDF's " } else { "" };
        let to_here = if to == from { format!("the {to} on this Mac") } else { to.clone() };
        write!(f, "“{missing}” isn't in {from_here}{from}, so that word uses {to_here}.")
    }
}

impl PageFonts {
    pub fn new(source: &Arc<Source>, index: usize) -> Self {
        Self { source: source.clone(), index, text: source.page_text(index) }
    }

    pub fn text(&self) -> &PageText {
        &self.text
    }

    /// How one of the page's fonts writes a character. `None` if its shape isn't in the file.
    pub fn code_for(&self, font: usize, text: &str) -> Option<&Code> {
        let page = &self.source.pdf.pages()[self.index];
        let read = || guarded(|| codes(page, &self.text, font)).unwrap_or_default();
        self.text.fonts[font].codes.get_or_init(read).get(text)
    }

    pub fn can_write(&self, font: FontUse, text: &str) -> bool {
        match font {
            FontUse::Pdf(font) => self.code_for(font, text).is_some(),
            FontUse::Installed(face) => installed().open(face).is_some_and(|f| f.shapes(text).is_some()),
        }
    }

    /// Replaces some characters of a box, and finds fonts for the new ones. Returns the place after them.
    pub fn type_in(
        &self,
        b: &mut TextBox,
        range: Range<usize>,
        text: &str,
        style: Option<Style>,
    ) -> (usize, Vec<Swap>) {
        let font = style.as_ref().map_or_else(|| b.font_at(&range), |s| s.font);
        let (mut known, mut refused) = (String::new(), String::new());
        for c in clean(text).graphemes(true) {
            let fine = is_gap(c) || self.can_write(font, c) || self.closest(font, &[c]).is_some();
            if fine { &mut known } else { &mut refused }.push_str(c);
        }
        let end = b.replace(range, &known, style);
        let mut swaps = self.settle(b);
        if !refused.is_empty() {
            swaps.push(Swap { missing: refused, from: self.name(font), in_file: is_in_file(font), to: None });
        }
        (end, swaps)
    }

    /// Finds fonts for all characters that theirs doesn't have. A word never mixes two fonts that only
    /// look alike.
    pub fn settle(&self, b: &mut TextBox) -> Vec<Swap> {
        let mut swaps: Vec<Swap> = vec![];
        for word in words(b) {
            word.clone().for_each(|i| b.chars[i].instead = None);
            let is_missing = |b: &TextBox, i: usize| {
                let c = &b.chars[i];
                b.original(i).is_none() && c.text != UNREADABLE && !self.can_write(b.font(i), &c.text)
            };
            let missing: Vec<usize> = word.clone().filter(|&i| is_missing(b, i)).collect();
            let mut fonts: Vec<FontUse> = missing.iter().map(|&i| b.font(i)).collect();
            fonts.dedup();
            for font in fonts {
                let mine: Vec<usize> = missing.iter().copied().filter(|&i| b.font(i) == font).collect();
                let twins: Vec<Option<FontUse>> = mine.iter().map(|&i| self.twin(font, &b.chars[i].text)).collect();
                if twins.iter().all(Option::is_some) {
                    mine.iter().zip(twins).for_each(|(&i, twin)| b.chars[i].instead = twin);
                    continue;
                }
                let all: Vec<usize> =
                    word.clone().filter(|&i| b.font(i) == font && b.chars[i].text != UNREADABLE).collect();
                let texts: Vec<&str> = all.iter().map(|&i| b.chars[i].text.as_str()).collect();
                let one = self.closest(font, &texts);
                // If no font has the whole word, each missing character gets its own.
                let faces: Vec<(usize, FaceId)> = match one {
                    Some(face) => all.iter().map(|&i| (i, face)).collect(),
                    None => mine.iter().filter_map(|&i| Some((i, self.closest(font, &[&b.chars[i].text])?))).collect(),
                };
                for (i, face) in faces {
                    b.chars[i].instead = Some(FontUse::Installed(face));
                    if !mine.contains(&i) {
                        continue;
                    }
                    let (from, to) = (self.name(font), Some(installed().name(face)));
                    let missing = &b.chars[i].text;
                    match swaps.iter_mut().find(|s| s.from == from && s.to == to) {
                        Some(swap) if swap.missing.contains(missing) => {}
                        Some(swap) => swap.missing.push_str(missing),
                        None => swaps.push(Swap { missing: missing.clone(), from, in_file: is_in_file(font), to }),
                    }
                }
            }
        }
        swaps
    }

    /// The same font may be in a file several times, each time with other letters.
    fn twin(&self, font: FontUse, text: &str) -> Option<FontUse> {
        let FontUse::Pdf(me) = font else { return None };
        let fonts = &self.text.fonts;
        let same = |i: &usize| *i != me && fonts[*i].name == fonts[me].name && !fonts[*i].vertical;
        let mut twins = (0..fonts.len()).filter(same).filter(|_| !fonts[me].name.is_empty());
        twins.find(|&i| self.code_for(i, text).is_some()).map(FontUse::Pdf)
    }

    /// The installed font that comes closest to this one and has all of these characters.
    pub fn closest(&self, font: FontUse, needed: &[&str]) -> Option<FaceId> {
        choose(self.ranked(font), &self.wanted(font), needed)
    }

    /// What this font looks like.
    fn wanted(&self, font: FontUse) -> Wanted {
        match font {
            FontUse::Pdf(font) => {
                // Makes sure the list is there.
                self.code_for(font, "");
                let about = &self.text.fonts[font];
                let is_letter = |t: &str| t.chars().count() == 1 && t.chars().all(char::is_alphanumeric);
                let codes = about.codes.get().into_iter().flatten().filter(|(t, _)| is_letter(t));
                let mut forms: Vec<(String, Form)> = codes.map(|(t, c)| (t.clone(), c.form)).collect();
                forms.sort_by(|a, b| a.0.cmp(&b.0));
                Wanted {
                    name: about.name.clone(),
                    bold: about.bold,
                    italic: about.italic,
                    serif: about.serif,
                    mono: about.mono,
                    forms,
                }
            }
            FontUse::Installed(id) => {
                let (about, font) = (installed().face(id), installed().open(id));
                let letters = ('a'..='z').chain('A'..='Z').chain('0'..='9').map(String::from);
                Wanted {
                    name: about.postscript.clone(),
                    bold: about.is_bold(),
                    italic: about.italic,
                    serif: font.is_some_and(|f| f.has_serifs()),
                    mono: about.mono,
                    forms: letters.filter_map(|t| Some((t.clone(), font?.form(&t)?))).collect(),
                }
            }
        }
    }

    pub fn look(&self, font: FontUse) -> Look {
        let (bold, italic) = match font {
            FontUse::Pdf(font) => (self.text.fonts[font].bold, self.text.fonts[font].italic),
            FontUse::Installed(face) => (installed().face(face).is_bold(), installed().face(face).italic),
        };
        Look { bold, italic }
    }

    /// What a font and its bold and italic versions are called together, such as "Georgia".
    pub fn family(&self, font: FontUse) -> String {
        match font {
            FontUse::Pdf(font) => self.text.fonts[font].family(),
            FontUse::Installed(face) => installed().face(face).family.clone(),
        }
    }

    /// The families that this page uses.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = (0..self.text.fonts.len()).map(|i| self.family(FontUse::Pdf(i))).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    /// Makes text bold or italic, or takes that away. Text that no font has like that stays as it is.
    pub fn set_look(
        &self,
        b: &mut TextBox,
        range: Range<usize>,
        bold: Option<bool>,
        italic: Option<bool>,
    ) -> Vec<Swap> {
        let choose = |b: &TextBox, font, was, needed: &[&str]| {
            let now = self.look(font);
            let look = Look { bold: bold.unwrap_or(now.bold), italic: italic.unwrap_or(now.italic) };
            if now == look { Some(font) } else { self.find(b, &self.family(font), look, Some(font), was, needed) }
        };
        self.change_fonts(b, range, choose)
    }

    /// Writes text in another family, but just as bold and italic as it is.
    pub fn set_family(&self, b: &mut TextBox, range: Range<usize>, family: &str) -> Vec<Swap> {
        let choose = |b: &TextBox, font, was, needed: &[&str]| {
            let look = self.look(font);
            self.find(b, family, look, None, was, needed).or_else(|| {
                let face = installed().in_family(family, look.bold, look.italic)?;
                Some(FontUse::Installed(face)).filter(|&f| self.can_write(f, "a") || self.writes_all(f, needed))
            })
        };
        self.change_fonts(b, range, choose)
    }

    /// Gives characters another font. `choose` gets the font they have now, the one they had in the file, and
    /// all characters with that font.
    fn change_fonts(
        &self,
        b: &mut TextBox,
        range: Range<usize>,
        choose: impl Fn(&TextBox, FontUse, Option<FontUse>, &[&str]) -> Option<FontUse>,
    ) -> Vec<Swap> {
        let font = |b: &TextBox, i: usize| b.styles[b.chars[i].style].font;
        let was = |b: &TextBox, i: usize| b.chars[i].was.map(|was| b.styles[was.style].font);
        let mut known: Vec<((FontUse, Option<FontUse>), Option<FontUse>)> = vec![];
        for i in range.clone() {
            let key = (font(b, i), was(b, i));
            if known.iter().all(|k| k.0 != key) {
                let mine = range.clone().filter(|&i| font(b, i) == key.0).map(|i| b.chars[i].text.as_str());
                let mut needed: Vec<&str> = mine.filter(|t| !is_gap(t) && *t != UNREADABLE).collect();
                needed.sort_unstable();
                needed.dedup();
                known.push((key, choose(b, key.0, key.1, &needed)));
            }
        }
        if b.chars.is_empty() {
            let now = b.styles[b.style].font;
            if let Some(new) = choose(b, now, None, &[]) {
                b.restyle(0..0, |s| s.font = new);
            }
        }
        let new = |b: &TextBox, i: usize| known.iter().find(|k| k.0 == (font(b, i), was(b, i))).and_then(|k| k.1);
        let fonts: Vec<Option<FontUse>> = range.clone().map(|i| new(b, i)).collect();
        let mut start = range.start;
        for same in fonts.chunk_by(|a, b| a == b) {
            if let Some(font) = same[0] {
                b.restyle(start..start + same.len(), |s| s.font = font);
            }
            start += same.len();
        }
        self.settle(b)
    }

    /// A font of a family that has this look. If `now` is given, a font that only looks alike is fine too.
    fn find(
        &self,
        b: &TextBox,
        family: &str,
        look: Look,
        now: Option<FontUse>,
        was: Option<FontUse>,
        needed: &[&str],
    ) -> Option<FontUse> {
        // A font that isn't on this Mac may have been replaced by one that looks alike. This is the way back.
        let stands_in = |font: FontUse| {
            let twin = || self.closest(font, needed).map(|face| installed().face(face).family.clone());
            now.is_some_and(|now| matches!(now, FontUse::Installed(_))) && twin().is_some_and(|name| name == family)
        };
        let has_look = |font: &FontUse| self.look(*font) == look;
        let is_same = |font: &FontUse| self.family(*font) == family;
        // The text's own fonts are good even if they lack a letter: `settle` finds another one for its word.
        let own = b.styles.iter().map(|s| s.font).filter(|f| matches!(f, FontUse::Pdf(_)));
        let own = || was.into_iter().chain(own.clone()).filter(has_look);
        if let Some(font) = own().find(is_same).or_else(|| own().find(|&font| stands_in(font))) {
            return Some(font);
        }
        let writes_all = |font: &FontUse| self.writes_all(*font, needed);
        let on_page = (0..self.text.fonts.len()).filter(|&i| !self.text.fonts[i].vertical).map(FontUse::Pdf);
        if let Some(font) = on_page.filter(has_look).filter(is_same).find(writes_all) {
            return Some(font);
        }
        let in_family = |name: &str| {
            let face = installed().in_family(name, look.bold, look.italic).map(FontUse::Installed);
            face.filter(has_look).filter(writes_all)
        };
        in_family(family).or_else(|| {
            let alike = self.ranked(now?);
            alike.iter().find_map(|&face| in_family(&installed().face(face).family))
        })
    }

    fn writes_all(&self, font: FontUse, needed: &[&str]) -> bool {
        needed.iter().all(|text| self.can_write(font, text))
    }

    /// The installed fonts that look most like this one, best first.
    fn ranked(&self, font: FontUse) -> &[FaceId] {
        let known = match font {
            FontUse::Pdf(font) => &self.text.fonts[font].ranked,
            FontUse::Installed(face) => &installed().face(face).ranked,
        };
        known.get_or_init(|| ranked(&self.wanted(font)))
    }

    /// The name of a font that people know.
    pub fn name(&self, font: FontUse) -> String {
        match font {
            FontUse::Pdf(font) => self.text.fonts[font].title(),
            FontUse::Installed(face) => installed().name(face),
        }
    }
}

impl Measure for PageFonts {
    fn advance(&self, font: FontUse, text: &str) -> f64 {
        let known = match font {
            FontUse::Pdf(font) => self.code_for(font, text).map(|c| c.advance),
            FontUse::Installed(face) => installed().open(face).and_then(|f| f.advance(text)),
        };
        known.unwrap_or(if text == " " { 0.25 } else { 0.5 })
    }

    fn kerning(&self, font: FontUse, left: &str, right: &str) -> f64 {
        match font {
            FontUse::Pdf(_) => 0.0,
            FontUse::Installed(face) => installed().open(face).map_or(0.0, |f| f.kerning(left, right)),
        }
    }
}

fn is_in_file(font: FontUse) -> bool {
    matches!(font, FontUse::Pdf(_))
}

/// Spaces don't need a font: they're just distance.
fn is_gap(text: &str) -> bool {
    matches!(text, " " | "\n")
}

/// What switches fonts together: words, but single characters in scripts that don't separate words.
fn words(b: &TextBox) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = vec![];
    let mut open = false;
    for (i, c) in b.chars.iter().enumerate() {
        if is_gap(&c.text) {
            open = false;
        } else if c.text.starts_with(is_wide) {
            words.push(i..i + 1);
            open = false;
        } else if open {
            words.last_mut().expect("it's open").end = i + 1;
        } else {
            words.push(i..i + 1);
            open = true;
        }
    }
    words
}
