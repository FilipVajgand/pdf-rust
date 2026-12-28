//! Small helpers for reading PDF objects.

use hayro::vello_cpu::kurbo::Rect;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::BTreeMap;

/// Objects that are added to a file.
#[derive(Clone, Debug)]
pub struct NewObjects {
    last: u32,
    pub objects: BTreeMap<ObjectId, Object>,
}

impl NewObjects {
    /// They get the numbers after this one.
    pub fn after(last: u32) -> Self {
        Self { last, objects: BTreeMap::new() }
    }

    /// The number of an object that will be added later.
    pub fn reserve(&mut self) -> ObjectId {
        self.last += 1;
        (self.last, 0)
    }

    pub fn add(&mut self, object: impl Into<Object>) -> ObjectId {
        let id = self.reserve();
        self.objects.insert(id, object.into());
        id
    }
}

/// Follows references until there's an actual value.
pub fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    static NULL: Object = Object::Null;
    doc.dereference(object).map_or(&NULL, |found| found.1)
}

/// Looks up a key and follows references. A missing key and a null value are the same thing.
pub fn get<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    dict.get(key).ok().map(|o| resolve(doc, o)).filter(|o| !o.is_null())
}

pub fn get_dict<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    get(doc, dict, key)?.as_dict().ok()
}

/// The items of an array, or nothing if it's missing.
pub fn get_array<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> &'a [Object] {
    get(doc, dict, key).and_then(|o| o.as_array().ok()).map_or(&[], Vec::as_slice)
}

/// An area given by two of its corners.
pub fn get_area(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<Rect> {
    let numbers = get_array(doc, dict, key).iter().map(|n| Some(resolve(doc, n).as_float().ok()? as f64));
    let &[x0, y0, x1, y1] = &numbers.collect::<Option<Vec<f64>>>()?[..] else { return None };
    Some(Rect::from_points((x0, y0), (x1, y1)))
}

/// The bytes of a text. Long ones can be streams.
pub fn text_bytes(object: &Object) -> Option<Vec<u8>> {
    match object {
        Object::String(bytes, _) => Some(bytes.clone()),
        Object::Stream(stream) => Some(stream.get_plain_content().unwrap_or_else(|_| stream.content.clone())),
        _ => None,
    }
}

pub fn is_name(doc: &Document, dict: &Dictionary, key: &[u8], name: &[u8]) -> bool {
    get(doc, dict, key).is_some_and(|o| o.as_name().is_ok_and(|n| n == name))
}

/// Looks for a key here and then in each parent, the way pages and form fields inherit settings.
pub fn inherited<'a>(doc: &'a Document, mut dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..64 {
        if let Ok(value) = dict.get(key)
            && !resolve(doc, value).is_null()
        {
            return Some(value);
        }
        dict = get_dict(doc, dict, b"Parent")?;
    }
    None
}
