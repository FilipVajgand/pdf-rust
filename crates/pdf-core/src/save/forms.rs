//! Form fields.

use super::copy::{Copier, Scope, is_signed};
use crate::objects::{get, get_array, get_dict, is_name, resolve};
use lopdf::{Dictionary, Object, ObjectId, decode_text_string, dictionary};
use std::collections::HashMap;

/// Marks the fields that are on pages in the document, before anything is copied.
pub fn choose(copier: &mut Copier) {
    for page in 0..copier.pages.len() {
        let scope = copier.pages[page].scope;
        let doc = copier.sources[scope.source()].doc;
        let Some(dict) = copier.original_page(page) else { continue };
        for annotation in get_array(doc, dict, b"Annots") {
            let (Ok(id), Ok(widget)) = (annotation.as_reference(), resolve(doc, annotation).as_dict()) else {
                continue;
            };
            if !is_name(doc, widget, b"Subtype", b"Widget") || is_signed(doc, widget) {
                continue;
            }
            // Mark the field and everything above it. Stop where another field already did.
            let mut next = Some(id);
            while let Some(id) = next.filter(|&id| copier.fields.insert((scope, id))) {
                next = parent(doc, id);
            }
        }
    }
}

fn parent(doc: &lopdf::Document, field: ObjectId) -> Option<ObjectId> {
    doc.get_dictionary(field).ok()?.get(b"Parent").ok()?.as_reference().ok()
}

/// The top-level fields of one repeat of a file that are still in use.
fn roots(copier: &Copier, scope: Scope) -> Vec<ObjectId> {
    let doc = copier.sources[scope.source()].doc;
    let Some(form) = doc.catalog().ok().and_then(|c| get_dict(doc, c, b"AcroForm")) else { return vec![] };
    let listed = get_array(doc, form, b"Fields").iter().filter_map(|f| f.as_reference().ok());
    listed.filter(|&f| copier.fields.contains(&(scope, f))).collect()
}

/// One form for all files. Where two files name a default font alike, the first one counts; every
/// field also carries its own picture, so this only matters when somebody types into it.
pub fn write(copier: &mut Copier) -> Option<Object> {
    let (mut form, mut fields, mut order) = (Dictionary::new(), vec![], vec![]);
    let (mut defaults, mut redraw) = (Dictionary::new(), false);
    for scope in copier.repeats() {
        let new: Vec<Object> =
            roots(copier, scope).iter().filter_map(|&f| copier.reference(scope, f)).map(Into::into).collect();
        if new.is_empty() {
            continue;
        }
        fields.extend(new);
        let doc = copier.sources[scope.source()].doc;
        let Some(old) = doc.catalog().ok().and_then(|c| get_dict(doc, c, b"AcroForm")) else { continue };
        for field in get_array(doc, old, b"CO").iter().filter_map(|f| f.as_reference().ok()) {
            if copier.fields.contains(&(scope, field)) {
                order.extend(copier.reference(scope, field).map(Object::from));
            }
        }
        redraw |= get(doc, old, b"NeedAppearances").is_some_and(|n| n.as_bool().unwrap_or(false));
        for key in [&b"DA"[..], b"Q"] {
            if let (false, Some(value)) = (form.has(key), get(doc, old, key)) {
                form.set(key, value.clone());
            }
        }
        for (kind, items) in get_dict(doc, old, b"DR").into_iter().flat_map(Dictionary::iter) {
            let Ok(items) = resolve(doc, items).as_dict() else { continue };
            if !defaults.has(kind) {
                defaults.set(kind.clone(), Dictionary::new());
            }
            for (name, item) in items.iter() {
                let item = copier.copy(Scope::Shared(scope.source()), item);
                if let Ok(merged) = defaults.get_mut(kind).and_then(Object::as_dict_mut)
                    && !merged.has(name)
                {
                    merged.set(name.clone(), item);
                }
            }
        }
    }
    if fields.is_empty() {
        return None;
    }
    form.extend(&dictionary! { "Fields" => fields, "DR" => defaults });
    if !order.is_empty() {
        form.set("CO", order);
    }
    if redraw {
        form.set("NeedAppearances", true);
    }
    Some(form.into())
}

/// Two fields with the same name would show the same value, so later files' fields get a number.
pub fn rename_clashes(copier: &mut Copier) {
    let mut taken = HashMap::new();
    for scope in copier.repeats() {
        for field in roots(copier, scope) {
            let Some(new) = copier.copied(scope, field) else { continue };
            let Ok(field) = copier.out.get_dictionary_mut(new) else { continue };
            let Ok(Object::String(bytes, format)) = field.get(b"T").cloned() else { continue };
            let wide = bytes.starts_with(b"\xFE\xFF");
            let (mut name, mut n) = (Object::String(bytes.clone(), format), 1);
            // The same name twice within one file is one field, and stays that way.
            while *taken.entry(decode_text_string(&name).unwrap_or_default()).or_insert(scope) != scope {
                n += 1;
                let ending = format!("_{n}").bytes().flat_map(|b| if wide { vec![0, b] } else { vec![b] }).collect();
                name = Object::String([bytes.clone(), ending].concat(), format);
            }
            field.set("T", name);
        }
    }
}
