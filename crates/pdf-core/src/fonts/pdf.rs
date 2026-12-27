//! Fonts inside PDFs.

use super::installed::without_subset_tag;
use hayro::hayro_syntax::object::{Dict, Name};
use hayro_font::Font;
use lopdf::ObjectId;

/// A font as a PDF describes it.
#[derive(Clone, Debug)]
pub struct PdfFont {
    /// Its object in the file, if it has one of its own.
    pub id: Option<ObjectId>,
    /// Its name, without the tag that says it only holds some of its letters.
    pub name: String,
    /// It's written from top to bottom.
    pub vertical: bool,
    /// The file uses this font without saying what it is, so Helvetica stands in.
    pub missing: bool,
}

impl PdfFont {
    pub(crate) fn new(dict: &Dict<'_>, font: &Font<'_>) -> Self {
        let name = dict.get::<Name<'_>>("BaseFont").map(|n| without_subset_tag(n.as_str()).to_owned());
        let id = dict.obj_id().map(|id| (id.obj_number, id.gen_number as u16));
        Self { id, name: name.unwrap_or_default(), vertical: !font.is_horizontal(), missing: false }
    }

    pub(crate) fn stand_in() -> Self {
        Self { id: None, name: "Helvetica".into(), vertical: false, missing: true }
    }
}
