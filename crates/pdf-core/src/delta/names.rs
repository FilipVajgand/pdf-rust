//! The names that instructions have for fonts, drawings and so on.

use crate::{
    FontUse, PageText, Source, StreamKind,
    objects::{get_dict, inherited, resolve},
};
use lopdf::{Dictionary, Document, Object, ObjectId};

/// What a stream's names stand for.
#[derive(Default)]
pub struct Names {
    pub dict: Dictionary,
    pub fonts: Vec<(FontUse, Vec<u8>)>,
}

impl Names {
    /// The names that this stream of a page can use now.
    pub fn of(source: &Source, page: ObjectId, t: &PageText, stream: usize) -> Self {
        let doc = &source.doc;
        let fonts = t.streams[stream].fonts.iter().map(|(name, font)| (FontUse::Pdf(*font), name.clone()));
        let dict = resources(doc, page, t, stream).map(|r| r.0);
        Self { dict: dict.cloned().unwrap_or_default(), fonts: fonts.collect() }
    }

    pub fn get<'a>(&'a self, doc: &'a Document, kind: &[u8], name: &[u8]) -> Option<&'a Object> {
        get_dict(doc, &self.dict, kind)?.get(name).ok()
    }

    /// Gives something a new name.
    pub fn add(&mut self, doc: &Document, kind: &[u8], object: impl Into<Object>) -> Vec<u8> {
        let mut items = get_dict(doc, &self.dict, kind).cloned().unwrap_or_default();
        let name = (1..).map(|n| format!("New{n}").into_bytes()).find(|n| !items.has(n));
        let name = name.expect("there's always another number");
        items.set(name.clone(), object);
        self.dict.set(kind, items);
        name
    }

    pub fn remove(&mut self, doc: &Document, kind: &[u8], name: &[u8]) {
        if let Some(mut items) = get_dict(doc, &self.dict, kind).cloned() {
            items.remove(name);
            self.dict.set(kind, items);
        }
    }
}

/// The names for a stream, and the stream that they come with: drawings without any use those around them.
pub fn resources<'a>(
    doc: &'a Document,
    page: ObjectId,
    t: &PageText,
    mut stream: usize,
) -> Option<(&'a Dictionary, usize)> {
    loop {
        let (id, around) = match t.streams[stream].kind {
            StreamKind::Page => {
                let dict = inherited(doc, doc.get_dictionary(page).ok()?, b"Resources")?;
                return Some((resolve(doc, dict).as_dict().ok()?, stream));
            }
            StreamKind::Form { id, parent, .. } => (id, parent),
            StreamKind::Annotation { id, .. } => (id, 0),
        };
        let form = doc.get_object(id).and_then(Object::as_stream).ok()?;
        if let Some(own) = get_dict(doc, &form.dict, b"Resources") {
            return Some((own, stream));
        }
        stream = around;
    }
}

/// The object of a font that some stream of this page has a name for.
pub fn font_object(doc: &Document, page: ObjectId, t: &PageText, font: usize) -> Option<Object> {
    let named = t.streams.iter().enumerate().find_map(|(stream, s)| {
        let name = &s.fonts.iter().find(|f| f.1 == font)?.0;
        get_dict(doc, resources(doc, page, t, stream)?.0, b"Font")?.get(name).ok()
    });
    // The others come from a set of settings, and those can only refer to objects of their own.
    named.cloned().or_else(|| t.fonts[font].id.map(Object::from))
}
