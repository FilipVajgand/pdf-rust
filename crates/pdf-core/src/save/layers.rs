//! Layers that can be shown and hidden.

use super::copy::{Copier, Scope};
use crate::objects::{get_array, get_dict, is_name};
use lopdf::{Dictionary, Object, dictionary};

/// All files' layers with their settings, so that what was hidden stays hidden.
pub fn write(copier: &mut Copier) -> Option<Object> {
    const LISTS: [&[u8]; 5] = [b"OFF", b"Order", b"AS", b"RBGroups", b"Locked"];
    let (mut all, mut lists) = (vec![], [const { Vec::<Object>::new() }; 5]);
    for source in 0..copier.sources.len() {
        let doc = copier.sources[source].doc;
        let Some(layers) = doc.catalog().ok().and_then(|c| get_dict(doc, c, b"OCProperties")) else { continue };
        let groups = get_array(doc, layers, b"OCGs");
        let mut copy = |items: &[Object]| -> Vec<Object> {
            items.iter().map(|o| copier.copy(Scope::Shared(source), o)).filter(|o| !o.is_null()).collect()
        };
        all.extend(copy(groups));
        let Some(settings) = get_dict(doc, layers, b"D") else { continue };
        for (key, list) in LISTS.into_iter().zip(&mut lists) {
            if key == b"OFF" && is_name(doc, settings, b"BaseState", b"OFF") {
                // Everything is hidden except what's listed. Written the other way round here,
                // because another file's layers may be shown unless listed.
                let shown = get_array(doc, settings, b"ON");
                let hidden: Vec<Object> = groups.iter().filter(|g| !shown.contains(g)).cloned().collect();
                list.extend(copy(&hidden));
            } else {
                list.extend(copy(get_array(doc, settings, key)));
            }
        }
    }
    if all.is_empty() {
        return None;
    }
    let mut settings = Dictionary::new();
    for (key, list) in LISTS.into_iter().zip(lists) {
        if !list.is_empty() {
            settings.set(key, list);
        }
    }
    Some(dictionary! { "OCGs" => all, "D" => settings }.into())
}
