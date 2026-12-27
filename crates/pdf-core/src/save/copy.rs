//! Copying pages and everything they use into a new file.

use super::{names, used::only_used};
use crate::{
    Delta, Document, Page,
    objects::{get, get_array, get_dict, inherited, is_name, resolve},
};
use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Which copy of an object is meant. The same page can be in the document twice; the two then share
/// pictures and fonts, but each needs its own links and form fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// One for every use of this source.
    Shared(usize),
    /// Only for the given repeat of this source.
    Repeat(usize, usize),
    /// Added or changed for the given page of the document.
    New(usize, usize),
}

impl Scope {
    pub fn source(self) -> usize {
        match self {
            Self::Shared(s) | Self::Repeat(s, _) | Self::New(s, _) => s,
        }
    }

    /// For things that all repeats of a page have in common.
    fn shared(self) -> Self {
        if let Self::New(..) = self { self } else { Self::Shared(self.source()) }
    }
}

pub struct Original<'a> {
    pub doc: &'a lopdf::Document,
    destinations: HashMap<&'a [u8], &'a Object>,
    /// Where each of its pages went: (repeat, new page).
    placed: HashMap<ObjectId, Vec<(usize, ObjectId)>>,
}

pub struct Placed<'a> {
    page: &'a Page,
    delta: Option<&'a Delta>,
    pub scope: Scope,
    id: ObjectId,
}

pub struct Copier<'a> {
    pub out: lopdf::Document,
    pub sources: Vec<Original<'a>>,
    pub pages: Vec<Placed<'a>>,
    /// Form fields and their parts that belong to pages in the document.
    pub fields: HashSet<(Scope, ObjectId)>,
    ids: HashMap<(Scope, ObjectId), ObjectId>,
    /// The first place where each part of a picture was seen.
    pictures: HashMap<(u64, u8), (Scope, ObjectId)>,
    queue: Vec<(Scope, ObjectId, ObjectId)>,
}

impl<'a> Copier<'a> {
    pub fn new(document: &'a Document, deltas: &'a [Option<Arc<Delta>>]) -> Self {
        let mut out = lopdf::Document::with_version("1.7");
        let (mut sources, mut pages) = (Vec::<Original>::new(), vec![]);
        let mut known = HashMap::new();
        for (page, delta) in document.pages.iter().zip(deltas) {
            let source = *known.entry(Arc::as_ptr(&page.source)).or_insert_with(|| {
                sources.push(Original::new(&page.source.doc));
                sources.len() - 1
            });
            if page.source.doc.version > out.version {
                out.version = page.source.doc.version.clone();
            }
            let id = out.new_object_id();
            let placed = sources[source].placed.entry(page.source.page_ids[page.index]).or_default();
            placed.push((placed.len(), id));
            pages.push(Placed { page, delta: delta.as_deref(), scope: Scope::Repeat(source, placed.len() - 1), id });
        }
        let (fields, ids, pictures) = Default::default();
        Self { out, sources, pages, fields, ids, pictures, queue: vec![] }
    }

    /// Each repeat of each source, in the order their first pages appear.
    pub fn repeats(&self) -> Vec<Scope> {
        let mut seen = HashSet::new();
        self.pages.iter().map(|p| p.scope).filter(|s| seen.insert(*s)).collect()
    }

    /// The page as it was, or as it is after changes. Its references are still those of its own file.
    pub fn old_page(&self, page: usize) -> Option<&'a Dictionary> {
        let Placed { page, delta, .. } = self.pages[page];
        match delta {
            Some(delta) => delta.objects.get(&delta.page)?.as_dict().ok(),
            None => page.source.doc.get_dictionary(page.source.page_ids[page.index]).ok(),
        }
    }

    fn object(&self, scope: Scope, old: ObjectId) -> Option<&'a Object> {
        match scope {
            Scope::New(_, page) => self.pages[page].delta?.objects.get(&old),
            scope => self.sources[scope.source()].doc.get_object(old).ok(),
        }
    }

    /// Writes page number `page` and returns its id.
    pub fn page(&mut self, page: usize, tree: ObjectId) -> ObjectId {
        let Placed { page: placed, delta, scope, id } = self.pages[page];
        let own = if delta.is_some() { Scope::New(scope.source(), page) } else { scope.shared() };
        let Original { doc, placed: here, .. } = &self.sources[scope.source()];
        let (doc, has_all_pages) = (*doc, here.len() == placed.source.page_ids.len());
        let mut new = dictionary! { "Type" => "Page", "Parent" => tree };
        if let Some(old) = self.old_page(page) {
            for (key, value) in old.iter() {
                match key.as_slice() {
                    b"Type" | b"Parent" | b"Rotate" | b"Annots" | b"Resources" | b"MediaBox" | b"CropBox" => {}
                    // Leftovers that can hold the old look or text of the page.
                    b"Thumb" | b"PieceInfo" | b"B" | b"StructParents" => {}
                    b"Contents" => new.set(key.clone(), self.copy(own, value)),
                    _ => new.set(key.clone(), self.copy(scope, value)),
                }
            }
            for key in [&b"Resources"[..], b"MediaBox", b"CropBox"] {
                let Some(value) = inherited(doc, old, key) else { continue };
                let list = resolve(doc, value).as_dict().ok().filter(|_| key == b"Resources" && !has_all_pages);
                let used = list.and_then(|list| only_used(placed, delta, old, list)).map(Object::Dictionary);
                new.set(key, self.copy(own, used.as_ref().unwrap_or(value)));
            }
            let annotations = self.annotations(scope, old);
            if !annotations.is_empty() {
                new.set("Annots", annotations);
            }
        }
        if !new.has(b"Resources") {
            new.set("Resources", Dictionary::new());
        }
        if !new.has(b"MediaBox") {
            let b = placed.original().media_box();
            new.set("MediaBox", [b.x0, b.y0, b.x1, b.y1].map(Object::from).to_vec());
        }
        if placed.total_turns() != 0 {
            new.set("Rotate", placed.total_turns() as i64 * 90);
        }
        self.out.set_object(id, new);
        id
    }

    fn annotations(&mut self, scope: Scope, page: &'a Dictionary) -> Vec<Object> {
        let doc = self.sources[scope.source()].doc;
        let mut kept = vec![];
        for annotation in get_array(doc, page, b"Annots") {
            let Ok(dict) = resolve(doc, annotation).as_dict() else { continue };
            if is_name(doc, dict, b"Subtype", b"Link") && self.leads_nowhere(scope, dict) {
                continue;
            }
            if is_signed(doc, dict) && get(doc, dict, b"AP").is_none() {
                continue;
            }
            // Some programs only find links that are objects of their own.
            let new = match self.copy(scope, annotation) {
                Object::Dictionary(d) => self.out.add_object(d).into(),
                other => other,
            };
            kept.push(new);
        }
        kept
    }

    /// Whether a link or bookmark goes to a page that isn't in the document.
    pub fn leads_nowhere(&self, scope: Scope, dict: &Dictionary) -> bool {
        let doc = self.sources[scope.source()].doc;
        let action = get_dict(doc, dict, b"A").filter(|a| is_name(doc, a, b"S", b"GoTo"));
        let goal = dict.get(b"Dest").ok().or_else(|| action?.get(b"D").ok());
        goal.is_some_and(|d| self.destination(scope, d).is_none())
    }

    /// Writes out where a link goes, or `None` if that page isn't in the document.
    pub fn destination(&self, scope: Scope, goal: &Object) -> Option<Object> {
        let source = &self.sources[scope.source()];
        let mut goal = resolve(source.doc, goal);
        if let Object::Name(name) | Object::String(name, _) = goal {
            goal = resolve(source.doc, source.destinations.get(name.as_slice())?);
        }
        if let Object::Dictionary(d) = goal {
            goal = get(source.doc, d, b"D")?;
        }
        let goal = goal.as_array().ok()?;
        let page = match goal.first()? {
            Object::Reference(id) => *id,
            // Some programs write the page's number instead.
            Object::Integer(n) => source.doc.page_iter().nth(usize::try_from(*n).ok()?)?,
            _ => return None,
        };
        let mut new = vec![self.placed(scope, page)?.into()];
        new.extend(goal[1..].iter().map(|o| resolve(source.doc, o).clone()));
        Some(new.into())
    }

    /// The new page for an old one: from the same repeat if it's there, else from any other.
    fn placed(&self, scope: Scope, page: ObjectId) -> Option<ObjectId> {
        let placed = self.sources[scope.source()].placed.get(&page)?;
        let same = placed.iter().find(|p| matches!(scope, Scope::Repeat(_, n) if n == p.0));
        same.or(placed.first()).map(|p| p.1)
    }

    /// Copies a value. What it refers to is copied by [`Self::finish`].
    pub fn copy(&mut self, scope: Scope, object: &Object) -> Object {
        match object {
            Object::Reference(id) => self.reference(scope, *id).map_or(Object::Null, Object::Reference),
            Object::Array(items) => items.iter().map(|o| self.copy(scope, o)).collect::<Vec<_>>().into(),
            Object::Dictionary(d) => self.dictionary(scope, d).into(),
            Object::Stream(s) => Stream::new(self.dictionary(scope, &s.dict), s.content.clone()).into(),
            other => other.clone(),
        }
    }

    fn dictionary(&mut self, scope: Scope, dict: &Dictionary) -> Dictionary {
        let mut new = Dictionary::new();
        let goes_to_page = is_name(self.sources[scope.source()].doc, dict, b"S", b"GoTo");
        for (key, value) in dict.iter() {
            let value = match key.as_slice() {
                b"StructParent" | b"StructParents" | b"PieceInfo" => continue,
                b"Dest" => self.destination(scope, value),
                b"D" if goes_to_page => self.destination(scope, value),
                b"Resources" | b"DR" => Some(self.copy(scope.shared(), value)),
                _ => Some(self.copy(scope, value)),
            };
            if let Some(value) = value {
                new.set(key.clone(), value);
            }
        }
        new
    }

    /// The new id for an old object, or `None` if it doesn't belong in the new file.
    pub fn reference(&mut self, scope: Scope, old: ObjectId) -> Option<ObjectId> {
        if let Some(page) = self.placed(scope, old) {
            return Some(page);
        }
        let scope = match scope {
            // Changes also refer to things that are in the file.
            Scope::New(source, _) if self.object(scope, old).is_none() => Scope::Shared(source),
            scope => scope,
        };
        let object = self.object(scope, old)?;
        let scope = match object {
            Object::Null => return None,
            _ if matches!(scope, Scope::New(..)) => scope,
            // Pages that aren't in the document, and the old file's page list.
            Object::Dictionary(d) if [&b"Page"[..], b"Pages", b"Catalog"].iter().any(|t| d.has_type(t)) => return None,
            Object::Stream(_) => Scope::Shared(scope.source()),
            _ => scope,
        };
        // A picture that's on several pages is stored once.
        let part = match scope {
            Scope::New(_, page) => self.pages[page].delta.and_then(|delta| delta.shared.get(&old)),
            _ => None,
        };
        let (scope, old) = part.map_or((scope, old), |part| *self.pictures.entry(*part).or_insert((scope, old)));
        Some(*self.ids.entry((scope, old)).or_insert_with(|| {
            let new = self.out.new_object_id();
            self.queue.push((scope, old, new));
            new
        }))
    }

    /// Copies everything that was referred to so far, and what that refers to.
    pub fn finish(&mut self) {
        while let Some((scope, old, new)) = self.queue.pop() {
            let doc = self.sources[scope.source()].doc;
            let Some(object) = self.object(scope, old) else { continue };
            let copied = match object {
                Object::Dictionary(d) if is_name(doc, d, b"Subtype", b"Widget") && is_signed(doc, d) => {
                    // The signature no longer matches the file, so only its picture stays.
                    let mut stamp = Dictionary::new();
                    for (key, value) in d.iter() {
                        if [&b"Rect"[..], b"P", b"F", b"AP", b"AS", b"NM", b"M"].contains(&key.as_slice()) {
                            stamp.set(key.clone(), value.clone());
                        }
                    }
                    stamp.set("Type", "Annot");
                    stamp.set("Subtype", "Stamp");
                    self.dictionary(scope, &stamp).into()
                }
                Object::Dictionary(d) if self.fields.contains(&(scope, old)) && d.has(b"Kids") => {
                    let mut field = d.clone();
                    let mut kids = get_array(doc, d, b"Kids").to_vec();
                    kids.retain(|k| k.as_reference().is_ok_and(|k| self.fields.contains(&(scope, k))));
                    field.set("Kids", kids);
                    self.dictionary(scope, &field).into()
                }
                object => self.copy(scope, object),
            };
            self.out.objects.insert(new, copied);
        }
    }

    /// The new id of an object that was already copied.
    pub fn copied(&self, scope: Scope, old: ObjectId) -> Option<ObjectId> {
        self.ids.get(&(scope, old)).copied()
    }
}

impl<'a> Original<'a> {
    fn new(doc: &'a lopdf::Document) -> Self {
        let mut destinations = HashMap::new();
        if let Ok(root) = doc.catalog() {
            if let Some(old) = get_dict(doc, root, b"Dests") {
                destinations.extend(old.iter().map(|(name, goal)| (name.as_slice(), goal)));
            }
            if let Some(tree) = get_dict(doc, root, b"Names").and_then(|n| n.get(b"Dests").ok()) {
                destinations.extend(names::entries(doc, tree));
            }
        }
        Self { doc, destinations, placed: HashMap::new() }
    }
}

/// Whether this is a signature field that has been signed.
pub fn is_signed(doc: &lopdf::Document, field: &Dictionary) -> bool {
    let is_signature =
        inherited(doc, field, b"FT").is_some_and(|t| resolve(doc, t).as_name().is_ok_and(|n| n == b"Sig"));
    is_signature && inherited(doc, field, b"V").is_some()
}
