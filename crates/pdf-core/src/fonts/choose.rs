//! Finds the installed font that comes closest to another one.

use super::{
    installed::{FaceId, installed},
    opened::shapes,
    pdf::Form,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

/// What a replacement should look like.
pub(super) struct Wanted {
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
    /// What some of its letters look like.
    pub forms: Vec<(String, Form)>,
}

/// Fonts made for reading. Of two that fit equally well, the first wins.
const SANS: &str = "Arial, Helvetica, Helvetica Neue, Verdana, Tahoma, Trebuchet MS, Avenir, Avenir Next, Gill Sans, Futura, \
    Optima, Lucida Grande, Geneva, Arial Narrow, Avenir Next Condensed, Calibri, Segoe UI, Open Sans, Roboto, \
    Inter, Lato, Montserrat, Noto Sans, Source Sans 3, PT Sans, Ubuntu, Century Gothic, Arial Black";
const SERIF: &str = "Times New Roman, Times, Georgia, Palatino, Baskerville, Hoefler Text, Charter, Didot, Bodoni 72, \
    Iowan Old Style, Cochin, Garamond, EB Garamond, Cambria, PT Serif, Noto Serif, Rockwell, STIX Two Text, \
    American Typewriter";
const MONO: &str = "Menlo, Monaco, Andale Mono, Consolas, SF Mono, PT Mono, Courier New";
const SERIF_MONO: &str = "Courier New, Courier";
/// For characters that those don't have.
const OTHERS: &str = "Arial Unicode MS, Hiragino Sans, Hiragino Mincho ProN, PingFang SC, Songti SC, Apple SD Gothic Neo, \
    Apple Symbols, STIX Two Math, Zapf Dingbats";

/// Installed fonts that look like this, best first.
pub(super) fn ranked(like: &Wanted) -> Vec<FaceId> {
    let fonts = installed();
    // An installed font with this name can still be another one, or another version of it.
    let same = fonts.by_name(&like.name, like.bold, like.italic);
    let same = same.filter(|&id| like.distance(id).is_some_and(|off| off < 0.03));
    let widths = like.forms.iter().map(|(_, f)| f.width);
    let (narrowest, widest) = widths.fold((f64::MAX, 0f64), |(a, b), w| (a.min(w), b.max(w)));
    let mono = like.mono || like.forms.len() >= 8 && widest - narrowest < 0.002;
    let families = match (mono, like.serif) {
        (true, true) => SERIF_MONO,
        (true, false) => MONO,
        (false, true) => SERIF,
        (false, false) => SANS,
    };
    let faces = families.split(", ").flat_map(|name| fonts.family(name));
    // Nobody sees such a small difference, so then the better known font comes first.
    let steps = |id: FaceId| Some(((like.distance(id)? + like.other_style(id)) / 0.002).round() as i64);
    let mut faces: Vec<(i64, FaceId)> = faces.filter_map(|&id| Some((steps(id)?, id))).collect();
    faces.sort_by_key(|f| f.0);
    same.into_iter().chain(faces.into_iter().map(|f| f.1)).collect()
}

/// The installed font that comes closest to this one and has all of these characters. That's itself, if it has them.
pub fn closest(id: FaceId, needed: &[&str]) -> Option<FaceId> {
    if installed().open(id).is_some_and(|font| needed.iter().all(|text| font.shapes(text).is_some())) {
        return Some(id);
    }
    let like = Wanted::installed(id);
    choose(installed().face(id).ranked.get_or_init(|| ranked(&like)), &like, needed)
}

/// The first of these fonts that has all the characters, or else any other installed font.
pub(super) fn choose(ranked: &[FaceId], like: &Wanted, needed: &[&str]) -> Option<FaceId> {
    let fonts = installed();
    let fits = |id: &FaceId| fonts.open(*id).is_some_and(|f| needed.iter().all(|t| f.shapes(t).is_some()));
    let first = ranked.iter().copied().find(fits);
    let mut others = OTHERS.split(", ").filter_map(|name| fonts.by_name(name, like.bold, like.italic));
    first.or_else(|| others.find(fits)).or_else(|| anyone(like, needed))
}

/// Looks through all installed fonts. That takes a moment, so the answers are remembered.
fn anyone(like: &Wanted, needed: &[&str]) -> Option<FaceId> {
    type Known = HashMap<(String, bool, bool), Option<FaceId>>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let key = (needed.concat(), like.bold, like.italic);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    *known.entry(key).or_insert_with(|| {
        let has = |face: &ttf_parser::Face<'_>| needed.iter().all(|t| shapes(face, t).is_some());
        let mut found = installed().all_with(has);
        found.sort_by_key(|&id| {
            let face = installed().face(id);
            (face.italic != like.italic, face.is_bold() != like.bold)
        });
        found.into_iter().find(|&id| installed().open(id).is_some())
    })
}

impl Wanted {
    pub fn installed(id: FaceId) -> Self {
        let (about, font) = (installed().face(id), installed().open(id));
        let letters = ('a'..='z').chain('A'..='Z').chain('0'..='9').map(String::from);
        Self {
            name: about.postscript.clone(),
            bold: about.is_bold(),
            italic: about.italic,
            serif: font.is_some_and(|f| f.has_serifs()),
            mono: about.mono,
            forms: letters.filter_map(|t| Some((t.clone(), font?.form(&t)?))).collect(),
        }
    }

    /// How different its letters look on average. `None` if the font can't be used.
    fn distance(&self, id: FaceId) -> Option<f64> {
        /// More letters would hardly change the result.
        const ENOUGH: usize = 16;
        let font = installed().open(id)?;
        let some = self.forms.iter().step_by(self.forms.len().div_ceil(ENOUGH).max(1));
        let off: Vec<f64> = some.filter_map(|(text, form)| Some(form.distance(&font.form(text)?))).collect();
        Some(if off.is_empty() { 0.0 } else { off.iter().sum::<f64>() / off.len() as f64 })
    }

    /// What it costs if one of them is bold or italic and the other isn't.
    fn other_style(&self, id: FaceId) -> f64 {
        let about = installed().face(id);
        let other = |a: bool, b: bool, off: f64| if a == b { 0.0 } else { off };
        other(about.is_bold(), self.bold, 0.05) + other(about.italic, self.italic, 0.3)
    }
}
