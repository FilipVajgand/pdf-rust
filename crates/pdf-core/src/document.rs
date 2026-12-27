//! The list of pages being worked on, and undo.

use crate::Source;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// Names one page for as long as it's in the document, wherever it moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageId(u64);

impl PageId {
    fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

/// One page: which page of which file, and what was done to it here.
#[derive(Clone)]
pub struct Page {
    pub id: PageId,
    pub source: Arc<Source>,
    /// The page's position in its own file.
    pub index: usize,
    /// Clockwise quarter turns, on top of the page's own rotation.
    pub turns: u8,
}

/// The pages in order. Copying one is cheap, which is what undo relies on.
#[derive(Clone, Default)]
pub struct Document {
    pub pages: Vec<Arc<Page>>,
}

impl Document {
    /// Adds all pages of a file so that its first page ends up at position `at`.
    pub fn insert(&mut self, at: usize, source: &Arc<Source>) -> Vec<PageId> {
        let at = at.min(self.pages.len());
        let new: Vec<_> = (0..source.page_ids.len())
            .map(|index| Arc::new(Page { id: PageId::next(), source: source.clone(), index, turns: 0 }))
            .collect();
        let ids = new.iter().map(|p| p.id).collect();
        self.pages.splice(at..at, new);
        ids
    }

    /// Moves pages to just before the page now at position `before`, keeping their order.
    pub fn move_to(&mut self, ids: &[PageId], before: usize) {
        let before = before.min(self.pages.len());
        let at = self.pages[..before].iter().filter(|p| !ids.contains(&p.id)).count();
        let (picked, mut rest): (Vec<_>, Vec<_>) = self.pages.drain(..).partition(|p| ids.contains(&p.id));
        rest.splice(at..at, picked);
        self.pages = rest;
    }

    pub fn remove(&mut self, ids: &[PageId]) {
        self.pages.retain(|p| !ids.contains(&p.id));
    }

    /// Turns pages clockwise, or the other way for negative numbers.
    pub fn rotate(&mut self, ids: &[PageId], quarter_turns: i8) {
        for page in self.pages.iter_mut().filter(|p| ids.contains(&p.id)) {
            let page = Arc::make_mut(page);
            page.turns = (page.turns as i8 + quarter_turns).rem_euclid(4) as u8;
        }
    }

    /// A document with just these pages.
    pub fn only(&self, ids: &[PageId]) -> Self {
        Self { pages: self.pages.iter().filter(|p| ids.contains(&p.id)).cloned().collect() }
    }
}

/// The document with everything needed to undo and redo.
#[derive(Default)]
pub struct History {
    past: Vec<Document>,
    now: Document,
    future: Vec<Document>,
    join: Option<u64>,
    /// How many steps `past` had when the document was last saved.
    saved: Option<usize>,
}

impl History {
    pub fn new(document: Document) -> Self {
        Self { now: document, saved: Some(0), ..Self::default() }
    }

    pub fn now(&self) -> &Document {
        &self.now
    }

    /// Changes the document. Consecutive changes with the same `join` number undo as one step.
    pub fn change(&mut self, join: Option<u64>, f: impl FnOnce(&mut Document)) {
        if join.is_none() || join != self.join {
            if self.saved.is_some_and(|at| at > self.past.len()) {
                self.saved = None;
            }
            self.past.push(self.now.clone());
            self.future.clear();
            self.join = join;
        }
        f(&mut self.now);
    }

    pub fn undo(&mut self) -> bool {
        self.join = None;
        let Some(past) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.now, past));
        true
    }

    pub fn redo(&mut self) -> bool {
        self.join = None;
        let Some(future) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, future));
        true
    }

    pub fn is_saved(&self) -> bool {
        self.saved == Some(self.past.len())
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.past.len());
        self.join = None;
    }
}
