//! Everything the PDF editor does that isn't a window: open, draw, edit, save.

mod document;
mod source;

pub use document::{Document, History, Page, PageId};
pub use source::{OpenError, Source};
