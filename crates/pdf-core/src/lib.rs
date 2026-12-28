//! Everything the PDF editor does that isn't a window: open, draw, edit, save.

mod blocks;
mod boxes;
mod caret;
pub mod content;
mod delta;
mod document;
mod draw;
mod fonts;
mod items;
mod layout;
mod letters;
mod marked;
mod marks;
mod objects;
mod picture;
mod regroup;
mod save;
mod shrink;
mod signature;
mod source;
mod textbox;

pub use blocks::{Align, Block, BlockLine};
pub use boxes::PageBox;
pub use caret::Caret;
pub use delta::{Delta, Edit, EditError};
pub use document::{Checkpoint, Document, History, Page, PageId};
pub use draw::{Bitmap, DrawError, Part, draw};
pub use fonts::installed::{Face, FaceId, FontData, InstalledFonts, installed};
pub use fonts::{
    embed::Embedded,
    may_embed,
    page::{Look, PageFonts, Swap},
    pdf::{Code, PdfFont},
};
pub use hayro::vello_cpu::kurbo;
pub use items::{Highlight, Ink, Item, What, draw_item, smooth};
pub use layout::{At, Layout, Line, Measure, layout};
pub use letters::{
    Clip, Letter, Note, PageText, Place, Setting, SettingKind, Shape, ShapeKind, Show, State, Stream, StreamKind,
};
pub use marked::{letters_between, word_at};
pub use marks::{Mark, MarkKind, MarkPart};
pub use objects::NewObjects;
pub use picture::{NotAPicture, Picture};
pub use save::{
    Found, SaveError, SaveOptions, Stamp, is_password, read_file, save, sizes, to_bytes, to_bytes_with, write_file,
};
pub use shrink::Shrink;
pub use signature::off_paper;
pub use source::{OpenError, Source};
pub use textbox::{Char, Color, FontUse, LetterCopy, Origin, OriginLine, Style, TextBox, UNREADABLE, Was};
