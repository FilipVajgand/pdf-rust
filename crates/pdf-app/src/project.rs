//! The document in one window: its pages, undo, which pages are selected, and their pictures.

use crate::raster::Rasters;
use gpui::*;
use pdf_core::{Document, History, PageId, Source};
use std::sync::Arc;

#[derive(Default)]
pub struct Project {
    history: History,
    selected: Vec<PageId>,
    pub rasters: Rasters,
}

impl Project {
    pub fn document(&self) -> &Document {
        self.history.now()
    }

    pub fn selected(&self) -> &[PageId] {
        &self.selected
    }

    /// Adds files' pages before position `at`, or at the end.
    pub fn insert(&mut self, at: Option<usize>, source: &Arc<Source>, cx: &mut Context<Self>) {
        let first = self.document().pages.is_empty();
        self.history.change(None, |d| {
            d.insert(at.unwrap_or(usize::MAX), source);
        });
        if first {
            self.selected = self.document().pages.first().map(|p| p.id).into_iter().collect();
        }
        cx.notify();
    }
}
