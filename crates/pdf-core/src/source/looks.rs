//! Form fields that hold text, but don't show it. Programs that fill in forms often leave that to the one that shows
//! them.

mod write;

use crate::{
    fonts::{embed::Embedded, installed::FaceId},
    letters::is_simple,
    objects::{NewObjects, get, get_area, get_array, get_dict, inherited, is_name, resolve, text_bytes},
};
use hayro::vello_cpu::kurbo::Rect;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, decode_text_string};
use std::collections::{BTreeMap, HashSet, btree_map::Entry};
use write::{codes, marked};

/// Gives a look to fields with text that isn't drawn. Returns whether there were any.
pub fn complete(doc: &mut Document) -> bool {
    let form = doc.catalog().ok().and_then(|catalog| get_dict(doc, catalog, b"AcroForm"));
    let remark = form.and_then(|form| get(doc, form, b"NeedAppearances")?.as_bool().ok());
    let is_outdated = remark == Some(true);
    let mut new = New { objects: NewObjects::after(doc.max_id), fonts: BTreeMap::new() };
    let (mut looks, mut seen, mut is_complete) = (vec![], HashSet::new(), true);
    let pages = doc.page_iter().filter_map(|page| doc.get_dictionary(page).ok());
    for entry in pages.flat_map(|page| get_array(doc, page, b"Annots")) {
        let (Ok(id), Ok(note)) = (entry.as_reference(), resolve(doc, entry).as_dict()) else { continue };
        if !is_name(doc, note, b"Subtype", b"Widget") || !seen.insert(id) {
            continue;
        }
        let field = Field { doc, form, note };
        match field.missing(is_outdated) {
            Missing::Nothing => {}
            Missing::Unknown => is_complete = false,
            Missing::Text(text, old) => {
                let mut all = get_dict(doc, note, b"AP").cloned().unwrap_or_default();
                let look = field.draw(&text, old, &mut new);
                all.set("N", new.objects.add(look));
                looks.push((id, all));
            }
        }
    }

    let any = !looks.is_empty();
    let New { objects: mut new, fonts } = new;
    fonts.into_values().for_each(|(id, font)| font.finish(id, &mut new));
    doc.max_id = new.objects.keys().map(|id| id.0).fold(doc.max_id, u32::max);
    doc.objects.extend(new.objects);
    for (id, all) in looks {
        if let Ok(note) = doc.get_dictionary_mut(id) {
            note.set("AP", all);
        }
    }
    if is_outdated && is_complete {
        // Other programs would draw them all again, each in its own way.
        let id = doc.catalog().ok().and_then(|catalog| catalog.get(b"AcroForm").ok()?.as_reference().ok());
        let form = match id {
            Some(id) => doc.get_dictionary_mut(id).ok(),
            None => doc.catalog_mut().ok().and_then(|catalog| catalog.get_mut(b"AcroForm").ok()?.as_dict_mut().ok()),
        };
        form.map(|form| form.remove(b"NeedAppearances"));
    }
    any
}

/// What gets added to the file.
struct New {
    objects: NewObjects,
    fonts: BTreeMap<FaceId, (ObjectId, Embedded)>,
}

impl New {
    /// One of this Mac's fonts, inside the file.
    fn font(&mut self, face: FaceId) -> Option<&mut (ObjectId, Embedded)> {
        match self.fonts.entry(face) {
            Entry::Occupied(known) => Some(known.into_mut()),
            Entry::Vacant(free) => Some(free.insert((self.objects.reserve(), Embedded::new(face)?))),
        }
    }
}

enum Missing<'a> {
    Nothing,
    /// This can't draw it, but others may.
    Unknown,
    /// This text. The drawing that the field has now can be used for the rest.
    Text(Text, Option<&'a Stream>),
}

struct Text {
    lines: Vec<String>,
    kind: Kind,
}

enum Kind {
    Line,
    /// One character in each of so many cells.
    Cells(usize),
    /// Lines that are too long continue below.
    Lines,
    /// Everything that can be chosen, and what is.
    List(Vec<usize>),
}

fn has_room(area: Rect) -> bool {
    area.width() > 2.0 && area.height() > 2.0
}

struct Field<'a> {
    doc: &'a Document,
    form: Option<&'a Dictionary>,
    note: &'a Dictionary,
}

impl<'a> Field<'a> {
    /// What the field says, or what it's part of, or else the form.
    fn get(&self, key: &[u8]) -> Option<&'a Object> {
        let own = inherited(self.doc, self.note, key).map(|value| resolve(self.doc, value));
        own.or_else(|| get(self.doc, self.form?, key))
    }

    fn whole(&self, key: &[u8]) -> i64 {
        self.get(key).and_then(|n| n.as_i64().ok()).unwrap_or(0)
    }

    fn has_flag(&self, position: u32) -> bool {
        self.whole(b"Ff") >> (position - 1) & 1 == 1
    }

    fn missing(&self, is_outdated: bool) -> Missing<'a> {
        let is_barcode = self.note.has(b"PMD");
        if is_barcode || !get_area(self.doc, self.note, b"Rect").is_some_and(has_room) {
            return Missing::Nothing;
        }
        let old = get_dict(self.doc, self.note, b"AP").and_then(|all| get(self.doc, all, b"N"));
        let text = match self.get(b"FT").and_then(|kind| kind.as_name().ok()) {
            Some(b"Tx") => self.text(),
            Some(b"Ch") => self.choices(),
            Some(b"Btn") if old.is_none() => None,
            _ => return Missing::Nothing,
        };
        let Some(text) = text else { return Missing::Unknown };
        let letters = || text.lines.iter().flat_map(|line| line.chars()).filter(|c| !c.is_whitespace());
        let is_empty = letters().next().is_none();
        let old = match old {
            None if is_empty && !self.has_frame() => return Missing::Nothing,
            None => None,
            Some(old) => {
                let old = old.as_stream().ok();
                let Some(drawn) = old.and_then(|old| old.get_plain_content().ok()) else { return Missing::Unknown };
                let Some(codes) = codes(&drawn) else { return Missing::Unknown };
                // Fonts with many letters have two bytes for each.
                let all = text.lines.iter().map(|line| line.chars().count()).sum();
                let is_wide = codes.contains(&0) && (letters().count()..=all).contains(&(codes.len() / 2));
                let is_same = codes.iter().map(|&code| char::from(code)).filter(|c| !c.is_whitespace()).eq(letters());
                // "5" can be drawn as "$5.00". A script says so.
                let has_script = get_dict(self.doc, self.note, b"AA").is_some_and(|scripts| scripts.has(b"F"));
                if is_same || !codes.is_empty() && (!is_outdated || is_wide || has_script) {
                    return Missing::Nothing;
                }
                // Other text can only be replaced if it's marked. Then the rest of the drawing stays.
                let has_area = |old: &&Stream| get_area(self.doc, &old.dict, b"BBox").is_some_and(has_room);
                old.filter(|_| codes.is_empty() || marked(&drawn).is_some()).filter(has_area)
            }
        };
        if letters().all(is_simple) { Missing::Text(text, old) } else { Missing::Unknown }
    }

    /// A text as people read it. `None` if nobody could.
    fn read(&self, value: &Object) -> Option<String> {
        let bytes = text_bytes(resolve(self.doc, value))?;
        let text = decode_text_string(&Object::String(bytes, StringFormat::Literal)).ok()?;
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ");
        Some(text.chars().filter(|&c| c == '\n' || !c.is_control()).collect())
    }

    fn text(&self) -> Option<Text> {
        let mut value = self.get(b"V").map_or(Some(String::new()), |value| self.read(value))?;
        let (has_lines, is_password, has_cells) = (self.has_flag(13), self.has_flag(14), self.has_flag(25));
        if is_password {
            value = "*".repeat(value.chars().count());
        }
        if has_lines {
            return Some(Text { lines: value.split('\n').map(str::to_owned).collect(), kind: Kind::Lines });
        }
        let cells = usize::try_from(self.whole(b"MaxLen")).ok().filter(|&cells| has_cells && cells > 0);
        Some(Text { lines: vec![value.replace('\n', " ")], kind: cells.map_or(Kind::Line, Kind::Cells) })
    }

    fn choices(&self) -> Option<Text> {
        // Each choice has a name, and often a second one for programs in front of it.
        let names = |option: &Object| match resolve(self.doc, option) {
            Object::Array(names) => Some((self.read(names.first()?)?, self.read(names.get(1)?)?)),
            name => self.read(name).map(|name| (name.clone(), name)),
        };
        let options = self.get(b"Opt").and_then(|options| options.as_array().ok());
        let options: Vec<(String, String)> = options.into_iter().flatten().filter_map(names).collect();
        let chosen: Vec<String> = match self.get(b"V") {
            Some(Object::Array(all)) => all.iter().map(|value| self.read(value)).collect::<Option<_>>()?,
            Some(value) => vec![self.read(value)?],
            None => vec![],
        };
        let is_menu = self.has_flag(18);
        if is_menu || options.is_empty() {
            let name = |value: String| options.iter().find(|o| o.0 == value).map_or(value, |o| o.1.clone());
            return Some(Text { lines: chosen.into_iter().take(1).map(name).collect(), kind: Kind::Line });
        }
        // Someone may have scrolled it.
        let first = usize::try_from(self.whole(b"TI")).unwrap_or(0).min(options.len() - 1);
        let is_chosen = |option: &(String, String)| chosen.iter().any(|value| *value == option.0 || *value == option.1);
        let kind = Kind::List((0..options.len() - first).filter(|i| is_chosen(&options[first + i])).collect());
        Some(Text { lines: options.into_iter().skip(first).map(|option| option.1).collect(), kind })
    }
}
