//! The list of pages being worked on, and undo.

use crate::{Delta, DrawError, Edit, EditError, Source};
use hayro::hayro_syntax::Pdf;
use lopdf::{Object, dictionary};
use std::sync::{
    Arc, LazyLock, OnceLock,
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
    edits: Vec<Arc<Edit>>,
    pub(crate) known: Known,
}

/// What was already worked out from a page's changes.
#[derive(Clone, Default)]
pub(crate) struct Known {
    pub delta: OnceLock<Result<Option<Arc<Delta>>, EditError>>,
    /// A file with just this page.
    pub file: OnceLock<Result<Arc<Pdf>, DrawError>>,
}

impl Page {
    /// Each side of the empty page.
    pub(crate) const EMPTY_SIDE: f64 = 1000.0;

    /// A page with nothing on it, for drawing something alone.
    pub(crate) fn empty() -> Self {
        static FILE: LazyLock<Arc<Source>> = LazyLock::new(|| {
            let mut file = lopdf::Document::with_version("1.7");
            let tree = file.new_object_id();
            let side = Object::from(Page::EMPTY_SIDE);
            let area = vec![0.into(), 0.into(), side.clone(), side];
            let page = file.add_object(dictionary! { "Type" => "Page", "Parent" => tree, "MediaBox" => area });
            file.set_object(tree, dictionary! { "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()] });
            let root = file.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
            file.trailer.set("Root", root);
            let mut bytes = vec![];
            file.save_to(&mut bytes).expect("writing to memory can't fail");
            Source::from_bytes("", bytes, None).expect("this file is fine")
        });
        Self { id: PageId::next(), source: FILE.clone(), index: 0, turns: 0, edits: vec![], known: Known::default() }
    }

    /// The same page with another change in this slot, or with something more on top.
    pub fn with(&self, slot: Option<usize>, edit: Edit) -> Self {
        let mut page = self.clone();
        let slot = slot.unwrap_or(page.edits.len());
        page.edits.splice(slot..(slot + 1).min(page.edits.len()), [Arc::new(edit)]);
        page.known = Known::default();
        page
    }

    /// The same page without one of its changes.
    pub fn without(&self, slot: usize) -> Self {
        let mut page = self.clone();
        page.edits.remove(slot);
        page.known = Known::default();
        page
    }

    /// The changes to it. The last ones are on top.
    pub fn edits(&self) -> &[Arc<Edit>] {
        &self.edits
    }
}

/// The pages in order. Copying one is cheap, which is what undo relies on.
#[derive(Clone, Default)]
pub struct Document {
    pub pages: Vec<Arc<Page>>,
    /// Some pages were left out on purpose, so files that are attached to the whole don't come along.
    pub(crate) is_excerpt: bool,
}

impl Document {
    /// Adds all pages of a file so that its first page ends up at position `at`.
    pub fn insert(&mut self, at: usize, source: &Arc<Source>) -> Vec<PageId> {
        let at = at.min(self.pages.len());
        let new: Vec<_> = (0..source.page_ids.len())
            .map(|index| Page {
                id: PageId::next(),
                source: source.clone(),
                index,
                turns: 0,
                edits: vec![],
                known: Known::default(),
            })
            .map(Arc::new)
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

    /// Replaces change number `slot` of a page, or takes it away. Without a slot it's added. Returns its
    /// number.
    pub fn set_edit(&mut self, page: PageId, slot: Option<usize>, edit: Option<Edit>) -> usize {
        let Some(page) = self.pages.iter_mut().find(|p| p.id == page) else { return 0 };
        let page = Arc::make_mut(page);
        page.known = Known::default();
        let slot = slot.unwrap_or(page.edits.len()).min(page.edits.len());
        page.edits.splice(slot..(slot + 1).min(page.edits.len()), edit.map(Arc::new));
        slot
    }

    /// Takes some changes of a page away and adds others. Returns the number of the first one that's new.
    pub fn replace(&mut self, page: PageId, slots: &[usize], new: Vec<Edit>) -> usize {
        let Some(page) = self.pages.iter_mut().find(|p| p.id == page) else { return 0 };
        let page = Arc::make_mut(page);
        page.known = Known::default();
        let old = std::mem::take(&mut page.edits).into_iter().enumerate();
        page.edits = old.filter(|(slot, _)| !slots.contains(slot)).map(|(_, edit)| edit).collect();
        let first = page.edits.len();
        page.edits.extend(new.into_iter().map(Arc::new));
        first
    }

    /// A document with just these pages.
    pub fn only(&self, ids: &[PageId]) -> Self {
        let pages: Vec<_> = self.pages.iter().filter(|p| ids.contains(&p.id)).cloned().collect();
        Self { is_excerpt: self.is_excerpt || pages.len() < self.pages.len(), pages }
    }
}

/// One state of the document. The number tells states apart without comparing them.
#[derive(Clone, Default)]
struct State {
    number: u64,
    document: Document,
}

/// Names a state of the document, see [`History::checkpoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint(u64);

/// The document with everything needed to undo and redo.
#[derive(Default)]
pub struct History {
    past: Vec<State>,
    now: State,
    future: Vec<State>,
    /// The number given to the latest state.
    last: u64,
    join: Option<u64>,
    saved: Option<Checkpoint>,
}

impl History {
    /// Starts with a document that's already in a file, so there's nothing to save.
    pub fn new(document: Document) -> Self {
        Self { now: State { number: 0, document }, saved: Some(Checkpoint(0)), ..Self::default() }
    }

    pub fn now(&self) -> &Document {
        &self.now.document
    }

    /// Changes the document. Consecutive changes with the same `join` number undo as one step.
    pub fn change(&mut self, join: Option<u64>, f: impl FnOnce(&mut Document)) {
        if join.is_none() || join != self.join {
            self.past.push(self.now.clone());
            only_last_stays_ready(&mut self.past);
            self.future.clear();
            self.join = join;
        }
        f(&mut self.now.document);
        self.last += 1;
        self.now.number = self.last;
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.join = None;
        let Some(past) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.now, past));
        only_last_stays_ready(&mut self.future);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.join = None;
        let Some(future) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, future));
        only_last_stays_ready(&mut self.past);
        true
    }

    pub fn is_saved(&self) -> bool {
        self.saved == Some(Checkpoint(self.now.number))
    }

    /// Names the document as it is now, for [`Self::mark_saved`]. Undo can come back to exactly this
    /// state, because the next change starts a new step.
    pub fn checkpoint(&mut self) -> Checkpoint {
        self.join = None;
        Checkpoint(self.now.number)
    }

    /// Call this once the state named by `checkpoint` is in a file.
    pub fn mark_saved(&mut self, at: Checkpoint) {
        self.saved = Some(at);
    }
}

/// Drops what was worked out from pages that only other states than the last still have. It's needed for
/// drawing them, but with large pictures it takes a lot of memory.
fn only_last_stays_ready(states: &mut [State]) {
    let Some((last, others)) = states.split_last_mut() else { return };
    for page in others.iter_mut().flat_map(|state| &mut state.document.pages) {
        let is_ready = page.known.delta.get().is_some() || page.known.file.get().is_some();
        if is_ready && !last.document.pages.iter().any(|p| Arc::ptr_eq(p, page)) {
            *page = Arc::new(Page { known: Known::default(), ..Page::clone(page) });
        }
    }
}
