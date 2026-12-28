//! What becomes of the page's notes and form fields when its text changes.

use super::{Changes, write::number};
use crate::{
    Letter,
    blocks::is_blank,
    letters::around,
    objects::{get, get_array, is_name, resolve},
};
use hayro::vello_cpu::kurbo::{Point, Rect};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat, decode_text_string};
use std::collections::{BTreeMap, HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The page's notes as they are now.
pub struct Notes {
    pub list: Vec<Object>,
    /// Those that aren't the same as before, by the number of the one that each of them replaces.
    pub changed: BTreeMap<ObjectId, Object>,
}

/// A note as it's in the file: its entry in the page's list, and what that stands for.
type Listed<'a> = (&'a Object, &'a Dictionary);

impl Changes<'_> {
    /// Leaves out those that are part of the page now, and puts links in their new places.
    pub fn notes(&self, page: &Dictionary, flat: &BTreeMap<usize, Vec<u8>>) -> Notes {
        let doc = &self.source.doc;
        let all = get_array(doc, page, b"Annots").iter();
        let all: Vec<Listed<'_>> = all.filter_map(|note| Some((note, resolve(doc, note).as_dict().ok()?))).collect();
        let areas: HashMap<usize, &Vec<Option<[Point; 4]>>> =
            self.moved.iter().map(|(&note, areas)| (self.t.notes[note].index, areas)).collect();
        let belongs_to = belongs_to(doc, &all);

        let is_gone = |note: &usize| {
            flat.contains_key(note) || areas.get(note).is_some_and(|areas| areas.iter().all(Option::is_none))
        };
        let gone = with_answers((0..all.len()).filter(is_gone).collect(), &belongs_to);
        let outdated = with_answers(self.above_changes(&all), &belongs_to);
        let old_words = if outdated.is_empty() { HashSet::new() } else { self.old_words() };

        let mut now = Notes { list: vec![], changed: BTreeMap::new() };
        for (index, (entry, note)) in all.into_iter().enumerate() {
            if gone.contains(&index) {
                continue;
            }
            let is_outdated = outdated.contains(&index) && mentions(doc, note, &old_words);
            let mut new: Vec<Dictionary> = match areas.get(&index) {
                Some(areas) => {
                    let areas = areas.iter().flatten().enumerate();
                    areas.map(|(i, area)| in_place(note, area, i == 0)).collect()
                }
                None if is_outdated => vec![note.clone()],
                None => {
                    now.list.push(entry.clone());
                    continue;
                }
            };
            for (i, mut note) in new.drain(..).enumerate() {
                if is_outdated {
                    note.remove(b"Contents");
                    note.remove(b"RC");
                }
                // The first one keeps the number, so that others still find it.
                match entry.as_reference().ok().filter(|_| i == 0) {
                    Some(id) => {
                        now.changed.insert(id, note.into());
                        now.list.push(id.into());
                    }
                    None => now.list.push(note.into()),
                }
            }
        }
        now
    }

    /// The notes with a comment that some of the changed letters were below.
    fn above_changes(&self, all: &[Listed<'_>]) -> HashSet<usize> {
        let changed = self.removed.iter().map(|&id| &self.t.letters[id]).filter(|letter| !is_blank(letter));
        let changed: Vec<Point> = changed.map(Letter::middle).collect();
        let is_above = |(index, (_, note)): (usize, &Listed<'_>)| {
            let has_comment = note.has(b"Contents") || note.has(b"RC");
            let areas = || match self.t.notes.iter().find(|n| n.index == index) {
                Some(known) => known.areas.iter().map(|area| around(area)).collect(),
                None => Vec::from_iter(area(&self.source.doc, note)),
            };
            let is_above = has_comment && areas().iter().any(|area| changed.iter().any(|&at| area.contains(at)));
            is_above.then_some(index)
        };
        all.iter().enumerate().filter_map(is_above).collect()
    }

    /// The words that were replaced or removed.
    fn old_words(&self) -> HashSet<String> {
        let mut old = HashSet::new();
        for b in &self.texts {
            let Some(from) = &b.from else { continue };
            let lines = from.lines.iter().map(|line| self.t.read(&from.letters[line.letters.clone()]));
            let was = words(&lines.collect::<Vec<_>>().join("\n"));
            let now = words(&b.text());
            old.extend(was.into_iter().filter(|word| !now.contains(word)));
        }
        old
    }
}

/// For each note, the one it can't do without: that whose text it shows in a window, or that it answers.
fn belongs_to(doc: &Document, all: &[Listed<'_>]) -> Vec<Option<usize>> {
    let ids = all.iter().enumerate().filter_map(|(i, note)| Some((note.0.as_reference().ok()?, i)));
    let ids: HashMap<ObjectId, usize> = ids.collect();
    let find = |note: &Dictionary, key: &[u8]| ids.get(&note.get(key).ok()?.as_reference().ok()?).copied();
    let mut found: Vec<Option<usize>> = all
        .iter()
        .map(|(_, note)| {
            if is_name(doc, note, b"Subtype", b"Popup") {
                find(note, b"Parent")
            } else {
                // Those in one group are only moved together.
                find(note, b"IRT").filter(|_| !is_name(doc, note, b"RT", b"Group"))
            }
        })
        .collect();
    for (i, (_, note)) in all.iter().enumerate() {
        if let Some(window) = find(note, b"Popup") {
            found[window].get_or_insert(i);
        }
    }
    found
}

/// Adds everything that belongs to some notes, and what belongs to that, and so on.
fn with_answers(mut notes: HashSet<usize>, belongs_to: &[Option<usize>]) -> HashSet<usize> {
    let mut answers: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, to) in belongs_to.iter().enumerate().filter_map(|(i, to)| Some((i, (*to)?))) {
        answers.entry(to).or_default().push(i);
    }
    let mut next: Vec<usize> = notes.iter().copied().collect();
    while let Some(note) = next.pop() {
        next.extend(answers.get(&note).into_iter().flatten().filter(|&&answer| notes.insert(answer)));
    }
    notes
}

fn area(doc: &Document, note: &Dictionary) -> Option<Rect> {
    let numbers = get_array(doc, note, b"Rect").iter().map(|n| Some(resolve(doc, n).as_float().ok()? as f64));
    let &[x0, y0, x1, y1] = &numbers.collect::<Option<Vec<f64>>>()?[..] else { return None };
    Some(Rect::from_points((x0, y0), (x1, y1)))
}

/// Whether a note's comment has any of these words.
fn mentions(doc: &Document, note: &Dictionary, old: &HashSet<String>) -> bool {
    let says = |key: &[u8]| {
        let raw = match get(doc, note, key)? {
            Object::String(raw, _) => raw.clone(),
            Object::Stream(s) => s.decompressed_content().unwrap_or_else(|_| s.content.clone()),
            _ => return None,
        };
        // Some programs don't say how they've stored it, and it isn't what it should be then.
        let plain = String::from_utf8_lossy(&raw).into_owned();
        Some(decode_text_string(&Object::String(raw, StringFormat::Literal)).unwrap_or_default() + "\n" + &plain)
    };
    [&b"Contents"[..], b"RC"].into_iter().filter_map(says).any(|text| !words(&text).is_disjoint(old))
}

/// The words of a text, in the same form however they're written. Those that a hyphen splits at the end of a line
/// count as a whole and in parts.
fn words(text: &str) -> HashSet<String> {
    let text: String = text.replace("\r\n", "\n").replace('\r', "\n").nfkc().flat_map(char::to_lowercase).collect();
    let whole = text.replace("-\n", "").replace("\u{2010}\n", "");
    [&text, &whole].into_iter().flat_map(|text| text.unicode_words()).map(str::to_owned).collect()
}

/// A copy of a note that covers another area.
fn in_place(note: &Dictionary, area: &[Point; 4], is_first: bool) -> Dictionary {
    let mut new = note.clone();
    let r = around(area);
    new.set("Rect", [r.x0, r.y0, r.x1, r.y1].map(number).to_vec());
    let is_corner = |p: &Point| (p.x == r.x0 || p.x == r.x1) && (p.y == r.y0 || p.y == r.y1);
    if note.has(b"QuadPoints") || !area.iter().all(is_corner) {
        new.set("QuadPoints", area.iter().flat_map(|p| [number(p.x), number(p.y)]).collect::<Vec<_>>());
    }
    if !is_first {
        // These may only be on one note.
        new.remove(b"NM");
        new.remove(b"Popup");
    }
    new
}
