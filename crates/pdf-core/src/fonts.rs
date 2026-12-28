//! Fonts: those on this Mac, and those inside PDFs.

pub mod choose;
pub mod embed;
pub mod installed;
mod opened;
pub mod page;
pub mod pdf;

pub use opened::may_embed;
