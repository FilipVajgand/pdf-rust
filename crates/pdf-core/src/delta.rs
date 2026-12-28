//! Turns the changes to a page into PDF objects.
//!
//! Drawing and saving both use these, so what's on screen is what ends up in the file. The opened file
//! never changes: whatever looks different now is added as a new object that only this page refers to.

mod items;
mod marks;
mod names;
mod notes;
mod stream;
mod text;
pub mod write;

use crate::{
    FaceId, Item, Page, PageFonts, PageText, Source, StreamKind, TextBox,
    draw::guarded,
    fonts::embed::Embedded,
    objects::{NewObjects, get_array, resolve},
};
use hayro::vello_cpu::kurbo::{Affine, Point};
use lopdf::{Dictionary, Object, ObjectId, Stream};
use marks::Painted;
use names::Names;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt,
    sync::Arc,
};
use stream::{Changed, without};
use write::{matrix, write};

/// Something that was changed on a page or added to it.
#[derive(Clone, Debug, PartialEq)]
#[expect(clippy::large_enum_variant, reason = "they're always shared")]
pub enum Edit {
    Text(TextBox),
    Item(Item),
}

/// What's different about a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    /// The page's own object. Its new version is one of `objects`.
    pub page: ObjectId,
    /// The others are new. Their numbers aren't used in the file.
    pub objects: BTreeMap<ObjectId, Object>,
    /// Its notes that changed, by the numbers they have in the file.
    pub(crate) notes: BTreeMap<ObjectId, Object>,
    /// Those of pictures are the same on every page. This says which picture and which part of it.
    pub(crate) shared: BTreeMap<ObjectId, (u64, u8)>,
}

/// The changes to a page couldn't be worked out. This is always a bug, but the app shouldn't stop for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditError;

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The changes to a page couldn't be applied.")
    }
}

impl std::error::Error for EditError {}

impl Page {
    /// The objects that this page's changes lead to, or `None` if it still looks like in its file.
    pub fn delta(&self) -> Result<Option<Arc<Delta>>, EditError> {
        if self.edits().is_empty() {
            return Ok(None);
        }
        self.known.delta.get_or_init(|| guarded(|| work_out(self)).unwrap_or(Err(EditError))).clone()
    }
}

fn work_out(page: &Page) -> Result<Option<Arc<Delta>>, EditError> {
    let fonts = PageFonts::new(&page.source, page.index);
    let mut changes = Changes {
        source: &page.source,
        page: page.source.page_ids[page.index],
        fonts: &fonts,
        t: fonts.text(),
        new: NewObjects::after(page.source.doc.max_id),
        installed: vec![],
        streams: BTreeMap::new(),
        texts: vec![],
        removed: HashSet::new(),
        painted: BTreeMap::new(),
        moved: BTreeMap::new(),
        shared: BTreeMap::new(),
    };
    for edit in page.edits() {
        match &**edit {
            Edit::Text(b) => changes.text(b),
            Edit::Item(item) => changes.item(item),
        }
    }
    changes.finish_marks();
    // Edits that change nothing leave nothing to do.
    if changes.streams.is_empty() && changes.removed.is_empty() {
        return Ok(None);
    }
    changes.finish().map(|delta| Some(Arc::new(delta))).ok_or(EditError)
}

struct Changes<'a> {
    source: &'a Source,
    page: ObjectId,
    fonts: &'a PageFonts,
    t: &'a PageText,
    new: NewObjects,
    /// The Mac's fonts that are used here, and the objects they'll be.
    installed: Vec<(FaceId, ObjectId, Embedded)>,
    streams: BTreeMap<usize, Changed>,
    /// The boxes whose text or place changed.
    texts: Vec<&'a TextBox>,
    /// The letters that were there and aren't any more. They may be in another place now.
    removed: HashSet<usize>,
    /// Lines and areas that changed, by the stream and instruction that paints them.
    painted: BTreeMap<(usize, usize), Painted>,
    /// The areas of links and so on, by their place in [`PageText::notes`]. `None` for those that are gone.
    moved: BTreeMap<usize, Vec<Option<[Point; 4]>>>,
    shared: BTreeMap<ObjectId, (u64, u8)>,
}

impl Changes<'_> {
    fn changed(&mut self, stream: usize) -> &mut Changed {
        let new = || Changed { names: Names::of(self.source, self.page, self.t, stream), ..Changed::default() };
        self.streams.entry(stream).or_insert_with(new)
    }

    /// Takes the names of a changed stream, to add some and put them back.
    fn take_names(&mut self, stream: usize) -> Names {
        std::mem::take(&mut self.changed(stream).names)
    }

    fn finish(mut self) -> Option<Delta> {
        self.keep_order();
        let (t, doc) = (self.t, &self.source.doc);
        let shows: BTreeSet<usize> = self.removed.iter().map(|&id| t.letters[id].show).collect();
        for show in shows.into_iter().map(|show| &t.shows[show]) {
            let new = without(t, show, &self.removed);
            self.changed(show.stream).instead.insert(show.op, new);
        }
        for (_, id, font) in std::mem::take(&mut self.installed) {
            font.finish(id, &mut self.new);
        }
        // What was on the page as a note or form field and is part of the page now.
        let mut flat: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        // Drawings come after the stream that uses them, so this goes from the inside to the outside.
        while let Some((index, mut changed)) = self.streams.pop_last() {
            changed.clean_up(doc, self.page, t, index);
            if index == 0 && !flat.is_empty() {
                let texts = std::mem::take(&mut changed.on_top);
                changed.on_top = flat.values().flatten().copied().chain(texts).collect();
            }
            let content = changed.content(t, index);
            match t.streams[index].kind {
                StreamKind::Page => {
                    let mut page = doc.get_dictionary(self.page).ok()?.clone();
                    page.set("Contents", self.new.add(Stream::new(Dictionary::new(), content)));
                    page.set("Resources", changed.names.dict);
                    let notes = self.notes(&page, &flat);
                    if page.has(b"Annots") {
                        page.set("Annots", notes.list);
                    }
                    let mut objects = self.new.objects;
                    objects.insert(self.page, page.into());
                    return Some(Delta { page: self.page, objects, notes: notes.changed, shared: self.shared });
                }
                StreamKind::Form { parent, op, id } => {
                    let form = self.form(index, id, changed.names, content, None)?;
                    let parent = self.changed(parent);
                    let mut draw = vec![];
                    write(&mut draw, "Do", vec![Object::Name(parent.names.add(doc, b"XObject", form))]);
                    parent.instead.insert(op, draw);
                }
                StreamKind::Annotation { index: note, id } => {
                    let place = t.streams[index].start.ctm;
                    let form = self.form(index, id, changed.names, content, Some(place))?;
                    let page = self.changed(0);
                    let mut draw = b"q\n".to_vec();
                    write(&mut draw, "Do", vec![Object::Name(page.names.add(doc, b"XObject", form))]);
                    draw.extend(b"Q\n");
                    flat.insert(note, draw);
                }
            }
        }
        None
    }

    /// The note that a stream shows, if it's one.
    fn note(&self, stream: usize) -> Option<&Dictionary> {
        let StreamKind::Annotation { index, .. } = self.t.streams[stream].kind else { return None };
        let doc = &self.source.doc;
        let notes = get_array(doc, doc.get_dictionary(self.page).ok()?, b"Annots").iter();
        notes.filter_map(|note| resolve(doc, note).as_dict().ok()).nth(index)
    }

    /// The layer that all of a drawing or note is in.
    fn layer(&self, stream: usize) -> Option<Object> {
        let doc = &self.source.doc;
        let (StreamKind::Form { id, .. } | StreamKind::Annotation { id, .. }) = self.t.streams[stream].kind else {
            return None;
        };
        let own = &doc.get_object(id).ok()?.as_stream().ok()?.dict;
        [Some(own), self.note(stream)].into_iter().flatten().find_map(|dict| dict.get(b"OC").ok()).cloned()
    }

    /// Adds a changed copy of a drawing.
    fn form(
        &mut self,
        stream: usize,
        id: ObjectId,
        names: Names,
        content: Vec<u8>,
        place: Option<Affine>,
    ) -> Option<ObjectId> {
        let mut dict = self.source.doc.get_object(id).ok()?.as_stream().ok()?.dict.clone();
        for old in [&b"Filter"[..], b"DecodeParms", b"DL", b"F", b"FFilter", b"FDecodeParms", b"PieceInfo"] {
            dict.remove(old);
        }
        dict.set("Subtype", "Form");
        dict.set("Resources", names.dict);
        if let Some(layer) = self.layer(stream) {
            dict.set("OC", layer);
        }
        if let Some(place) = place {
            dict.set("Matrix", matrix(place));
        }
        Some(self.new.add(Stream::new(dict, content)))
    }
}
