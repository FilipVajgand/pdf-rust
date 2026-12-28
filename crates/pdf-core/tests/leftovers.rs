//! Text that was replaced or removed is gone from the saved file, wherever a copy of it was.

mod common;

use common::{PdfBuilder, bytes, editing::*};
use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat, dictionary};
use pdf_core::{Document, Edit, Source, kurbo::Rect, to_bytes};

fn text(s: &str) -> Object {
    Object::string_literal(s)
}

/// The same in the other way that PDFs have for text.
fn wide(s: &str) -> Object {
    let units = s.encode_utf16().flat_map(u16::to_be_bytes);
    Object::String([0xFE, 0xFF].into_iter().chain(units).collect(), StringFormat::Hexadecimal)
}

fn numbers(r: Rect) -> Vec<Object> {
    [r.x0, r.y0, r.x1, r.y1].map(Object::from).to_vec()
}

fn note(kind: &str, area: Rect, says: &str) -> Dictionary {
    dictionary! { "Type" => "Annot", "Subtype" => kind, "F" => 4, "Rect" => numbers(area), "Contents" => text(says) }
}

/// How a note, field or button looks.
fn look(doc: &mut lopdf::Document, area: Rect, content: &str) -> Dictionary {
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => numbers(area.with_origin((0.0, 0.0))),
        "Resources" => dictionary! { "Font" => dictionary! { "Helv" => helvetica() } },
    };
    dictionary! { "N" => doc.add_object(Stream::new(dict, content.as_bytes().to_vec())) }
}

/// Everything a file says anywhere: its texts, names and instructions.
fn everything(saved: &Source) -> String {
    fn read(object: &Object, all: &mut String) {
        let mut entries = |dict: &Dictionary| {
            for (key, value) in dict.iter() {
                *all += &String::from_utf8_lossy(key);
                read(value, all);
            }
        };
        match object {
            Object::String(raw, _) => {
                *all += &lopdf::decode_text_string(object).unwrap_or_default();
                *all += &String::from_utf8_lossy(raw);
            }
            Object::Name(name) => *all += &String::from_utf8_lossy(name),
            Object::Array(items) => items.iter().for_each(|item| read(item, all)),
            Object::Dictionary(dict) => entries(dict),
            // The saved file has all of these a second time, packed together.
            Object::Stream(stream) if stream.dict.has_type(b"ObjStm") => {}
            Object::Stream(stream) => {
                entries(&stream.dict);
                let content = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
                *all += &String::from_utf8_lossy(&content);
            }
            _ => {}
        }
        all.push('\n');
    }
    let mut all = String::new();
    saved.doc.objects.values().for_each(|object| read(object, &mut all));
    all
}

fn save(d: &Document) -> std::sync::Arc<Source> {
    Source::from_bytes("saved.pdf", to_bytes(d).unwrap(), None).unwrap()
}

/// The notes of a page, each with its number.
fn notes(saved: &Source, page: usize) -> Vec<(ObjectId, Dictionary)> {
    let page = saved.doc.get_dictionary(saved.page_ids[page]).unwrap();
    let Ok(list) = page.get(b"Annots").and_then(|list| saved.doc.dereference(list)) else { return vec![] };
    let read = |note: &Object| {
        let id = note.as_reference().unwrap();
        (id, saved.doc.get_dictionary(id).unwrap().clone())
    };
    list.1.as_array().unwrap().iter().map(read).collect()
}

fn says(saved: &Source, note: &Dictionary) -> String {
    let words = note.get(b"Contents").and_then(|words| saved.doc.dereference(words));
    words.map_or(String::new(), |words| lopdf::decode_text_string(words.1).unwrap())
}

/// A typed comment with a window of its own, two answers, a comment in the same group, and one that has nothing
/// to do with it.
#[test]
fn a_changed_comment_takes_its_answers_along() {
    let content = "BT /F1 12 Tf 20 150 Td (Page) Tj ET";
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
        let area = Rect::new(100.0, 90.0, 300.0, 110.0);
        let [main, window, first, second, group, other, others_window] = [(); 7].map(|()| doc.new_object_id());
        let mut add = |id: ObjectId, mut note: Dictionary, more: Dictionary| {
            note.extend(&more);
            doc.set_object(id, note);
        };
        let icon = Rect::new(320.0, 90.0, 340.0, 110.0);
        add(window, note("Popup", icon, "Secret Jane"), dictionary! { "Parent" => main });
        // The answer to the answer comes first, and nothing says that they have to be in order.
        add(second, note("Text", icon, "Yes, Secret Jane"), dictionary! { "IRT" => first });
        add(first, note("Text", icon, "Is this Secret Jane?"), dictionary! { "IRT" => main, "RT" => "R" });
        add(group, note("Square", icon, "Same group"), dictionary! { "IRT" => main, "RT" => "Group" });
        add(other, note("Text", icon, "Something else"), dictionary! { "Popup" => others_window });
        add(others_window, note("Popup", icon, ""), dictionary! { "Parent" => other });
        let look = look(doc, area, "BT /Helv 12 Tf 2 5 Td (Secret Jane) Tj ET");
        let mut words = note("FreeText", area, "Secret Jane");
        words.extend(&dictionary! { "AP" => look, "Popup" => window });
        doc.set_object(main, words);
        page.set("Annots", [second, window, main, first, group, other, others_window].map(Object::from).to_vec());
    });
    let o = open(page.build());
    let before = o.boxed("Secret");
    let mut b = before.clone();
    change(&o.f, &mut b, "Secret", "Public");
    let saved = check(&o, &before, &b).unwrap();
    assert!(visible(&saved, "Public Jane"));
    let all = everything(&saved);
    assert!(!all.contains("Secret"), "{all}");

    let left = notes(&saved, 0);
    let kinds: Vec<String> = left.iter().map(|(_, note)| says(&saved, note)).collect();
    assert_eq!(kinds, ["Same group", "Something else", ""]);
    assert!(!left[0].1.has(b"IRT"), "the one it belonged to is gone");
    // The others still know each other.
    assert_eq!(left[1].1.get(b"Popup").unwrap().as_reference().unwrap(), left[2].0);
    assert_eq!(left[2].1.get(b"Parent").unwrap().as_reference().unwrap(), left[1].0);

    // Without a change to it, everything stays.
    assert_eq!(notes(&save(&o.d), 0).len(), 7);
}

/// Some programs copy the words below a highlight into its comment, and from there into its window.
#[test]
fn comments_that_repeat_the_old_words_are_emptied() {
    let content = "BT /F1 12 Tf 50 100 Td (Signed by Secret Jane on Monday) Tj 0 -40 Td (Another line) Tj ET";
    let (x0, x1, y) = find(page(content).f.text(), "Secret Jane");
    let area = Rect::new(x0, y - 3.0, x1, y + 10.0);
    let line = Rect::new(20.0, 90.0, 380.0, 120.0);
    let below = Rect::new(50.0, 57.0, 120.0, 70.0);
    let window = Rect::new(300.0, 10.0, 390.0, 50.0);
    // What kind of note it is, what its comment says, what it covers, and whether the comment stays.
    let cases = [
        ("Highlight", text("Secret Jane"), area, false),
        ("Highlight", wide("SECRET\u{A0}Jane"), area, false),
        ("Highlight", wide("Ｓｅｃｒｅｔ Jane"), area, false),
        ("Highlight", text("Signed by Secret Jane on Monday"), line, false),
        ("Square", text("Signed by Se-\r\ncret Jane"), line, false),
        ("Highlight", text("Please check, Jane left"), area, true),
        ("Highlight", text("Secretly"), area, true),
        ("Highlight", text("The secret of the other line"), below, true),
    ];
    for (kind, comment, covers, stays) in cases {
        for own_object in [true, false] {
            let what = format!("{kind} {comment:?} {own_object}");
            let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
                let mut mark = note(kind, covers, "");
                mark.set("Contents", doc.add_object(comment.clone()));
                let mut list = if own_object {
                    let mut shown = note("Popup", window, "");
                    shown.set("Contents", comment.clone());
                    let id = doc.new_object_id();
                    shown.set("Parent", id);
                    let shown = doc.add_object(shown);
                    mark.set("Popup", shown);
                    doc.set_object(id, mark);
                    vec![id.into(), shown.into()]
                } else {
                    vec![mark.into()]
                };
                list.push(note("Highlight", area, "Call them first").into());
                page.set("Annots", list);
            });
            let o = open(page.build());
            let before = o.boxed("Signed");
            let mut b = before.clone();
            change(&o.f, &mut b, "Secret", "Public");
            let saved = check(&o, &before, &b).unwrap_or_else(|e| panic!("{what}: {e}"));
            let left: Vec<(ObjectId, Dictionary)> = notes(&saved, 0);
            let kinds: Vec<_> = left.iter().map(|(_, n)| n.get(b"Subtype").unwrap().as_name().unwrap()).collect();
            let mine = if own_object { &[kind.as_bytes(), b"Popup"][..] } else { &[kind.as_bytes()] };
            assert_eq!(kinds, [mine, &[b"Highlight"]].concat(), "{what}");
            assert_eq!(says(&saved, &left.last().unwrap().1), "Call them first");
            if stays {
                let same = lopdf::decode_text_string(&comment).unwrap();
                assert!(left[..mine.len()].iter().all(|n| says(&saved, &n.1) == same), "{what}");
            } else {
                assert!(left[..mine.len()].iter().all(|n| !n.1.has(b"Contents")), "{what}");
                let all = everything(&saved);
                assert!(!all.to_lowercase().contains("secret"), "{what}: {all}");
            }
            if own_object {
                // The window still belongs to it.
                assert_eq!(left[1].1.get(b"Parent").unwrap().as_reference().unwrap(), left[0].0, "{what}");
                assert_eq!(left[0].1.get(b"Popup").unwrap().as_reference().unwrap(), left[1].0, "{what}");
                let moved = left[0].1.get(b"Rect").unwrap() != &Object::from(numbers(covers));
                assert_eq!(moved, covers == area, "{what}");
            }
        }
    }
}

/// The same with a comment that has bold words and so on.
#[test]
fn rich_comments_are_emptied_too() {
    let content = "BT /F1 12 Tf 50 100 Td (Signed by Secret Jane) Tj ET";
    for as_stream in [true, false] {
        let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
            let mut mark = note("Highlight", Rect::new(20.0, 90.0, 380.0, 120.0), "See below");
            let rich = "<body><p>Secret <b>Jane</b></p></body>";
            let as_stream = as_stream.then(|| doc.add_object(Stream::new(dictionary! {}, rich.as_bytes().to_vec())));
            mark.set("RC", as_stream.map_or(text(rich), Object::from));
            page.set("Annots", vec![mark.into()]);
        });
        let o = open(page.build());
        let before = o.boxed("Signed");
        let mut b = before.clone();
        change(&o.f, &mut b, "Secret", "Public");
        let saved = check(&o, &before, &b).unwrap();
        let all = everything(&saved);
        assert!(!all.contains("Secret"), "{as_stream}: {all}");
        assert_eq!(notes(&saved, 0).len(), 1);
    }
}

#[test]
fn words_split_at_the_end_of_a_line_count_as_one() {
    let content = "BT /F1 12 Tf 15 TL 50 100 Td (Signed by Jane Secret-) Tj T* (son on Monday, in the office) Tj ET";
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |_, page| {
        let mark = note("Highlight", Rect::new(20.0, 70.0, 380.0, 120.0), "Jane Secretson");
        page.set("Annots", vec![mark.into()]);
    });
    let o = open(page.build());
    let mut b = o.boxed("Signed");
    let words = "Secretson";
    let start = b.text().find(words).unwrap_or_else(|| panic!("{}", b.text()));
    // The hyphen at the end of the line is one more character.
    o.f.type_in(&mut b, start..start + words.len() + 1, "Doe", None);
    assert_eq!(b.text(), "Signed by Jane Doe on Monday, in the office");
    let saved = save(&o.put(&b));
    assert!(!everything(&saved).contains("Secret"));
}

/// A highlighted name with a window for its comment and an answer to that. The window may not say what it
/// belongs to.
fn highlighted(name: &str, says_whose: bool) -> Vec<u8> {
    let content = format!("BT /F1 12 Tf 50 100 Td (Signed by {name} today) Tj ET");
    let (x0, x1, y) = find(page(&content).f.text(), name);
    let area = Rect::new(x0, y - 3.0, x1, y + 10.0);
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, &content, |doc, page| {
        let [mark, window, answer] = [(); 3].map(|()| doc.new_object_id());
        for (id, kind, key, other) in
            [(mark, "Highlight", "Popup", window), (window, "Popup", "Parent", mark), (answer, "Text", "IRT", mark)]
        {
            let mut note = note(kind, area, &format!("{name}?"));
            if says_whose || kind != "Popup" {
                note.set(key, other);
            }
            doc.set_object(id, note);
        }
        page.set("Annots", [mark, window, answer].map(Object::from).to_vec());
    });
    page.build()
}

#[test]
fn a_highlight_without_words_takes_its_answers_along() {
    for says_whose in [true, false] {
        let o = open(highlighted("Jane", says_whose));
        let before = o.boxed("Signed");
        let mut b = before.clone();
        change(&o.f, &mut b, " by Jane", "");
        let saved = check(&o, &before, &b).unwrap();
        assert!(notes(&saved, 0).is_empty(), "{:?}", notes(&saved, 0));
    }
}

#[test]
fn the_same_page_again_keeps_its_comments() {
    let o = open(highlighted("Jane", true));
    let mut d = o.d.clone();
    let again = d.insert(1, &d.pages[0].source.clone())[0];
    let mut b = o.boxed("Signed");
    change(&o.f, &mut b, "Jane", "Joe");
    d.set_edit(again, None, Some(Edit::Text(b)));
    let saved = save(&d);
    assert_eq!([0, 1].map(|page| text_of(&saved, page)), ["Signed by Jane today\n", "Signed by Joe today\n"]);
    for (page, words) in [(0, "Jane?"), (1, "")] {
        let notes = notes(&saved, page);
        assert_eq!(notes.iter().map(|n| says(&saved, &n.1)).collect::<Vec<_>>(), [words; 3], "{page}");
        let leads_to = |note: usize, key: &[u8]| notes[note].1.get(key).unwrap().as_reference().unwrap();
        assert_eq!([leads_to(1, b"Parent"), leads_to(2, b"IRT")], [notes[0].0; 2], "{page}");
        assert_eq!(leads_to(0, b"Popup"), notes[1].0, "{page}");
    }
}

/// Two pages with a form field each, and a button on the second one that has to do with both. The first field's name
/// and text can be in a field above it, which the form may not list. A third field isn't on any page.
fn with_button(kind: &str, action: impl Fn(&[ObjectId]) -> Dictionary) -> Vec<u8> {
    let (mut doc, pages) = PdfBuilder::new().page(300.0, 200.0, "").page(300.0, 200.0, "").finish();
    let area = Rect::new(50.0, 100.0, 150.0, 120.0);
    let widget = dictionary! { "Type" => "Annot", "Subtype" => "Widget", "F" => 4, "Rect" => numbers(area) };
    let mut field = |name: &str, value: &str, has_parts: bool| {
        let look = look(&mut doc, area, &format!("BT /Helv 12 Tf 2 5 Td ({value}) Tj ET"));
        let (mut field, mut part) =
            (dictionary! { "T" => text(name), "V" => text(value), "FT" => "Tx" }, widget.clone());
        part.set("AP", look);
        let id = doc.new_object_id();
        if has_parts {
            part.set("Parent", id);
            let part = doc.add_object(part);
            field.set("Kids", vec![Object::from(part)]);
            doc.set_object(id, field);
            return (id, part);
        }
        field.iter().for_each(|(key, value)| part.set(key.clone(), value.clone()));
        doc.set_object(id, part);
        (id, id)
    };
    let (first, second) = (field("passport", "Passport 123456", kind != "simple"), field("seat", "Seat 14C", false));
    let nowhere = doc.new_object_id();
    let group = doc.add_object(dictionary! { "T" => text("group"), "Kids" => vec![Object::from(nowhere)] });
    let hidden = dictionary! { "T" => text("hidden"), "V" => text("Hidden 123456"), "FT" => "Tx", "Parent" => group };
    doc.set_object(nowhere, hidden);
    let clear = doc.add_object(action(&[first.0, second.0, nowhere]));
    let look = look(&mut doc, area, "0.8 g 0 0 100 20 re f");
    let mut button = widget.clone();
    for (key, value) in
        dictionary! { "FT" => "Btn", "Ff" => 1 << 16, "T" => text("clear"), "AP" => look, "A" => clear }.iter()
    {
        button.set(key.clone(), value.clone());
    }
    let button = doc.add_object(button);
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", vec![Object::from(first.1)]);
    doc.get_dictionary_mut(pages[1]).unwrap().set("Annots", vec![second.1.into(), button.into()]);
    let mut fields: Vec<Object> = vec![second.0.into(), button.into(), group.into()];
    if kind != "not listed" {
        fields.insert(0, first.0.into());
    }
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => fields });
    bytes(doc)
}

#[test]
fn a_button_does_not_bring_back_removed_fields() {
    type Action = fn(&[ObjectId]) -> Dictionary;
    fn all(fields: &[ObjectId]) -> Vec<Object> {
        fields.iter().copied().map(Object::from).collect()
    }
    // What each of them does, and where it says to which fields.
    let actions: [(&str, Action); 4] = [
        ("Fields", |f| dictionary! { "S" => "ResetForm", "Fields" => all(f) }),
        ("Fields", |f| dictionary! { "S" => "SubmitForm", "F" => text("x"), "Fields" => all(f) }),
        ("T", |f| dictionary! { "S" => "Hide", "T" => all(f) }),
        ("T", |f| dictionary! { "S" => "Hide", "T" => f[0] }),
    ];
    for kind in ["simple", "has parts", "not listed"] {
        for (key, action) in actions {
            let mut d = common::open(with_button(kind, action));
            let about = |saved: &Source, page: usize| {
                let notes = notes(saved, page);
                let button = notes.iter().find(|n| n.1.has(b"A")).unwrap().1.clone();
                let action = saved.doc.dereference(button.get(b"A").unwrap()).unwrap().1.as_dict().unwrap().clone();
                (notes[0].0, action.get(key.as_bytes()).ok().cloned())
            };
            // With both pages it's still about both of them.
            let saved = save(&d);
            let (part, note) = notes(&saved, 0).swap_remove(0);
            let first = note.get(b"Parent").map_or(part, |above| above.as_reference().unwrap());
            let (second, fields) = about(&saved, 1);
            match fields.unwrap() {
                Object::Array(both) => assert_eq!(both, [first, second].map(Object::from), "{kind} {key}"),
                one => assert_eq!(one, first.into(), "{kind} {key}"),
            }
            assert!(!everything(&saved).contains("Hidden"), "{kind} {key}: it isn't on any page");

            d.remove(&[d.pages[0].id]);
            let saved = save(&d);
            let all = everything(&saved);
            assert!(!all.contains("123456") && !all.contains("passport"), "{kind} {key}: {all}");
            assert!(all.contains("Seat 14C"));
            let (second, fields) = about(&saved, 0);
            let is_list = action(&[first; 3]).get(key.as_bytes()).unwrap().as_array().is_ok();
            assert_eq!(fields, is_list.then(|| vec![second.into()].into()), "{kind} {key}");
        }
    }
}
