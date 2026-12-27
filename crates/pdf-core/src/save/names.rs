//! Name trees: how a PDF stores things that are looked up by name.

use crate::objects::{get_array, resolve};
use lopdf::{Document, Object};
use std::collections::HashSet;

/// Every name in the tree with its value, in the tree's order.
pub fn entries<'a>(doc: &'a Document, root: &'a Object) -> Vec<(&'a [u8], &'a Object)> {
    let (mut found, mut todo, mut seen) = (vec![], vec![root], HashSet::new());
    while let Some(node) = todo.pop() {
        if let Object::Reference(id) = node
            && !seen.insert(*id)
        {
            continue;
        }
        let Ok(dict) = resolve(doc, node).as_dict() else { continue };
        for pair in get_array(doc, dict, b"Names").as_chunks::<2>().0 {
            if let Object::String(name, _) = resolve(doc, &pair[0]) {
                found.push((name.as_slice(), &pair[1]));
            }
        }
        todo.extend(get_array(doc, dict, b"Kids").iter().rev().filter(|k| k.as_reference().is_ok()));
    }
    found
}
