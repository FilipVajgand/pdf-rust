//! Programs that fill in forms often store only what was filled in, and not how it looks. It has to be visible all the
//! same.

mod common;

use common::{PdfBuilder, bytes, editing::*, pixel, poppler_text};
use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};
use pdf_core::{
    Bitmap, Document, Letter, PageText, Source, draw,
    kurbo::{Point, Rect},
    to_bytes,
};
use std::sync::Arc;

const AREA: Rect = Rect::new(100.0, 100.0, 250.0, 120.0);
const COMB: i64 = 1 << 24;
const PASSWORD: i64 = 1 << 13;
const LINES: i64 = 1 << 12;
const MENU: i64 = 1 << 17;

fn numbers(r: Rect) -> Vec<Object> {
    [r.x0, r.y0, r.x1, r.y1].map(Object::from).to_vec()
}

fn text(s: &str) -> Object {
    lopdf::text_string(s)
}

struct Field<'a> {
    area: Rect,
    about: Dictionary,
    /// How the file says it's drawn, if it does.
    look: Option<&'a str>,
}

fn field(about: Dictionary) -> Field<'static> {
    Field { area: AREA, about, look: None }
}

/// A page of 400 by 200 points with these fields. `redraw` is the file's own remark that the looks are out of date.
fn form(redraw: bool, fields: Vec<Field<'_>>) -> lopdf::Document {
    let mut ids: Vec<Object> = vec![];
    let builder = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, "", |doc, page| {
        for (i, Field { area, about, look }) in fields.into_iter().enumerate() {
            let mut field = dictionary! {
                "Type" => "Annot", "Subtype" => "Widget", "F" => 4, "FT" => "Tx", "Rect" => numbers(area),
                "T" => Object::string_literal(format!("field {i}")),
            };
            about.iter().for_each(|(key, value)| field.set(key.clone(), value.clone()));
            if let Some(look) = look {
                let dict = dictionary! {
                    "Type" => "XObject", "Subtype" => "Form", "BBox" => numbers(area.with_origin((0.0, 0.0))),
                    "Resources" => dictionary! { "Font" => dictionary! { "Old" => helvetica() } },
                };
                let look = doc.add_object(Stream::new(dict, look.as_bytes().to_vec()));
                field.set("AP", dictionary! { "N" => look });
            }
            ids.push(doc.add_object(field).into());
        }
        page.set("Annots", ids.clone());
    });
    let (mut doc, _) = builder.finish();
    let fonts = dictionary! { "Helv" => helvetica() };
    let mut form = dictionary! {
        "Fields" => ids, "DR" => dictionary! { "Font" => fonts }, "DA" => Object::string_literal("/Helv 10 Tf 0 g"),
    };
    if redraw {
        form.set("NeedAppearances", true);
    }
    doc.catalog_mut().unwrap().set("AcroForm", form);
    doc
}

fn read(doc: lopdf::Document) -> Arc<Source> {
    Source::from_bytes("form.pdf", bytes(doc), None).unwrap()
}

fn one(about: Dictionary) -> Arc<PageText> {
    read(form(false, vec![field(about)])).page_text(0)
}

fn shown(source: &Arc<Source>) -> Bitmap {
    let mut d = Document::default();
    d.insert(0, source);
    draw(&d.pages[0], SCALE as f32, None).unwrap()
}

fn at(b: &Bitmap, x: f64, y: f64) -> [u8; 3] {
    pixel(b, x * SCALE, f64::from(b.height) - y * SCALE)
}

/// How many pixels in an area are dark.
fn ink(b: &Bitmap, area: Rect) -> usize {
    let points = |from: f64, to: f64| (0..((to - from) * SCALE) as usize).map(move |i| from + (i as f64 + 0.5) / SCALE);
    let is_dark = |x: f64, y: f64| at(b, x, y).iter().all(|&c| c < 128);
    points(area.y0, area.y1).map(|y| points(area.x0, area.x1).filter(|&x| is_dark(x, y)).count()).sum()
}

/// The words of a page without its spaces and line breaks.
fn words(source: &Arc<Source>) -> String {
    text_of(source, 0).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where the ink of a letter can be, on the page.
fn room(l: &Letter) -> Rect {
    l.matrix.transform_rect_bbox(Rect::new(0.0, -0.21, l.advance, 0.75))
}

fn is_inside(t: &PageText, area: Rect) -> bool {
    let ink = t.letters.iter().filter(|l| !l.text.trim().is_empty());
    ink.map(room).all(|r| area.union(r) == area)
}

/// The instructions of a field's look in a saved file.
fn stored(doc: &lopdf::Document, id: ObjectId) -> String {
    let get = |dict: &Dictionary, key: &[u8]| doc.dereference(dict.get(key).unwrap()).unwrap().1.clone();
    let look = get(get(doc.get_dictionary(id).unwrap(), b"AP").as_dict().unwrap(), b"N");
    let look = look.as_stream().unwrap();
    let content = look.decompressed_content().unwrap_or_else(|_| look.content.clone());
    String::from_utf8_lossy(&content).into_owned()
}

#[test]
fn what_was_filled_in_is_visible() {
    let looks = [None, Some(""), Some("/Tx BMC EMC"), Some("/Tx BMC\nEMC\n"), Some("1 0 0 RG 1 1 148 18 re S")];
    for (redraw, look) in [false, true].into_iter().flat_map(|redraw| looks.map(|look| (redraw, look))) {
        let what = format!("{look:?}, {redraw}");
        let source = read(form(redraw, vec![Field { look, ..field(dictionary! { "V" => text("Jane Doe") }) }]));
        let t = source.page_text(0);
        let (x0, x1, y) = find(&t, "Jane Doe");
        assert!((101.0..104.0).contains(&x0) && (140.0..150.0).contains(&x1), "{what}: {x0} {x1}");
        assert!((105.0..108.5).contains(&y), "{what}: {y}");
        assert!(ink(&shown(&source), AREA.inset(-3.0)) > 60, "{what}");
        // The frame that was drawn is still there.
        let is_framed = at(&shown(&source), 200.0, 101.0) == [255, 0, 0];
        assert_eq!(is_framed, look.is_some_and(|look| look.contains("re S")), "{what}");

        // Other programs find it in the saved file.
        let mut d = Document::default();
        d.insert(0, &source);
        let saved = to_bytes(&d).unwrap();
        let doc = lopdf::Document::load_mem(&saved).unwrap();
        let form = doc.dereference(doc.catalog().unwrap().get(b"AcroForm").unwrap()).unwrap().1.as_dict().unwrap();
        assert!(!form.has(b"NeedAppearances"), "{what}");
        let id = form.get(b"Fields").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        assert_eq!(stored(&doc, id).matches("(Jane Doe) Tj").count(), 1, "{what}");
        if let Some(text) = poppler_text(&saved) {
            assert_eq!(text.trim(), "Jane Doe", "{what}");
        }
    }
}

/// A look can say more than the value, such as "$5.00" for "5".
#[test]
fn a_look_that_shows_text_stays() {
    let look = "/Tx BMC q BT 0 0 1 rg /Old 10 Tf 2 6 Td (Other) Tj ET Q EMC";
    let file = bytes(form(false, vec![Field { look: Some(look), ..field(dictionary! { "V" => text("Jane") }) }]));
    let source = Source::from_bytes("form.pdf", file.clone(), None).unwrap();
    assert_eq!(words(&source), "Other");
    // Nothing had to be written anew.
    assert!(*source.bytes == file);

    // The file says that its looks may be out of date, but this one isn't.
    let spaced = "/Tx BMC q BT 0 0 1 rg /Old 10 Tf 2 6 Td [(Ja) 20 (ne)] TJ 40 0 Td (Doe) Tj ET Q EMC";
    let file = bytes(form(true, vec![Field { look: Some(spaced), ..field(dictionary! { "V" => text("Jane Doe") }) }]));
    let source = Source::from_bytes("form.pdf", file.clone(), None).unwrap();
    assert!(*source.bytes == file);

    // This font has two bytes for each letter. There's no telling what they say, but there are as many as needed.
    let wide = "/Tx BMC q BT 0 g /Old 10 Tf 2 6 Td <002D0044005100480003002700520048> Tj ET Q EMC";
    for (value, stays) in [("Jane Doe", true), ("Jane", false)] {
        let file = bytes(form(true, vec![Field { look: Some(wide), ..field(dictionary! { "V" => text(value) }) }]));
        let source = Source::from_bytes("form.pdf", file.clone(), None).unwrap();
        assert_eq!(*source.bytes == file, stays, "{value}");
    }

    // A script in the file makes the text from the value.
    let script = dictionary! { "F" => dictionary! { "S" => "JavaScript", "JS" => text("AFNumber_Format(2)") } };
    let about = dictionary! { "V" => text("5"), "AA" => script };
    let price = "/Tx BMC q BT 0 g /Old 10 Tf 2 6 Td ($5.00) Tj ET Q EMC";
    assert_eq!(words(&read(form(true, vec![Field { look: Some(price), ..field(about) }]))), "$5.00");
}

#[test]
fn an_outdated_look_is_replaced() {
    let marked = "0 0 1 RG 1 1 148 18 re S /Tx BMC q BT /Old 10 Tf 2 6 Td (Other) Tj ET Q EMC";
    let plain = "0 0 1 RG 1 1 148 18 re S BT /Old 10 Tf 2 6 Td (Other) Tj ET";
    for (look, keeps_frame) in [(marked, true), (plain, false)] {
        let source = read(form(true, vec![Field { look: Some(look), ..field(dictionary! { "V" => text("Jane") }) }]));
        assert_eq!(words(&source), "Jane");
        assert_eq!(at(&shown(&source), 200.0, 101.0) == [0, 0, 255], keeps_frame, "{look}");
    }
}

#[test]
fn the_rest_of_a_look_stays() {
    // Its background is see-through, and the label is in a font with a name that new ones would get too.
    let frame = "q /Faint gs 1 0 0 rg 120 1 20 18 re f Q /Artifact BMC BT /Text0 10 Tf 90 6 Td (Seat) Tj ET EMC";
    let new = "0.5 0 0 0.5 0 0 cm 1 0 0 rg 1 1 2 2 re f";
    for (look, has_rest) in [
        (format!("{frame} /Tx BMC q BT /Old 10 Tf 2 6 Td (1A) Tj ET Q EMC"), true),
        (format!("{frame} /Tx BMC /Span BMC BT /Old 10 Tf 2 6 Td (1) Tj ET EMC BT 8 6 Td (A) Tj ET EMC"), true),
        (new.into(), false),
        (format!("{new} /Tx BMC EMC"), false),
    ] {
        let about = dictionary! { "V" => text("12F"), "DA" => Object::string_literal("/Helv 10 Tf") };
        let mut doc = form(true, vec![Field { look: Some(&look), ..field(about) }]);
        let courier = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" };
        let is_look = |object: &&mut Object| object.as_stream().is_ok_and(|s| s.dict.has(b"BBox"));
        let stream = doc.objects.values_mut().find(is_look).unwrap().as_stream_mut().unwrap();
        let resources = stream.dict.get_mut(b"Resources").unwrap().as_dict_mut().unwrap();
        resources.set("ExtGState", dictionary! { "Faint" => dictionary! { "ca" => 0.5 } });
        resources.get_mut(b"Font").unwrap().as_dict_mut().unwrap().set("Text0", courier);
        let source = read(doc);
        let (t, b) = (source.page_text(0), shown(&source));
        if has_rest {
            assert_eq!(words(&source), "Seat 12F");
            let (x0, x1, _) = find(&t, "Seat");
            assert!((x0 - 190.0).abs() < 0.1 && (x1 - x0 - 24.0).abs() < 0.1, "{x0} {x1}");
            assert!(at(&b, 230.0, 110.0)[1] > 120 && at(&b, 230.0, 110.0)[1] < 135);
            assert!(ink(&b, Rect::new(101.0, 101.0, 125.0, 119.0)) > 20);
        } else if look.contains("BMC") {
            // Its text is as small as everything else there, but black.
            assert!(ink(&b, Rect::new(100.0, 100.0, 125.0, 110.0)) > 5);
        } else {
            assert!((find(&t, "12F").0 - 102.0).abs() < 1.0 && ink(&b, AREA) > 20);
        }
    }
}

/// Someone emptied the field, but not its look.
#[test]
fn an_empty_field_does_not_show_old_text() {
    let look = "0 0 1 RG 1 1 148 18 re S /Tx BMC q BT /Old 10 Tf 2 6 Td (Leftover) Tj ET Q EMC";
    let menu = dictionary! { "FT" => "Ch", "Ff" => MENU, "Opt" => vec![text("Leftover")] };
    for about in [dictionary! {}, dictionary! { "V" => text("") }, dictionary! { "V" => text(" \r\n") }, menu] {
        let source = read(form(true, vec![Field { look: Some(look), ..field(about.clone()) }]));
        assert_eq!(words(&source), "", "{about:?}");
        assert_eq!(at(&shown(&source), 200.0, 101.0), [0, 0, 255]);
        // Without the remark, that text is what other programs show.
        assert_eq!(words(&read(form(false, vec![Field { look: Some(look), ..field(about) }]))), "Leftover");
    }
    // This has a value that nobody can read.
    for value in [Object::from(5), Object::string_literal(b"\xFE\xFF\xD8\x00".to_vec())] {
        let source = read(form(true, vec![Field { look: Some(look), ..field(dictionary! { "V" => value }) }]));
        assert_eq!(words(&source), "Leftover");
    }
}

#[test]
fn text_goes_where_the_field_wants_it() {
    let place = |q: i64| find(&one(dictionary! { "V" => text("Jane Doe"), "Q" => q }), "Jane Doe");
    let (left, middle, right) = (place(0), place(1), place(2));
    let wide = left.1 - left.0;
    assert!((left.0 - 102.0).abs() < 1.0, "{left:?}");
    assert!((middle.0 + middle.1 - 350.0).abs() < 0.5, "{middle:?}");
    assert!((right.1 - 248.0).abs() < 1.0, "{right:?}");
    assert!([middle, right].iter().all(|p| (p.1 - p.0 - wide).abs() < 0.1 && p.2 == left.2));
}

#[test]
fn text_fits_into_its_field() {
    let long = "Jane Doe and all of her many friends from Lisbon";
    let size = |about: Dictionary, words: &str| {
        let t = one(about);
        assert!(is_inside(&t, AREA), "{words}");
        let (x0, x1, _) = find(&t, words);
        let name = "Jane Doe";
        let (a, b, _) = if words.len() > name.len() { find(&t, name) } else { (x0, x1, 0.0) };
        // In Helvetica, these words are 4.224 font sizes wide.
        (b - a) / 4.224
    };
    let auto = |words: &str| dictionary! { "V" => text(words), "DA" => Object::string_literal("/Helv 0 Tf 0 g") };
    assert!((size(auto("Jane Doe"), "Jane Doe") - 12.0).abs() < 0.2);
    assert!((5.0..7.0).contains(&size(auto(long), long)));
    // One that has a size of its own gets smaller too, rather than being cut off.
    assert!((5.0..7.0).contains(&size(dictionary! { "V" => text(long) }, long)));
    assert!((size(dictionary! { "V" => text("Jane Doe") }, "Jane Doe") - 10.0).abs() < 0.2);

    // Low fields, and sizes that are far too large.
    for (size, high, expected) in [("0", 10.0, 5.2), ("40", 20.0, 24.0), ("40", 10.0, 12.0)] {
        let area = Rect::new(100.0, 100.0, 250.0, 100.0 + high);
        let about = dictionary! { "V" => text("Jd"), "DA" => Object::string_literal(format!("/Helv {size} Tf 0 g")) };
        let t = read(form(false, vec![Field { area, ..field(about) }])).page_text(0);
        let (x0, x1, y) = find(&t, "Jd");
        let size = (x1 - x0) / 1.056;
        assert!((size - expected).abs() < 0.1, "{size}");
        assert!(y > area.y0 && y + 0.72 * size < area.y1);
    }
}

#[test]
fn fields_with_several_lines_break_them() {
    let area = Rect::new(100.0, 60.0, 250.0, 130.0);
    let value = "Two lines\rand a much longer second line that has to wrap\nThird";
    for (size, height) in [("10", 11.5), ("0", 13.8)] {
        let about = dictionary! {
            "V" => text(value), "Ff" => LINES, "DA" => Object::string_literal(format!("/Helv {size} Tf 0 g")),
        };
        let t = read(form(false, vec![Field { area, ..field(about) }])).page_text(0);
        assert!(is_inside(&t, area));
        let mut lines: Vec<(f64, String)> = vec![];
        for l in t.letters.iter() {
            match lines.last_mut() {
                Some((y, line)) if (*y - l.origin().y).abs() < 1.0 => line.push_str(&l.text),
                _ => lines.push((l.origin().y, l.text.clone())),
            }
        }
        let words: Vec<&str> = lines.iter().map(|l| l.1.trim()).collect();
        assert_eq!(words.join("|").replace('|', " "), value.replace(['\r', '\n'], " "), "{size}");
        assert_eq!((words[0], words[words.len() - 1]), ("Two lines", "Third"));
        assert!(words.len() >= 4, "{words:?}");
        assert!(lines.is_sorted_by(|a, b| (a.0 - b.0 - height).abs() < 0.3), "{lines:?}");
        assert!((area.y1 - lines[0].0 - 12.0).abs() < 2.5, "{lines:?}");
    }
}

/// Fields can't be scrolled here, so everything has to be visible.
#[test]
fn many_lines_and_long_words_fit_too() {
    let area = Rect::new(100.0, 60.0, 250.0, 100.0);
    for value in ["One\nTwo\nThree\nFour\nFive\nSix", &"Llanfairpwllgwyngyll".repeat(3)] {
        let about = dictionary! { "V" => text(value), "Ff" => LINES };
        let t = read(form(false, vec![Field { area, ..field(about) }])).page_text(0);
        let written: String = t.letters.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(written, value.replace('\n', ""));
        assert!(is_inside(&t, area), "{value}");
    }
}

#[test]
fn each_character_gets_its_cell() {
    for (align, first) in [(0, 0), (1, 2), (2, 4)] {
        let t = one(dictionary! { "V" => text("AB1234"), "Ff" => COMB, "MaxLen" => 10, "Q" => align });
        assert_eq!(t.letters.len(), 6);
        for (i, letter) in t.letters.iter().enumerate() {
            let middle = room(letter).center().x;
            assert!((middle - (107.5 + 15.0 * (first + i) as f64)).abs() < 0.1, "{align} {i}: {middle}");
        }
    }
    // Narrow cells need small letters.
    let t = one(dictionary! { "V" => text("WWWW"), "Ff" => COMB, "MaxLen" => 30 });
    assert!(t.letters.windows(2).all(|two| room(&two[0]).x1 <= room(&two[1]).x0 + 0.01));
    // The number alone only says how much people can type.
    let t = one(dictionary! { "V" => text("AB1234"), "MaxLen" => 10 });
    assert!((find(&t, "AB1234").0 - 102.0).abs() < 1.0);
}

#[test]
fn passwords_stay_hidden() {
    let source = read(form(false, vec![field(dictionary! { "V" => text("secret"), "Ff" => PASSWORD })]));
    assert_eq!(words(&source), "******");
}

#[test]
fn choices_show_what_they_are_called() {
    let options = || -> Object {
        let pair = |code: &str, name: &str| Object::Array(vec![text(code), text(name)]);
        vec![pair("a", "Aisle seat"), pair("w", "Window seat"), text("None")].into()
    };
    let shows = |about: Dictionary| words(&read(form(false, vec![field(about)])));
    let menu = |value: Object| dictionary! { "FT" => "Ch", "Ff" => MENU, "Opt" => options(), "V" => value };
    assert_eq!(shows(menu(text("w"))), "Window seat");
    assert_eq!(shows(menu(text("None"))), "None");
    // People can type something that isn't on the list.
    assert_eq!(shows(menu(text("Floor"))), "Floor");

    let area = Rect::new(100.0, 60.0, 250.0, 130.0);
    for value in [text("w"), text("Window seat"), vec![text("w")].into()] {
        let about = dictionary! { "FT" => "Ch", "Opt" => options(), "V" => value };
        let source = read(form(false, vec![Field { area, ..field(about) }]));
        let t = source.page_text(0);
        let places = ["Aisle seat", "Window seat", "None"].map(|name| find(&t, name));
        assert!(places.is_sorted_by(|a, b| a.2 > b.2 + 9.0 && (a.0 - b.0).abs() < 0.1), "{places:?}");
        assert!(is_inside(&t, area));
        // The chosen one has a background.
        let b = shown(&source);
        assert_eq!(places.map(|p| at(&b, 240.0, p.2 + 3.0) != [255; 3]), [false, true, false]);
    }
    // One that's scrolled down.
    let about = dictionary! { "FT" => "Ch", "Opt" => options(), "V" => text("None"), "TI" => 1 };
    let source = read(form(false, vec![Field { area, ..field(about) }]));
    assert_eq!(words(&source), "Window seat None");
    let none = find(&source.page_text(0), "None");
    assert!(at(&shown(&source), 240.0, none.2 + 3.0) != [255; 3]);
    // Most of a long list isn't visible.
    let all: Vec<Object> = (100..300).map(|n| text(&n.to_string())).collect();
    let t = one(dictionary! { "FT" => "Ch", "Opt" => all, "V" => text("100") });
    assert!((3..10).contains(&t.letters.len()));
}

#[test]
fn every_character_finds_a_font() {
    for (value, visible) in [("Ővári Čedomir", "Ővári Čedomir"), ("Zoë", "Zoë"), ("日本 Tokyo", "日本 Tokyo")]
    {
        let source = read(form(false, vec![field(dictionary! { "V" => text(value) })]));
        assert_eq!(words(&source), visible);
        assert!(ink(&shown(&source), AREA) > 30, "{value}");
        let mut d = Document::default();
        d.insert(0, &source);
        if let Some(text) = poppler_text(&to_bytes(&d).unwrap()) {
            assert_eq!(text.split_whitespace().collect::<Vec<_>>().join(" "), visible);
        }
    }
    assert_eq!(words(&read(form(false, vec![field(dictionary! { "V" => text("Jane\tDoe") })]))), "Jane Doe");
    // Two fields share one copy of such a font.
    let fields = [("Őz", 30.0), ("Fű", 60.0)]
        .map(|(value, y)| Field { area: AREA.with_origin((100.0, y)), ..field(dictionary! { "V" => text(value) }) });
    let source = read(form(false, fields.into()));
    assert_eq!(words(&source).split(' ').count(), 2);
    let is_file = |o: &&Object| o.as_dict().is_ok_and(|d| d.has(b"FontFile2") || d.has(b"FontFile3"));
    assert_eq!(source.doc.objects.values().filter(is_file).count(), 1);
}

#[test]
fn the_font_is_the_one_that_the_form_names() {
    let font = |name: &str| dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name };
    // Fonts inside a file often have only some of their letters.
    let mut inside = font("Courier");
    inside.set("FontDescriptor", dictionary! { "Type" => "FontDescriptor", "FontFile2" => 5 });
    let fonts = [(font("Courier"), 0.6, true), (inside, 0.6, false), (font("NoSuchFont"), 0.556, false)];
    for (font, wide, can_write) in fonts {
        // Curly and straight quotes have the same code in different fonts, all other plain letters don't.
        for (value, is_plain) in [("nun", true), ("n'n", false)] {
            let about = dictionary! {
                "V" => text(value), "DA" => Object::string_literal("/Own 10 Tf 0 g"),
                "DR" => dictionary! { "Font" => dictionary! { "Own" => font.clone() } },
            };
            let source = read(form(false, vec![field(about)]));
            assert_eq!(words(&source), value);
            let letters = &source.page_text(0).letters;
            assert!((letters[1].origin().x - letters[0].origin().x - 10.0 * wide).abs() < 0.1);
            let is_new = |o: &Object| o.as_dict().is_ok_and(|d| d.has(b"DescendantFonts"));
            assert_eq!(source.doc.objects.values().any(is_new), !(can_write && is_plain), "{font:?} {value}");
        }
    }
}

/// Arabic letters join up and run from right to left, which this can't write.
#[test]
fn scripts_that_cannot_be_written_are_left_to_others() {
    let source = read(form(true, vec![field(dictionary! { "V" => text("سلام") })]));
    assert_eq!(words(&source), "");
    let mut d = Document::default();
    d.insert(0, &source);
    let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
    let form = saved.doc.catalog().unwrap().get(b"AcroForm").and_then(|f| saved.doc.dereference(f)).unwrap().1;
    // This asks them to do it.
    assert_eq!(form.as_dict().unwrap().get(b"NeedAppearances").and_then(Object::as_bool).ok(), Some(true));
}

#[test]
fn fields_on_a_turned_page_are_upright() {
    let about = |turn: i64| {
        dictionary! { "V" => text("Jane Doe"), "MK" => dictionary! {
            "R" => turn, "BG" => vec![1.into(), 0.9.into(), 0.8.into()],
        } }
    };
    let upright = shown(&read(form(false, vec![field(about(0))])));
    assert!(ink(&upright, AREA) > 60);
    for (turn, area) in [
        (90, Rect::new(200.0 - AREA.y1, AREA.x0, 200.0 - AREA.y0, AREA.x1)),
        (180, Rect::new(400.0 - AREA.x1, 200.0 - AREA.y1, 400.0 - AREA.x0, 200.0 - AREA.y0)),
        (270, Rect::new(AREA.y0, 400.0 - AREA.x1, AREA.y1, 400.0 - AREA.x0)),
    ] {
        let mut doc = form(false, vec![Field { area, ..field(about(turn)) }]);
        let page = doc.page_iter().next().unwrap();
        let page = doc.get_dictionary_mut(page).unwrap();
        page.set("Rotate", turn);
        if turn != 180 {
            page.set("MediaBox", numbers(Rect::new(0.0, 0.0, 200.0, 400.0)));
        }
        let turned = shown(&read(doc));
        assert_eq!((turned.width, turned.height), (upright.width, upright.height));
        let off = turned.bgra.iter().zip(&upright.bgra).filter(|(a, b)| a.abs_diff(**b) > 40).count();
        assert!(off < 20, "{turn}: {off} values differ");
    }
}

#[test]
fn what_a_field_is_part_of_counts_too() {
    let mut doc = form(false, vec![field(dictionary! {}), field(dictionary! { "Q" => 2 })]);
    let get = |doc: &lopdf::Document| {
        let form = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_dict().unwrap();
        form.get(b"Fields").unwrap().as_array().unwrap().clone()
    };
    let kids = get(&doc);
    let parent = doc.add_object(dictionary! {
        "FT" => "Tx", "T" => text("name"), "V" => text("Jane"), "Kids" => kids.clone(),
        "DA" => Object::string_literal("0 0.5 0 rg /Helv 8 Tf"),
    });
    for (i, kid) in kids.iter().enumerate() {
        let kid = doc.get_dictionary_mut(kid.as_reference().unwrap()).unwrap();
        kid.remove(b"FT");
        kid.remove(b"T");
        kid.set("Parent", parent);
        kid.set("Rect", numbers(AREA.with_origin((100.0, 40.0 + 60.0 * i as f64))));
    }
    let form = doc.catalog_mut().unwrap().get_mut(b"AcroForm").unwrap().as_dict_mut().unwrap();
    form.set("Fields", vec![Object::from(parent)]);
    let source = read(doc);
    let t = source.page_text(0);
    let blocks: Vec<Point> = t.letters.iter().filter(|l| l.text == "J").map(|l| l.origin()).collect();
    assert_eq!(blocks.len(), 2);
    assert!((blocks[0].x - 102.0).abs() < 1.0 && blocks[1].x > 225.0, "{blocks:?}");
    assert_eq!(words(&source), "Jane Jane");
    let b = shown(&source);
    let is_green = |x: &f64| at(&b, *x, 48.0)[1] > at(&b, *x, 48.0)[0].saturating_add(60);
    assert!((0..600).map(|i| 100.0 + f64::from(i) / 4.0).filter(is_green).count() > 5);
}

#[test]
fn fields_have_their_background_and_border() {
    let color = |c: [f64; 3]| Object::from(c.map(Object::from).to_vec());
    let (paper, blue) = (color([1.0, 0.8, 0.6]), color([0.0, 0.0, 1.0]));
    let about = |width: i64, style: &str, value: &str| {
        dictionary! {
            "V" => text(value), "MK" => dictionary! { "BG" => paper.clone(), "BC" => blue.clone() },
            "BS" => dictionary! { "W" => width, "S" => style },
        }
    };
    for value in ["Jane", ""] {
        let b = shown(&read(form(false, vec![field(about(3, "S", value))])));
        assert_eq!(at(&b, 200.0, 110.0), [255, 204, 153]);
        assert_eq!([101.5, 118.5].map(|y| at(&b, 200.0, y)), [[0, 0, 255]; 2]);
        assert_eq!([101.5, 248.5].map(|x| at(&b, x, 110.0)), [[0, 0, 255]; 2]);
        assert_eq!(at(&b, 200.0, 104.0), [255, 204, 153]);
        assert_eq!([98.0, 252.0].map(|x| at(&b, x, 110.0)), [[255; 3]; 2]);
    }
    // Text keeps away from the border.
    let (thin, thick) = (one(about(1, "S", "Jane")), one(about(3, "S", "Jane")));
    assert!((find(&thick, "Jane").0 - find(&thin, "Jane").0 - 4.0).abs() < 0.1);
    // Only a line below.
    let b = shown(&read(form(false, vec![field(about(2, "U", ""))])));
    assert_eq!([101.0, 119.0].map(|y| at(&b, 200.0, y)), [[0, 0, 255], [255, 204, 153]]);
    for dashes in [None, Some([0, 0]), Some([3, 3])] {
        let mut dashed = about(2, "D", "");
        if let Some(dashes) = dashes {
            let style = dictionary! { "W" => 2, "S" => "D", "D" => dashes.map(Object::from).to_vec() };
            dashed.set("BS", style);
        }
        let b = shown(&read(form(false, vec![field(dashed)])));
        let blue = (0..100).filter(|&i| at(&b, 110.0 + f64::from(i), 101.0) == [0, 0, 255]).count();
        assert!((30..75).contains(&blue), "{dashes:?}: {blue}");
    }
    // An older way to say how wide it is.
    for (width, is_there) in [(0, false), (3, true)] {
        let mut old = about(1, "S", "");
        old.remove(b"BS");
        old.set("Border", vec![0.into(), 0.into(), width.into()]);
        let b = shown(&read(form(false, vec![field(old)])));
        assert_eq!(at(&b, 200.0, 102.0) == [0, 0, 255], is_there, "{width}");
    }
}

/// Buttons without a look are rare, so those are left to other programs. So are looks that could show their text in
/// some other way.
#[test]
fn others_are_asked_to_draw_what_this_cannot() {
    let outline = "0 g 5 5 m 5 15 l 8 15 l 5 10 9 9 5 5 c f";
    let bars = "1 0 1 9 re ".repeat(20) + "f";
    for (kind, look, asks) in [
        ("Btn", None, true),
        ("Tx", None, false),
        ("Tx", Some(outline), true),
        ("Tx", Some(bars.as_str()), true),
        ("Tx", Some("/Picture Do"), true),
        ("Btn", Some(outline), false),
    ] {
        let mut other = field(dictionary! { "FT" => kind });
        if look.is_some() {
            other.about.set("V", text("5"));
        }
        let other = Field { area: AREA.with_origin((100.0, 20.0)), look, ..other };
        let source = read(form(true, vec![field(dictionary! { "V" => text("Jane") }), other]));
        let mut d = Document::default();
        d.insert(0, &source);
        let doc = lopdf::Document::load_mem(&to_bytes(&d).unwrap()).unwrap();
        let form = doc.dereference(doc.catalog().unwrap().get(b"AcroForm").unwrap()).unwrap().1.as_dict().unwrap();
        assert_eq!(form.has(b"NeedAppearances"), asks, "{kind} {look:?}");
        assert_eq!(words(&source), "Jane");
    }
}

#[test]
fn text_in_a_field_can_be_changed() {
    let o = open(bytes(form(true, vec![field(dictionary! { "V" => text("1 December") })])));
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    let swaps = o.f.type_in(&mut b, 1..1, "2", None).1;
    assert_eq!(swaps, []);
    let saved = check(&o, &before, &b).unwrap();
    assert!(visible(&saved, "12 December"));
}

#[test]
fn hidden_fields_stay_hidden() {
    for flags in [2, 32] {
        let source = read(form(false, vec![field(dictionary! { "V" => text("Jane"), "F" => flags })]));
        assert_eq!(words(&source), "", "{flags}");
        assert_eq!(ink(&shown(&source), AREA), 0);
    }
}

/// Some programs store an empty look without an area.
#[test]
fn a_look_without_an_area_is_replaced() {
    let mut doc = form(false, vec![Field { look: Some("/Tx BMC EMC"), ..field(dictionary! { "V" => text("Jane") }) }]);
    let is_look = |object: &&mut Object| object.as_stream().is_ok_and(|s| s.dict.has(b"BBox"));
    let look = doc.objects.values_mut().find(is_look).unwrap().as_stream_mut().unwrap();
    look.dict.set("BBox", numbers(Rect::ZERO));
    let t = read(doc).page_text(0);
    assert!((find(&t, "Jane").0 - 102.0).abs() < 1.0);
    assert!(t.letters.iter().all(|l| l.visible));
}

/// Books don't belong into form fields, but some lines of code could take hours for them. It takes about two seconds,
/// or much longer while the computer is busy with other things.
#[test]
fn long_texts_and_large_numbers_take_no_time() {
    let start = std::time::Instant::now();
    let book = "All work and no play makes Jack a dull boy. ".repeat(20_000);
    for (size, area) in [("0", AREA), ("0.0001", AREA), ("1000000000000", Rect::new(0.0, 0.0, 1e12, 1e12))] {
        let about = dictionary! {
            "V" => text(&book), "Ff" => LINES, "DA" => Object::string_literal(format!("/Helv {size} Tf 0 g")),
        };
        let area = Field { area, ..field(about) };
        read(form(false, vec![area]));
    }
    assert!(start.elapsed().as_secs() < 600, "{:?}", start.elapsed());
}

/// None of this makes sense, but the rest of the page has to open.
#[test]
fn odd_fields_do_no_harm() {
    let odd: Vec<(&str, Object)> = vec![
        ("V", 5.into()),
        ("V", vec![1.into(), Object::Null].into()),
        ("V", Object::Null),
        ("DA", Object::string_literal("((( /Helv Tf <<")),
        ("DA", Object::string_literal("/Helv -5 Tf 0 g")),
        ("DA", Object::string_literal("/Helv 100000000000 Tf 0 g")),
        ("DA", Object::string_literal("/Nothing 10 Tf")),
        ("DA", Object::string_literal("/Helv 10 Tf /Red g (a) (b) (c) rg")),
        ("DA", Object::string_literal("/Helv 10 Tf g 0 0 k 0 0 0 0 0 0 rg")),
        ("DA", 7.into()),
        ("Rect", vec![1.into()].into()),
        ("Rect", numbers(Rect::new(100.0, 100.0, 100.0, 100.0)).into()),
        ("Rect", numbers(Rect::new(250.0, 120.0, 100.0, 100.0)).into()),
        ("Rect", numbers(Rect::new(100.0, 100.0, 100.5, 100.5)).into()),
        ("Rect", numbers(Rect::new(-1e30, -1e30, 1e30, 1e30)).into()),
        ("Ff", (COMB | LINES | PASSWORD).into()),
        ("MaxLen", (-3).into()),
        ("Q", 99.into()),
        ("Q", Object::string_literal("x")),
        ("MK", dictionary! { "BG" => vec![1.into(), 2.into()], "BC" => 5, "R" => 45 }.into()),
        ("BS", dictionary! { "W" => -5, "D" => vec![0.into(), 0.into()], "S" => "D" }.into()),
        ("AP", dictionary! { "N" => 5 }.into()),
        ("AP", 5.into()),
        ("Opt", vec![1.into(), Object::Null, vec![].into()].into()),
        ("FT", "Nothing".into()),
        ("FT", 5.into()),
    ];
    for kind in ["Tx", "Ch"] {
        for flags in [0, COMB, LINES, MENU] {
            for (key, value) in &odd {
                let mut about = dictionary! { "V" => text("Jane Doe"), "FT" => kind, "Ff" => flags, "MaxLen" => 8 };
                about.set(*key, value.clone());
                let other =
                    Field { area: AREA.with_origin((100.0, 20.0)), ..field(dictionary! { "V" => text("Fine") }) };
                let source = read(form(true, vec![field(about), other]));
                assert!(words(&source).contains("Fine"), "{kind} {flags} {key} {value:?}");
                assert!(*key != "DA" || flags != 0 || words(&source).contains("Jane Doe"), "{kind} {value:?}");
                shown(&source);
            }
        }
    }
    // One that's part of itself.
    let mut doc = form(true, vec![field(dictionary! { "V" => text("Jane") })]);
    let fields = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_dict().unwrap().get(b"Fields").unwrap();
    let id = fields.as_array().unwrap()[0].as_reference().unwrap();
    doc.get_dictionary_mut(id).unwrap().set("Parent", id);
    assert_eq!(words(&read(doc)), "Jane");
}
