//! What a page really uses. Many programs give all pages of a file the same list of pictures and fonts, so a
//! page that's taken out of such a file would bring along those of all others.

use crate::{
    Delta, Page, Source,
    content::{Operand, read},
    objects::{get_array, get_dict, is_name, resolve},
};
use hayro::hayro_syntax::object::{ObjectIdentifier, Stream as PdfStream};
use lopdf::{Dictionary, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// The lists that several pages of a file have in common.
pub fn shared_lists(source: &Source) -> HashSet<ObjectId> {
    let mut uses: HashMap<ObjectId, usize> = HashMap::new();
    for id in source.page_ids.iter().flat_map(|page| lists(&source.doc, *page)) {
        *uses.entry(id).or_default() += 1;
    }
    uses.into_iter().filter(|(_, uses)| *uses > 1).map(|(id, _)| id).collect()
}

/// The objects with a page's list and its parts. A list that isn't an object counts as the one it's in.
fn lists(doc: &lopdf::Document, page: ObjectId) -> Vec<ObjectId> {
    let mut at = page;
    for _ in 0..64 {
        let Ok(dict) = doc.get_dictionary(at) else { break };
        if let Some(list) = get_dict(doc, dict, b"Resources") {
            let own = dict.get(b"Resources").and_then(Object::as_reference).unwrap_or(at);
            return [own].into_iter().chain(list.iter().filter_map(|(_, part)| part.as_reference().ok())).collect();
        }
        let Ok(parent) = dict.get(b"Parent").and_then(Object::as_reference) else { break };
        at = parent;
    }
    vec![]
}

/// The part of its list that a page uses. `None` if nothing in it can belong to other pages, or if it isn't
/// sure what's used. `dict` is the page as it is now.
pub fn only_used<'a>(
    page: &'a Page,
    delta: Option<&'a Delta>,
    dict: &'a Dictionary,
    list: &'a Dictionary,
) -> Option<Dictionary> {
    let source = &page.source;
    let shared = source.shared_lists.get_or_init(|| shared_lists(source));
    if shared.is_empty() || !lists(&source.doc, source.page_ids[page.index]).iter().any(|id| shared.contains(id)) {
        return None;
    }
    let mut used =
        Used { page, names: HashSet::new(), drawings: vec![], seen: HashSet::new(), has_inline_pictures: false };
    match dict.get(b"Contents").ok() {
        // A changed page has one new stream.
        Some(Object::Reference(id)) if let Some(Object::Stream(new)) = delta.and_then(|d| d.objects.get(id)) => {
            used.read(&new.content, list)?;
        }
        Some(_) => used.read(page.original().page_stream()?, list)?,
        None => {}
    }
    for note in get_array(&source.doc, dict, b"Annots") {
        let look = resolve(&source.doc, note).as_dict().ok().and_then(|note| get_dict(&source.doc, note, b"AP"));
        for (_, look) in look.into_iter().flatten() {
            used.drawings.extend(references(&source.doc, look).map(|id| (id, list)));
        }
    }
    while let Some((id, around)) = used.drawings.pop() {
        used.drawing(id, around)?;
    }
    used.pick(list)
}

/// The drawing for a note, or those for each of its states.
fn references<'a>(doc: &'a lopdf::Document, look: &'a Object) -> impl Iterator<Item = ObjectId> + 'a {
    let states = resolve(doc, look).as_dict().ok().into_iter().flat_map(|states| states.iter().map(|state| state.1));
    [look].into_iter().chain(states).filter_map(|look| look.as_reference().ok())
}

struct Used<'a> {
    page: &'a Page,
    /// Every name in the instructions, whatever it's for.
    names: HashSet<Vec<u8>>,
    /// Drawings to look at. Those without a list of their own use the one that's given here.
    drawings: Vec<(ObjectId, &'a Dictionary)>,
    seen: HashSet<ObjectId>,
    /// Pictures within the instructions can use any of the colours.
    has_inline_pictures: bool,
}

impl<'a> Used<'a> {
    /// Notes the names in some instructions. `None` if they can't all be read.
    fn read(&mut self, bytes: &[u8], list: &'a Dictionary) -> Option<()> {
        let doc = &self.page.source.doc;
        let ops = read(bytes);
        let rest = &bytes[ops.last().map_or(0, |op| op.range.end)..];
        if !rest.iter().all(|b| b.is_ascii_whitespace() || *b == 0) {
            return None;
        }
        self.has_inline_pictures |= ops.iter().any(|op| op.name(bytes) == b"BI");
        let names = ops.into_iter().flat_map(|op| op.operands).filter_map(|operand| match operand {
            Operand::Name(name) => Some(name),
            _ => None,
        });
        let names: HashSet<Vec<u8>> = names.collect();
        let (drawings, settings) = (get_dict(doc, list, b"XObject"), get_dict(doc, list, b"ExtGState"));
        for name in &names {
            let drawing = drawings.and_then(|d| d.get(name).ok()?.as_reference().ok());
            // Settings can have a drawing that says how much of the others is visible.
            let mask = settings.and_then(|s| get_dict(doc, get_dict(doc, s, name)?, b"SMask")?.get(b"G").ok());
            let mask = mask.and_then(|mask| mask.as_reference().ok());
            self.drawings.extend(drawing.into_iter().chain(mask).map(|id| (id, list)));
        }
        self.names.extend(names);
        Some(())
    }

    fn drawing(&mut self, id: ObjectId, around: &'a Dictionary) -> Option<()> {
        let doc = &self.page.source.doc;
        // Those that were added or changed always have their own list.
        let Ok(Object::Stream(stream)) = doc.get_object(id) else { return Some(()) };
        if is_name(doc, &stream.dict, b"Subtype", b"Image") || !self.seen.insert(id) {
            return Some(());
        }
        let engine = self.page.original().xref();
        let stream_there = engine.get::<PdfStream<'_>>(ObjectIdentifier::new(id.0, id.1.into()))?;
        let content = stream_there.decoded_data().ok()?;
        self.read(&content, get_dict(doc, &stream.dict, b"Resources").unwrap_or(around))
    }

    fn pick(self, list: &Dictionary) -> Option<Dictionary> {
        let doc = &self.page.source.doc;
        let mut picked = Dictionary::new();
        for (kind, all) in list.iter() {
            let Ok(all) = resolve(doc, all).as_dict() else {
                picked.set(kind.clone(), all.clone());
                continue;
            };
            let keeps_all = kind == b"ColorSpace" && self.has_inline_pictures;
            // Some colours replace the usual ones and are never named.
            let is_used = |name: &Vec<u8>| keeps_all || self.names.contains(name) || name.starts_with(b"Default");
            let mut part = Dictionary::new();
            for (name, value) in all.iter().filter(|(name, _)| is_used(name)) {
                // Letters that are drawings themselves can use any name here, if they have no list.
                let font = resolve(doc, value).as_dict().ok().filter(|_| kind == b"Font");
                if font.is_some_and(|f| is_name(doc, f, b"Subtype", b"Type3") && !f.has(b"Resources")) {
                    return None;
                }
                part.set(name.clone(), value.clone());
            }
            picked.set(kind.clone(), part);
        }
        Some(picked)
    }
}
