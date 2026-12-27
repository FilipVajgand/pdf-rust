//! Bookmarks.

use super::copy::{Copier, Scope};
use crate::objects::{get, get_dict, resolve};
use lopdf::{Dictionary, Object, ObjectId, dictionary};
use std::collections::HashSet;

struct Item {
    dict: Dictionary,
    kids: Vec<Item>,
    open: bool,
}

/// All files' bookmarks, one file after the other.
pub fn write(copier: &mut Copier) -> Option<Object> {
    let mut items = vec![];
    for scope in copier.repeats() {
        let doc = copier.sources[scope.source()].doc;
        let outline = doc.catalog().ok().and_then(|c| get_dict(doc, c, b"Outlines"));
        if let Some(first) = outline.and_then(|o| o.get(b"First").ok()) {
            items.extend(read(copier, scope, first, &mut HashSet::new(), 0));
        }
    }
    if items.is_empty() {
        return None;
    }
    let root = copier.out.new_object_id();
    let (first, last, count) = write_level(&mut copier.out, root, items);
    let outline = dictionary! { "Type" => "Outlines", "First" => first, "Last" => last, "Count" => count };
    copier.out.set_object(root, outline);
    Some(root.into())
}

/// Reads one level. A bookmark is kept if its page is, or if something under it is.
fn read(copier: &mut Copier, scope: Scope, first: &Object, seen: &mut HashSet<ObjectId>, depth: usize) -> Vec<Item> {
    let doc = copier.sources[scope.source()].doc;
    let (mut items, mut next) = (vec![], Some(first));
    while let Some(id) = next.and_then(|n| n.as_reference().ok()) {
        let (true, Ok(old)) = (seen.insert(id), doc.get_dictionary(id)) else { break };
        next = old.get(b"Next").ok();
        let had_kids = get(doc, old, b"First").is_some();
        let kids = match old.get(b"First") {
            Ok(first) if depth < 64 => read(copier, scope, first, seen, depth + 1),
            _ => vec![],
        };
        let gone = copier.leads_nowhere(scope, old);
        let leads_somewhere = !gone && (old.has(b"Dest") || old.has(b"A"));
        if kids.is_empty() && (gone || (had_kids && !leads_somewhere)) {
            continue;
        }
        let mut dict = Dictionary::new();
        for key in [&b"Title"[..], b"C", b"F"] {
            if let Some(value) = get(doc, old, key) {
                dict.set(key, copier.copy(scope, value));
            }
        }
        if let (false, Some(goal)) = (gone, old.get(b"Dest").ok().and_then(|d| copier.destination(scope, d))) {
            dict.set("Dest", goal);
        } else if let (false, Ok(action)) = (gone, old.get(b"A")) {
            dict.set("A", copier.copy(scope, resolve(doc, action)));
        }
        let open = get(doc, old, b"Count").and_then(|c| c.as_i64().ok()).is_some_and(|c| c > 0);
        items.push(Item { dict, kids, open });
    }
    items
}

/// Writes one level and returns its first and last bookmark and how many are visible.
fn write_level(out: &mut lopdf::Document, parent: ObjectId, items: Vec<Item>) -> (ObjectId, ObjectId, i64) {
    let ids: Vec<ObjectId> = items.iter().map(|_| out.new_object_id()).collect();
    let mut visible = ids.len() as i64;
    for (i, Item { mut dict, kids, open }) in items.into_iter().enumerate() {
        dict.set("Parent", parent);
        if i > 0 {
            dict.set("Prev", ids[i - 1]);
        }
        if let Some(&next) = ids.get(i + 1) {
            dict.set("Next", next);
        }
        if !kids.is_empty() {
            let (first, last, count) = write_level(out, ids[i], kids);
            dict.set("First", first);
            dict.set("Last", last);
            dict.set("Count", if open { count } else { -count });
            visible += if open { count } else { 0 };
        }
        out.set_object(ids[i], dict);
    }
    (ids[0], ids[ids.len() - 1], visible)
}
