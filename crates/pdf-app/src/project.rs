//! The document in one window: its pages, undo, which pages are selected, and their pictures.

use crate::raster::Rasters;
use gpui::*;
use pdf_core::{Checkpoint, Document, Edit, Found, History, Page, PageId, SaveOptions, Shrink, Source, Stamp, Swap};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

pub enum ProjectEvent {
    /// Something happened to this page, so it should be on screen.
    ShowPage(PageId),
    /// Scrolling brought this page to the middle of the window.
    PageInView(PageId),
    /// Undo or redo changed something on this page, which looked like this before.
    ShowChange(Arc<Page>),
}

impl EventEmitter<ProjectEvent> for Project {}

/// Where a document was saved.
#[derive(Clone)]
pub struct Place {
    pub path: PathBuf,
    /// So that saving again doesn't change that.
    pub how: SaveOptions,
    /// So that you're asked when something else changed the file since then.
    pub stamp: Stamp,
}

#[derive(Default)]
pub struct Project {
    history: History,
    selected: Vec<PageId>,
    /// Where a selection made with Shift starts.
    anchor: Option<PageId>,
    /// The file that Save writes to. There's none before the first time.
    place: Option<Place>,
    /// The files with a password that were in it then. You've decided whether to keep it.
    decided: Vec<Weak<Source>>,
    /// The number of the last step that was asked for.
    last_step: u64,
    /// Fonts that took the place of others, once you know about it.
    swaps: HashSet<(String, String)>,
    pub rasters: Rasters,
}

impl Project {
    pub fn document(&self) -> &Document {
        self.history.now()
    }

    /// True until the first file is opened.
    pub fn is_new(&self) -> bool {
        self.document().pages.is_empty() && !self.history.can_undo() && !self.history.can_redo()
    }

    /// Adds files' pages before position `at`, or at the end, and selects them.
    pub fn insert(&mut self, at: Option<usize>, mut sources: &[Arc<Source>], cx: &mut Context<Self>) {
        // After you've removed all pages, others are a new document. It doesn't belong in the old one's file.
        if self.document().pages.is_empty() && !sources.is_empty() {
            self.place = None;
        }
        if self.is_new()
            && let [first, rest @ ..] = sources
        {
            // The first file is where the document starts, so undo doesn't take it away.
            let mut document = Document::default();
            let pages = document.insert(0, first);
            self.history = History::new(document);
            self.select(pages.into_iter().take(1).collect(), cx);
            sources = rest;
            if !sources.is_empty() {
                self.history.change(None, |d| {
                    sources.iter().for_each(|s| drop(d.insert(usize::MAX, s)));
                });
            }
        } else if !sources.is_empty() {
            let mut at = at.unwrap_or(usize::MAX).min(self.document().pages.len());
            let mut new = vec![];
            self.history.change(None, |d| {
                for source in sources {
                    let pages = d.insert(at, source);
                    at += pages.len();
                    new.extend(pages);
                }
            });
            self.select_and_show(new, cx);
        }
        cx.notify();
    }

    // Selecting pages

    pub fn selected(&self) -> &[PageId] {
        &self.selected
    }

    pub fn page(&self, page: PageId) -> Option<&Arc<Page>> {
        self.document().pages.iter().find(|p| p.id == page)
    }

    fn position(&self, page: PageId) -> Option<usize> {
        self.document().pages.iter().position(|p| p.id == page)
    }

    pub fn select(&mut self, pages: Vec<PageId>, cx: &mut Context<Self>) {
        self.anchor = pages.first().copied();
        self.selected = pages;
        cx.notify();
    }

    fn select_and_show(&mut self, pages: Vec<PageId>, cx: &mut Context<Self>) {
        if let Some(page) = pages.first() {
            cx.emit(ProjectEvent::ShowPage(*page));
        }
        self.select(pages, cx);
    }

    /// Follows along when you scroll, so that Rotate and Delete mean the page you're looking at.
    /// Several selected pages stay as they are.
    pub fn look_at(&mut self, page: PageId, cx: &mut Context<Self>) {
        if self.selected.len() < 2 && self.selected.first() != Some(&page) {
            self.select(vec![page], cx);
            cx.emit(ProjectEvent::PageInView(page));
        }
    }

    /// What a click on a page selects: just that page, everything up to it, or that page as well.
    pub fn click(&mut self, page: PageId, keys: Modifiers, cx: &mut Context<Self>) {
        if keys.shift
            && let Some(from) = self.anchor.and_then(|a| self.position(a))
            && let Some(to) = self.position(page)
        {
            let pages = &self.document().pages[from.min(to)..=from.max(to)];
            self.selected = pages.iter().map(|p| p.id).collect();
        } else if keys.platform {
            match self.selected.iter().position(|p| *p == page) {
                Some(n) => drop(self.selected.remove(n)),
                None => self.selected.push(page),
            }
            self.anchor = Some(page);
        } else {
            self.select_and_show(vec![page], cx);
        }
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.select(self.document().pages.iter().map(|p| p.id).collect(), cx);
    }

    /// The first and last selected position.
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let pages = self.document().pages.iter().enumerate();
        let mut at = pages.filter(|(_, p)| self.selected.contains(&p.id)).map(|(i, _)| i);
        let first = at.next()?;
        Some((first, at.next_back().unwrap_or(first)))
    }

    // Changing pages

    fn change(&mut self, f: impl FnOnce(&mut Document, &[PageId]), cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let selected = &self.selected;
            self.history.change(None, |d| f(d, selected));
            cx.notify();
        }
    }

    pub fn rotate(&mut self, quarter_turns: i8, cx: &mut Context<Self>) {
        self.change(|d, pages| d.rotate(pages, quarter_turns), cx);
    }

    /// Removes the selected pages and selects the one that takes their place.
    pub fn delete(&mut self, cx: &mut Context<Self>) {
        let Some((at, _)) = self.selected_range() else { return };
        self.change(|d, pages| d.remove(pages), cx);
        let pages = &self.document().pages;
        let next = pages.get(at).or(pages.last()).map(|p| p.id);
        self.select_and_show(next.into_iter().collect(), cx);
    }

    /// Moves pages to just before position `before`.
    pub fn move_to(&mut self, pages: &[PageId], before: usize, cx: &mut Context<Self>) {
        let mut moved = self.document().clone();
        moved.move_to(pages, before);
        let order = |d: &Document| d.pages.iter().map(|p| p.id).collect::<Vec<_>>();
        if order(&moved) != order(self.document()) {
            self.history.change(None, |d| *d = moved);
            cx.notify();
        }
    }

    // Changing what's on a page

    /// A number for changes that are undone together.
    pub fn new_step(&mut self) -> u64 {
        self.last_step += 1;
        self.last_step
    }

    /// Changes something on a page, see [`Document::set_edit`].
    pub fn set_edit(
        &mut self,
        page: PageId,
        slot: Option<usize>,
        edit: Option<Edit>,
        step: u64,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut place = 0;
        self.history.change(Some(step), |d| place = d.set_edit(page, slot, edit));
        cx.notify();
        place
    }

    /// Puts others in the place of some changes of a page. Returns the slot of the first.
    pub fn replace(&mut self, page: PageId, slots: &[usize], new: Vec<Edit>, cx: &mut Context<Self>) -> usize {
        let mut first = 0;
        self.history.change(None, |d| first = d.replace(page, slots, new));
        cx.notify();
        first
    }

    /// Whether you haven't heard of this yet. You'll only be told once that one font stands in for another.
    pub fn is_news(&mut self, swap: &Swap) -> bool {
        swap.to.as_ref().is_none_or(|to| self.swaps.insert((swap.from.clone(), to.clone())))
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.travel(History::undo, cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.travel(History::redo, cx);
    }

    /// Undoes or redoes, and selects the pages that came back or look different now.
    fn travel(&mut self, step: fn(&mut History) -> bool, cx: &mut Context<Self>) {
        let (before, at) = (self.document().clone(), self.selected_range());
        if !step(&mut self.history) {
            return;
        }
        let pages = &self.document().pages;
        let is_same = |page: &Arc<Page>| before.pages.iter().any(|p| Arc::ptr_eq(p, page));
        // Only something on one page is different, so the pages stay where they are.
        let twins = pages.iter().zip(&before.pages).filter(|(a, b)| !Arc::ptr_eq(a, b));
        if let [(now, was)] = twins.collect::<Vec<_>>()[..]
            && pages.len() == before.pages.len()
            && (now.id, now.turns) == (was.id, was.turns)
        {
            let (page, was) = (now.id, was.clone());
            self.select(vec![page], cx);
            cx.emit(ProjectEvent::ShowChange(was));
            return;
        }
        let mut selected: Vec<_> = pages.iter().filter(|p| !is_same(p)).map(|p| p.id).collect();
        if selected.is_empty() {
            selected = self.selected.iter().copied().filter(|p| self.position(*p).is_some()).collect();
        }
        if selected.is_empty() {
            let at = at.map_or(0, |(first, _)| first);
            selected.extend(pages.get(at).or(pages.last()).map(|p| p.id));
        }
        self.select_and_show(selected, cx);
    }

    // Files

    pub fn is_saved(&self) -> bool {
        self.history.is_saved() || self.document().pages.is_empty()
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    pub fn path(&self) -> Option<&Path> {
        Some(&self.place()?.path)
    }

    /// The password of a page that came in after you decided about passwords.
    pub fn new_password(&self) -> Option<String> {
        let is_new = |source: &&Arc<Source>| !self.decided.iter().any(|known| known.as_ptr() == Arc::as_ptr(source));
        self.document().pages.iter().map(|page| &page.source).filter(is_new).find_map(|source| source.password.clone())
    }

    /// The document as it is now, and what to give [`Self::saved`] once it's written.
    pub fn to_save(&mut self) -> (Document, Checkpoint) {
        let at = self.history.checkpoint();
        (self.document().clone(), at)
    }

    pub fn saved(&mut self, document: &Document, at: Checkpoint, place: Place, cx: &mut Context<Self>) {
        self.history.mark_saved(at);
        self.place = Some(place);
        let locked = document.pages.iter().map(|page| &page.source).filter(|source| source.password.is_some());
        self.decided = locked.map(Arc::downgrade).collect();
        cx.notify();
    }

    fn first_source(&self) -> Option<&Arc<Source>> {
        self.document().pages.first().map(|p| &p.source)
    }

    /// Whether this is what's in a file, perhaps with changes that aren't saved yet.
    pub fn is_from(&self, file: &Path) -> bool {
        let Some(first) = self.first_source() else { return false };
        let (own, stamp) = match &self.place {
            Some(place) => (Some(&place.path), Some(&place.stamp)),
            None => (first.path.as_ref(), first.stamp.as_ref()),
        };
        let is_same =
            own.is_some_and(|own| own.canonicalize().is_ok_and(|a| file.canonicalize().is_ok_and(|b| a == b)));
        is_same && stamp.is_some_and(|stamp| stamp.check(file) == Found::Same)
    }

    /// What the document is called.
    pub fn name(&self) -> String {
        match (self.path(), self.first_source()) {
            (Some(path), _) => crate::dialogs::file_name(path),
            (None, Some(source)) => source.name.clone(),
            (None, None) => "PDF Rust".into(),
        }
    }

    /// Where a new file goes unless you pick another place: next to the first one.
    pub fn folder(&self) -> PathBuf {
        let near = self.path().or(self.first_source().and_then(|s| s.path.as_deref()));
        let folder = near.and_then(Path::parent).filter(|f| f.is_dir()).map(Path::to_path_buf);
        folder.or_else(|| std::env::home_dir().map(|h| h.join("Desktop"))).unwrap_or_default()
    }

    /// A name for the whole document that no file in that folder has yet.
    pub fn suggested_name(&self, how: &SaveOptions) -> String {
        let pages = &self.document().pages;
        let several = pages.iter().any(|p| !Arc::ptr_eq(&p.source, &pages[0].source));
        let what = match how.shrink {
            Shrink::None if several => "merged",
            Shrink::None => "edited",
            _ => "smaller",
        };
        let (mut stem, folder) = (self.stem(), self.folder());
        loop {
            stem = next_name(&stem, what);
            let name = format!("{stem}.pdf");
            if !folder.join(&name).exists() {
                return name;
            }
        }
    }

    /// A name for the selected pages on their own.
    pub fn suggested_name_for_selected(&self) -> String {
        match (self.selected.len(), self.selected_range()) {
            (1, Some((at, _))) => format!("{} (page {}).pdf", self.stem(), at + 1),
            (n, _) => format!("{} ({n} pages).pdf", self.stem()),
        }
    }

    /// The document's name without its ending.
    fn stem(&self) -> String {
        let name = self.name();
        match name.char_indices().rev().nth(3) {
            Some((at, _)) if name[at..].eq_ignore_ascii_case(".pdf") => name[..at].to_owned(),
            _ => name,
        }
    }
}

/// "a" becomes "a (edited)", then "a (edited 2)", then "a (edited 3)".
fn next_name(stem: &str, what: &str) -> String {
    let counted = stem.strip_suffix(')').and_then(|s| s.rsplit_once(&format!(" ({what}")));
    if let Some((base, count)) = counted {
        let count = if count.is_empty() { Some(1) } else { count.trim().parse::<u32>().ok() };
        if let Some(n) = count {
            return format!("{base} ({what} {})", n + 1);
        }
    }
    format!("{stem} ({what})")
}
