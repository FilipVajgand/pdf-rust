//! Changes text on test pages and checks what became of them.

use super::PdfBuilder;
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Bitmap, Document, Edit, FontUse, MarkKind, PageFonts, PageId, PageText, ShapeKind, Source, Style, TextBox, draw,
    kurbo::{Affine, Point, Rect},
    layout, to_bytes,
};
use std::{path::Path, sync::Arc};

pub const SCALE: f64 = 2.0;

pub fn sample(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name)).unwrap()
}

/// A document, its first page, and the fonts to change it with.
pub struct Open {
    pub d: Document,
    pub ids: Vec<PageId>,
    pub f: PageFonts,
}

pub fn open(bytes: Vec<u8>) -> Open {
    let source = Source::from_bytes("test.pdf", bytes, None).unwrap();
    let mut d = Document::default();
    let ids = d.insert(0, &source);
    Open { d, ids, f: PageFonts::new(&source, 0) }
}

impl Open {
    pub fn boxed(&self, start: &str) -> TextBox {
        let boxes = self.f.text().blocks().into_iter().map(|b| TextBox::from_block(self.f.text(), &b));
        let all: Vec<TextBox> = boxes.collect();
        let texts: Vec<String> = all.iter().map(TextBox::text).collect();
        all.into_iter().find(|b| b.text().starts_with(start)).unwrap_or_else(|| panic!("{start:?} isn't in {texts:?}"))
    }

    pub fn put(&self, b: &TextBox) -> Document {
        self.put_all(&[b])
    }

    pub fn put_all(&self, boxes: &[&TextBox]) -> Document {
        let mut d = self.d.clone();
        for &b in boxes {
            d.set_edit(self.ids[0], None, Some(Edit::Text(b.clone())));
        }
        d
    }
}

/// Replaces the first `old` with `new`, as if someone typed it.
pub fn change(f: &PageFonts, b: &mut TextBox, old: &str, new: &str) {
    let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
    let start = text[..text.find(old).unwrap_or_else(|| panic!("no {old:?} in {text:?}"))].chars().count();
    f.type_in(b, start..start + old.chars().count(), new, None);
}

/// Some words on a page: where they start, where they end, and their baseline.
pub type Place = (f64, f64, f64);

pub fn find(t: &PageText, words: &str) -> Place {
    for b in t.blocks().iter().map(|block| TextBox::from_block(t, block)) {
        let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
        if let Some(start) = text.find(words) {
            let start = text[..start].chars().count();
            let [first, last] = [start, start + words.chars().count() - 1].map(|i| b.chars[i].was.unwrap());
            let baseline = b.from.as_ref().unwrap().lines[first.line].baseline;
            let [a, b] = [first.x, last.x + last.width].map(|x| b.frame * Point::new(x, baseline));
            return (a.x, b.x, a.y);
        }
    }
    panic!("{words:?} isn't on the page");
}

/// A letter as a person sees it: what it says and where it is.
pub type Seen = (String, Point);

pub fn seen(t: &PageText) -> Vec<Seen> {
    let ink = t.letters.iter().filter(|l| l.visible && !l.text.trim().is_empty());
    ink.map(|l| (l.text.clone(), l.origin())).collect()
}

/// Where the letters of a box should be on the page.
pub fn expected(b: &TextBox, f: &PageFonts) -> Vec<Seen> {
    let mut all = vec![];
    for line in layout(b, f).lines {
        for (i, at) in line.chars.clone().zip(&line.at) {
            let (c, style) = (&b.chars[i], &b.styles[b.chars[i].style]);
            // The second half of a joined letter is part of the first.
            let was = b.original(i);
            let half = was.is_some_and(|w| w.part > 0);
            let letter = was.and_then(|w| w.letter).map(|id| &f.text().letters[id]);
            if at.shown && !c.text.trim().is_empty() && !half {
                let place = b.frame * Point::new(at.x, line.baseline - style.rise);
                let place = letter.filter(|_| at.kept).map_or(place, |l| l.origin());
                all.push((letter.map_or(&c.text, |l| &l.text).clone(), place));
            }
        }
    }
    all
}

/// Checks that a page has exactly these letters.
pub fn compare(mut found: Vec<Seen>, mut wanted: Vec<Seen>) -> Result<(), String> {
    let order = |a: &Seen, b: &Seen| (a.1.x + a.1.y * 1e3).total_cmp(&(b.1.x + b.1.y * 1e3));
    found.sort_by(order);
    wanted.sort_by(order);
    for (text, at) in &wanted {
        let near = found.partition_point(|f| f.1.x + f.1.y * 1e3 < at.x + at.y * 1e3 - 50.0);
        // Marks above and below a letter may be letters of their own.
        let here = |f: &&Seen| (f.1 - *at).hypot() < 0.02 && !f.0.is_empty() && text.starts_with(&f.0);
        if !found[near..].iter().take(400).any(|f| here(&f)) {
            let close: Vec<&Seen> = found.iter().filter(|f| (f.1 - *at).hypot() < 6.0).take(5).collect();
            return Err(format!("{text:?} should be at {at:.3?}, but there's {close:?}"));
        }
    }
    let count = |all: &[Seen]| all.iter().map(|l| l.0.chars().count()).sum::<usize>();
    if count(&found) != count(&wanted) {
        return Err(format!("{} characters instead of {}", count(&found), count(&wanted)));
    }
    Ok(())
}

/// The box on the page, upright, with room for what sticks out of it.
pub fn area(b: &TextBox, f: &PageFonts) -> Rect {
    // TeX's large brackets hang far below their line.
    let is_large = |s: &Style| matches!(s.font, FontUse::Pdf(i) if f.text().fonts[i].name.starts_with("CMEX"));
    let more = b.usual_size * if b.styles.iter().any(is_large) { 3.0 } else { 0.35 };
    let bounds = layout(b, f).bounds.inflate(more, more);
    b.frame.transform_rect_bbox(bounds)
}

/// Compares two pictures of a page outside of some areas.
pub fn same_outside(before: &Bitmap, after: &Bitmap, page: &pdf_core::Page, areas: &[Rect]) -> Result<(), String> {
    let areas: Vec<Rect> = areas.iter().map(|a| page.to_view().transform_rect_bbox(*a)).collect();
    let wide = before.width as usize;
    for (i, (a, b)) in before.bgra.chunks(4).zip(after.bgra.chunks(4)).enumerate() {
        if a != b {
            let at = Point::new(((i % wide) as f64 + 0.5) / SCALE, ((i / wide) as f64 + 0.5) / SCALE);
            if !areas.iter().any(|r| r.inflate(1.0, 1.0).contains(at)) {
                return Err(format!("the picture changed at {at:.1?}: {a:?} -> {b:?}, outside of {areas:.1?}"));
            }
        }
    }
    Ok(())
}

/// Everything a changed box must do: its letters are where they belong, all others are where they
/// were, and the picture is the same outside of the old and new box, on screen and in the file.
pub fn check(o: &Open, before: &TextBox, b: &TextBox) -> Result<Arc<Source>, String> {
    check_all(o, &[(before, b)])
}

/// The same for several boxes of one page, each as it was and as it is now.
pub fn check_all(o: &Open, changed: &[(&TextBox, &TextBox)]) -> Result<Arc<Source>, String> {
    let boxes: Vec<&TextBox> = changed.iter().map(|c| c.1).collect();
    let d = o.put_all(&boxes);
    let bytes = to_bytes(&d).map_err(|e| e.to_string())?;
    let saved = Source::from_bytes("saved.pdf", bytes, None).map_err(|e| e.to_string())?;
    let t = o.f.text();
    let origins: Vec<_> = boxes.iter().map(|b| b.from.as_ref().unwrap()).collect();
    let mine: std::collections::HashSet<usize> =
        origins.iter().flat_map(|from| from.letters.iter().copied().chain(from.copies.iter().map(|c| c.1))).collect();
    let others = t.letters.iter().enumerate().filter(|(i, l)| !mine.contains(i) && l.visible);
    let mut wanted: Vec<Seen> =
        others.filter(|(_, l)| !l.text.trim().is_empty()).map(|(_, l)| (l.text.clone(), l.origin())).collect();
    wanted.extend(boxes.iter().flat_map(|b| expected(b, &o.f)));
    // Text can also be pushed off the page.
    let page = t.area.inset(-0.01);
    wanted.retain(|w| page.contains(w.1));
    let copies = saved.page_text(0);
    if copies.letters.iter().any(|l| l.text.is_empty()) || origins.iter().any(|from| !from.copies.is_empty()) {
        // Letters nobody can read, or drawn twice, are only checked in the picture.
    } else {
        let mut found = seen(&copies);
        found.retain(|f| page.contains(f.1));
        // Where a marked box was moved onto other text, its marker is above that.
        let is_moved = |b: &&&TextBox| {
            b.from.as_ref().is_some_and(|f| b.frame != f.frame && f.marks.iter().any(|m| m.kind == MarkKind::Area))
        };
        if let Some(least) = boxes.iter().filter(is_moved).map(|b| 0.5 * b.usual_size).reduce(f64::min) {
            let marker = |s: &&pdf_core::Shape| s.kind == ShapeKind::Fill && s.bounds().height() > least;
            let areas: Vec<Rect> = copies.shapes.iter().filter(marker).map(|s| s.bounds()).collect();
            wanted
                .retain(|w| found.iter().any(|f| (f.1 - w.1).hypot() < 0.02) || !areas.iter().any(|a| a.contains(w.1)));
        }
        compare(found, wanted)?;
    }
    boxes.iter().try_for_each(|b| check_marks(o, b, &copies))?;
    let picture = |d: &Document| draw(&d.pages[0], SCALE as f32, None).map_err(|e| e.to_string());
    let (old, new) = (picture(&o.d)?, picture(&d)?);
    let areas: Vec<Rect> = changed.iter().flat_map(|(before, b)| [area(before, &o.f), area(b, &o.f)]).collect();
    same_outside(&old, &new, &d.pages[0], &areas)?;
    let mut reopened = Document::default();
    reopened.insert(0, &saved);
    if picture(&reopened)?.bgra != new.bgra {
        return Err("the saved file looks different from the screen".into());
    }
    Ok(saved)
}

/// Checks that underlines, marker and links are where their letters are now.
pub fn check_marks(o: &Open, b: &TextBox, saved: &PageText) -> Result<(), String> {
    let marks = &b.from.as_ref().unwrap().marks;
    let to_box = b.frame.inverse();
    let place = |corners: &[Point; 4]| around(corners, to_box);
    for line in layout(b, &o.f).lines {
        let shown: Vec<_> = line.chars.clone().zip(&line.at).filter(|(_, at)| at.shown).collect();
        for (id, mark) in marks.iter().enumerate().filter(|(_, mark)| !leads_inside(o, mark.kind)) {
            let mine = |i: usize| b.styles[b.chars[i].style].marks.contains(&id);
            for run in shown.chunk_by(|x, y| mine(x.0) == mine(y.0)).filter(|run| mine(run[0].0)) {
                let mut ink = run.iter().filter(|(i, _)| b.chars[*i].text != " ");
                let Some(first) = ink.next() else { continue };
                let last = ink.next_back().unwrap_or(first);
                let size = b.styles[b.chars[first.0].style].size;
                let band = Rect::new(f64::MIN, line.baseline - 1.5 * size, f64::MAX, line.baseline + 0.7 * size);
                let mut areas: Vec<Rect> = match mark.kind {
                    MarkKind::Note(_) => saved.notes.iter().flat_map(|n| &n.areas).map(place).collect(),
                    _ => saved.shapes.iter().map(|s| place(&s.corners)).collect(),
                };
                areas.retain(|r| r.y0 < band.y1 && r.y1 > band.y0);
                if mark.kind != MarkKind::Area {
                    areas.retain(|r| r.height() < 2.5 * size);
                }
                areas.sort_by(|a, b| a.x0.total_cmp(&b.x0));
                // Lines may leave out the letters that cross them.
                let gap = if mark.kind == MarkKind::Line { 1.5 } else { 0.05 } * size;
                let (from, to) = (first.1.x + 0.35 * size, last.1.x + last.1.width - 0.35 * size);
                let (mut covered, mut started) = (from, false);
                for r in &areas {
                    if r.x0 <= covered + if started { gap } else { gap.min(0.5 * size) } && r.x1 >= covered {
                        (covered, started) = (covered.max(r.x1), true);
                    }
                }
                if from < to && covered < to - gap.min(0.5 * size) {
                    let text = b.text_of(first.0..last.0 + 1);
                    return Err(format!(
                        "{:?} is only below {:.1} of {text:?} ({from:.1}..{to:.1})",
                        mark.kind,
                        covered - from
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Links to other pages are left out if those pages are.
fn leads_inside(o: &Open, kind: MarkKind) -> bool {
    let (MarkKind::Note(note), page) = (kind, &o.d.pages[0]) else { return false };
    let doc = &page.source.doc;
    let get = |dict: &Dictionary, key: &[u8]| dict.get(key).and_then(|o| doc.dereference(o)).map(|o| o.1.clone());
    let dict = doc.get_dictionary(page.source.page_ids[page.index]).unwrap();
    let Ok(Object::Array(notes)) = get(dict, b"Annots") else { return false };
    let mut notes = notes.iter().filter_map(|n| doc.dereference(n).ok()?.1.as_dict().ok());
    let link = notes.nth(o.f.text().notes[note].index).unwrap();
    let action = get(link, b"A").ok().and_then(|a| get(a.as_dict().ok()?, b"S").ok());
    link.has(b"Dest") || action.is_some_and(|s| s.as_name().is_ok_and(|n| n == b"GoTo"))
}

fn around(corners: &[Point; 4], to_box: Affine) -> Rect {
    let first = Rect::from_points(to_box * corners[0], to_box * corners[0]);
    corners.iter().fold(first, |r, p| r.union_pt(to_box * *p))
}

pub fn text_of(source: &Source, page: usize) -> String {
    let t = source.page_text(page);
    t.blocks().iter().map(|b| TextBox::from_block(&t, b).text() + "\n").collect()
}

pub fn helvetica() -> Dictionary {
    dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" }
}

/// A form with two filled-in fields, and a note with text as Preview adds it.
pub fn form() -> Vec<u8> {
    let mut fields = vec![];
    let content = "BT /F1 12 Tf 20 150 Td (Name:) Tj 0 -40 Td (Date:) Tj ET";
    let builder = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
        let look = |doc: &mut lopdf::Document, text: &str| {
            let resources = dictionary! { "Font" => dictionary! { "Helv" => helvetica() } };
            let bounds: Vec<Object> = vec![0.into(), 0.into(), 100.into(), 20.into()];
            let dict = dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds, "Resources" => resources,
            };
            let content = format!("/Tx BMC q BT 0 0 1 rg /Helv 12 Tf 2 5 Td ({text}) Tj ET Q EMC");
            doc.add_object(Stream::new(dict, content.into_bytes()))
        };
        let mut notes: Vec<Object> = vec![];
        for (name, value, y) in [("name", "Jane Doe", 145), ("date", "1 December", 105)] {
            let area: Vec<Object> = vec![70.into(), y.into(), 170.into(), (y + 20).into()];
            let look = look(doc, value);
            let field = doc.add_object(dictionary! {
                "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "F" => 4, "Rect" => area,
                "T" => Object::string_literal(name), "V" => Object::string_literal(value),
                "DA" => Object::string_literal("/Helv 12 Tf 0 0 1 rg"), "AP" => dictionary! { "N" => look },
            });
            fields.push(Object::from(field));
            notes.push(field.into());
        }
        let look = look(doc, "Call me");
        let area: Vec<Object> = vec![200.into(), 40.into(), 400.into(), 80.into()];
        notes.insert(
            1,
            dictionary! {
                "Type" => "Annot", "Subtype" => "FreeText", "F" => 4, "Rect" => area,
                "Contents" => Object::string_literal("Call me"), "AP" => dictionary! { "N" => look },
            }
            .into(),
        );
        page.set("Annots", notes);
    });
    let root = builder.root;
    let (mut doc, _) = builder.finish();
    let resources = dictionary! { "Font" => dictionary! { "Helv" => helvetica() } };
    doc.get_dictionary_mut(root).unwrap().set("AcroForm", dictionary! { "Fields" => fields, "DR" => resources });
    super::bytes(doc)
}

/// The names of a page's form fields and what its notes say, and how many fields the form's own list has.
pub fn fields_and_notes(saved: &Source) -> (Vec<String>, usize) {
    let doc = &saved.doc;
    let page = doc.get_dictionary(saved.page_ids[0]).unwrap();
    let mut names = vec![];
    for note in doc.dereference(page.get(b"Annots").unwrap()).unwrap().1.as_array().unwrap() {
        let note = doc.dereference(note).unwrap().1.as_dict().unwrap();
        let name = note.get(b"T").or(note.get(b"Contents")).unwrap();
        names.push(String::from_utf8_lossy(name.as_str().unwrap()).into_owned());
    }
    let form = doc.dereference(doc.catalog().unwrap().get(b"AcroForm").unwrap()).unwrap().1.as_dict().unwrap();
    (names, form.get(b"Fields").unwrap().as_array().unwrap().len())
}

pub fn page(content: &str) -> Open {
    open(PdfBuilder::new().font("F1", "Helvetica").page(500.0, 200.0, content).build())
}

pub fn visible(saved: &Source, text: &str) -> bool {
    let t = saved.page_text(0);
    t.letters.iter().filter(|l| text.contains(&l.text)).all(|l| l.visible) && text_of(saved, 0).contains(text)
}
