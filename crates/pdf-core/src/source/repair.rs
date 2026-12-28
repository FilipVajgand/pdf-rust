//! Damaged files. What can't be found where it should be, the drawing engine searches for, so what's on screen is
//! usually complete. What's saved has to be the same, so it's made from what the engine finds.

use crate::objects::{get_array, inherited, is_name};
use hayro::hayro_syntax::{
    Pdf,
    object::{Dict, MaybeRef, Name, Object as Found, ObjectIdentifier},
};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary, xref::XrefEntry};
use std::collections::HashSet;

/// How deep values can be inside each other. No real file comes close.
const DEEPEST: usize = 100;

/// What a file refers to, but doesn't have.
#[derive(Debug, PartialEq, Eq)]
pub enum Missing {
    Nothing,
    /// Things that were deleted by a later change. The drawing engine would still show them.
    Deleted,
    /// Things that should be there, but can't be read.
    Lost,
}

pub fn missing(doc: &Document) -> Missing {
    fn look(object: &Object, found: &mut impl FnMut(ObjectId)) {
        match object {
            Object::Reference(id) => found(*id),
            Object::Array(items) => items.iter().for_each(|item| look(item, found)),
            Object::Dictionary(dict) | Object::Stream(Stream { dict, .. }) => {
                dict.iter().for_each(|(_, value)| look(value, found));
            }
            _ => {}
        }
    }
    let (mut deleted, mut lost) = (false, false);
    let mut found = |id: ObjectId| {
        if !doc.objects.contains_key(&id) {
            match doc.reference_table.get(id.0) {
                Some(XrefEntry::Free | XrefEntry::UnusableFree) => deleted = true,
                _ => lost = true,
            }
        }
    };
    doc.objects.values().chain(doc.trailer.iter().map(|(_, value)| value)).for_each(|object| look(object, &mut found));
    let is_cut =
        |object: &Object| object.as_stream().is_ok_and(|s| s.content.is_empty() && s.dict.get(b"Length").is_err());
    lost |= doc.objects.values().any(is_cut) || doc.page_iter().any(|page| doc.get_dictionary(page).is_err());
    match (lost, deleted) {
        (true, _) => Missing::Lost,
        (false, true) => Missing::Deleted,
        (false, false) => Missing::Nothing,
    }
}

/// The file as the drawing engine sees it. The old trailer says where the title and author are.
pub fn as_drawn(pdf: &Pdf, trailer: Option<&Dictionary>) -> Document {
    let mut copy = Copy { doc: Document::with_version("1.7"), queue: vec![] };
    let root = pdf.xref().root_id();
    copy.queue.extend(id_of(root));
    let info = trailer.and_then(|t| t.get(b"Info").ok()?.as_reference().ok());
    copy.queue.extend(info);
    let mut pages: Vec<Dict<'_>> = pdf.pages().iter().map(|page| page.raw().clone()).collect();
    if pages.is_empty() {
        // The list of pages leads nowhere, but they can still be there.
        let is_page = |dict: &Dict<'_>| dict.get::<Name<'_>>("Type").is_some_and(|kind| *kind == *b"Page");
        pages.extend(pdf.objects().into_iter().filter_map(Found::into_dict).filter(is_page));
    }
    let pages: Vec<_> = pages.iter().map(|p| (p.obj_id().and_then(id_of), copy.dictionary(p, 0))).collect();
    copy.all(pdf);

    // It gets a new list of pages in any case. One that it had to search for has no number.
    let mut doc = copy.doc;
    let used = doc.objects.keys().copied().chain(pages.iter().filter_map(|(id, _)| *id));
    doc.max_id = used.map(|id| id.0).max().unwrap_or(0);
    let tree = list(&mut doc, pages);
    let old = id_of(root).and_then(|root| doc.get_dictionary(root).ok()).cloned();
    let mut catalog = old.unwrap_or_default();
    catalog.set("Type", "Catalog");
    catalog.set("Pages", tree);
    let root = doc.add_object(catalog);
    doc.trailer.set("Root", root);
    if let Some(info) = info.filter(|id| doc.objects.contains_key(id)) {
        doc.trailer.set("Info", info);
    }
    doc
}

/// Makes a new list of pages. Those without a number get one.
fn list(doc: &mut Document, pages: Vec<(Option<ObjectId>, Dictionary)>) -> ObjectId {
    let tree = doc.new_object_id();
    let mut kids: Vec<Object> = vec![];
    for (id, old) in pages {
        let mut page = old.clone();
        for key in [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"] {
            if let Some(value) = inherited(doc, &old, key) {
                page.set(key, value.clone());
            }
        }
        page.set("Type", "Page");
        page.set("Parent", tree);
        let id = id.unwrap_or_else(|| doc.new_object_id());
        doc.set_object(id, page);
        kids.push(id.into());
    }
    doc.set_object(tree, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids });
    tree
}

/// Some files list a page more than once. Here every place in the list needs a page of its own, so that it can be
/// changed without the others.
pub fn separate(doc: &mut Document) {
    let mut seen = HashSet::new();
    if doc.page_iter().all(|page| seen.insert(page)) {
        return;
    }
    let mut listed = Listed { doc, pages: vec![], inside: vec![], steps: 0 };
    if let Some(tree) = doc.catalog().ok().and_then(|catalog| catalog.get(b"Pages").ok()?.as_reference().ok()) {
        listed.add(tree);
    }
    let mut seen = HashSet::new();
    let page = |id: ObjectId| {
        // Links go to the first one.
        (seen.insert(id).then_some(id), doc.get_dictionary(id).cloned().unwrap_or_default())
    };
    let pages = listed.pages.into_iter().map(page).collect();
    let tree = list(doc, pages);
    if let Ok(catalog) = doc.catalog_mut() {
        catalog.set("Pages", tree);
    }
}

/// Pages as often as they're listed.
struct Listed<'a> {
    doc: &'a Document,
    pages: Vec<ObjectId>,
    /// The parts of the list that this part is in.
    inside: Vec<ObjectId>,
    steps: usize,
}

impl Listed<'_> {
    fn add(&mut self, id: ObjectId) {
        /// A few parts that repeat each other could ask for billions of pages.
        const MOST_STEPS: usize = 10_000;
        self.steps += 1;
        if self.steps > MOST_STEPS || self.inside.len() > DEEPEST || self.inside.contains(&id) {
            return;
        }
        let part = self.doc.get_dictionary(id).ok().filter(|part| is_name(self.doc, part, b"Type", b"Pages"));
        let Some(part) = part else { return self.pages.push(id) };
        self.inside.push(id);
        get_array(self.doc, part, b"Kids")
            .iter()
            .filter_map(|kid| kid.as_reference().ok())
            .for_each(|kid| self.add(kid));
        self.inside.pop();
    }
}

struct Copy {
    doc: Document,
    queue: Vec<ObjectId>,
}

fn id_of(id: ObjectIdentifier) -> Option<ObjectId> {
    Some((id.obj_number, id.gen_number.try_into().ok()?))
}

impl Copy {
    /// Copies everything in the queue and what that refers to.
    fn all(&mut self, pdf: &Pdf) {
        while let Some(id) = self.queue.pop() {
            if self.doc.objects.contains_key(&id) {
                continue;
            }
            let found = pdf.xref().get::<Found<'_>>(ObjectIdentifier::new(id.0, id.1.into()));
            let object = found.map_or(Object::Null, |object| self.object(&object, 0));
            self.doc.objects.insert(id, object);
        }
        self.doc.objects.retain(|_, object| !object.is_null());
    }

    fn object(&mut self, object: &Found<'_>, depth: usize) -> Object {
        if depth > DEEPEST {
            return Object::Null;
        }
        match object {
            Found::Null(_) => Object::Null,
            Found::Boolean(value) => Object::Boolean(*value),
            Found::Number(n) if n.as_f64().fract() == 0.0 && n.as_f64().abs() < 1e15 => Object::Integer(n.as_i64()),
            Found::Number(n) => Object::Real(n.as_f64()),
            Found::String(text) => Object::String(text.as_bytes().to_vec(), StringFormat::Literal),
            Found::Name(name) => Object::Name(name.to_vec()),
            Found::Array(items) => items.raw_iter().map(|item| self.value(&item, depth)).collect::<Vec<_>>().into(),
            Found::Dict(dict) => self.dictionary(dict, depth).into(),
            Found::Stream(stream) => {
                Stream::new(self.dictionary(stream.dict(), depth), stream.raw_data().into_owned()).into()
            }
        }
    }

    fn dictionary(&mut self, dict: &Dict<'_>, depth: usize) -> Dictionary {
        dict.entries().map(|(key, value)| (key.to_vec(), self.value(&value, depth))).collect()
    }

    fn value(&mut self, value: &MaybeRef<Found<'_>>, depth: usize) -> Object {
        match value {
            MaybeRef::Ref(id) => id_of((*id).into()).map_or(Object::Null, |id| {
                self.queue.push(id);
                Object::Reference(id)
            }),
            MaybeRef::NotRef(object) => self.object(object, depth + 1),
        }
    }
}
