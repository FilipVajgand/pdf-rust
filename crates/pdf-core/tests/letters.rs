mod common;

use common::{Dice, PdfBuilder, bytes, for_each_real_file, to_unicode};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdf_core::{
    Letter, PageText, ShapeKind, Source, StreamKind,
    kurbo::{Point, Rect},
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn page_text(bytes: Vec<u8>) -> Arc<PageText> {
    let text = Source::from_bytes("test.pdf", bytes, None).unwrap().page_text(0);
    assert!(text.agrees, "the positions differ from the drawing");
    text
}

fn one_page(content: &str) -> Arc<PageText> {
    page_text(PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, content).build())
}

/// A page whose dictionary and resources the test can change.
fn page_with(content: &str, change: impl FnOnce(&mut Document, &mut Dictionary)) -> Arc<PageText> {
    let (doc, _) = PdfBuilder::new().font("F1", "Helvetica").page_with(612.0, 792.0, content, change).finish();
    page_text(bytes(doc))
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Each letter and where it starts on the page.
fn places(t: &PageText) -> Vec<(&str, f64, f64)> {
    let place = |l: &Letter| (round(l.origin().x), round(l.origin().y));
    t.letters.iter().map(|l| (l.text.as_str(), place(l).0, place(l).1)).collect()
}

fn editable(t: &PageText) -> String {
    t.letters.iter().filter(|l| l.editable).map(|l| l.text.as_str()).collect()
}

fn visible(t: &PageText) -> String {
    t.letters.iter().filter(|l| l.visible).map(|l| l.text.as_str()).collect()
}

fn form(doc: &mut Document, bbox: [i64; 4], extra: Dictionary, content: &str) -> ObjectId {
    let mut dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => bbox.map(Object::from).to_vec(),
    };
    dict.extend(&extra);
    doc.add_object(Stream::new(dict, content.as_bytes().to_vec()))
}

fn helvetica() -> Dictionary {
    dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" }
}

#[test]
fn positions_with_every_text_operator() {
    // Helvetica: A and B are 0.667 wide, F 0.611, a space 0.278.
    let t = one_page(
        "BT /F1 10 Tf 100 700 Td (AB) Tj 0 -20 TD (C) Tj T* (D) Tj (E) ' 3 1 (F G) \" 0 Tw 0 Tc
         1 0 0 1 50 500 Tm [(A) -1000 (B)] TJ
         2 Tc 50 Tz 5 Ts 1 0 0 1 50 480 Tm (AB) Tj 0 Tc 100 Tz 0 Ts
         2 0 0 2 10 400 Tm (AB) Tj ET",
    );
    let expected = [
        ("A", 100.0, 700.0),
        ("B", 106.67, 700.0),
        ("C", 100.0, 680.0),
        ("D", 100.0, 660.0),
        ("E", 100.0, 640.0),
        ("F", 100.0, 620.0),
        (" ", 107.11, 620.0),
        ("G", 113.89, 620.0),
        ("A", 50.0, 500.0),
        ("B", 66.67, 500.0),
        ("A", 50.0, 485.0),
        ("B", 54.34, 485.0),
        ("A", 10.0, 400.0),
        ("B", 23.34, 400.0),
    ];
    assert_eq!(places(&t), expected);
    assert_eq!(editable(&t), "ABCDEF GABABAB");

    let (first, space, narrow, big) = (&t.letters[0], &t.letters[6], &t.letters[10], &t.letters[12]);
    assert_eq!(first.matrix.as_coeffs(), [10.0, 0.0, 0.0, 10.0, 100.0, 700.0]);
    assert_eq!((round(first.advance), round(first.step)), (0.67, 0.67));
    // The space is 0.278 wide, plus 1 + 3 points of extra spacing at size 10.
    assert_eq!((round(space.advance), round(space.step)), (0.28, 0.68));
    assert_eq!(narrow.matrix.as_coeffs(), [5.0, 0.0, 0.0, 10.0, 50.0, 485.0]);
    assert_eq!(big.matrix.as_coeffs()[0], 20.0);

    // The place leads back to the bytes.
    let b = &t.letters[9];
    let stream = &t.streams[b.place.stream];
    let op = &stream.ops[b.place.op];
    assert_eq!(&stream.bytes[op.range.clone()], b"[(A) -1000 (B)] TJ");
    assert_eq!((b.place.item, b.place.start, b.place.len), (2, 0, 1));
    assert_eq!((t.letters[7].place.item, t.letters[7].place.start), (0, 2));
}

#[test]
fn letters_inside_nested_forms() {
    let t = page_with("q 2 0 0 2 100 100 cm /Outer Do Q /Outer Do", |doc, page| {
        // The inner form has no resources of its own, so it uses the ones around it.
        let inner = form(doc, [0, 0, 99, 99], dictionary! {}, "BT /F1 10 Tf 5 25 Td (deep) Tj ET");
        let resources = dictionary! {
            "Font" => dictionary! { "F1" => helvetica() }, "XObject" => dictionary! { "Inner" => inner },
        };
        let matrix: Vec<Object> = [1, 0, 0, 1, 10, 0].map(Object::from).to_vec();
        let extra = dictionary! { "Resources" => resources, "Matrix" => matrix };
        let outer = form(doc, [0, 0, 50, 60], extra, "BT /F1 10 Tf 5 5 Td (in) Tj ET /Inner Do");
        page.set("Resources", dictionary! { "XObject" => dictionary! { "Outer" => outer } });
    });
    let first = |text: &str, n: usize| t.letters.iter().filter(|l| l.text == text).nth(n).unwrap();
    assert_eq!(first("i", 0).matrix.as_coeffs(), [20.0, 0.0, 0.0, 20.0, 130.0, 110.0]);
    assert_eq!(first("d", 0).matrix.as_coeffs(), [20.0, 0.0, 0.0, 20.0, 130.0, 150.0]);
    assert_eq!(first("i", 1).matrix.as_coeffs(), [10.0, 0.0, 0.0, 10.0, 15.0, 5.0]);
    assert_eq!(editable(&t), "indeepindeep");

    let kinds: Vec<_> = t.streams.iter().map(|s| s.kind).collect();
    let [StreamKind::Page, a, b, c, d] = kinds[..] else { panic!("{kinds:?}") };
    let parent = |k| if let StreamKind::Form { parent, op, id } = k { (parent, op, id) } else { panic!("{k:?}") };
    assert_eq!((parent(a).0, parent(b).0, parent(c).0, parent(d).0), (0, 1, 0, 3));
    assert_eq!((parent(a).1, parent(c).1), (2, 4), "which instruction draws it");
    assert_eq!((parent(a).2, parent(b).2), (parent(c).2, parent(d).2), "the same forms again");
    // A form's area cuts off what's outside.
    let area = t.state_of(first("i", 0)).clip.unwrap();
    assert_eq!(area.bounds, Rect::new(120.0, 100.0, 220.0, 220.0));
    assert_eq!(Some(area), t.streams[1].start.clip);
}

#[test]
fn annotation_letters() {
    let t = page_with("BT /F1 10 Tf 72 700 Td (page) Tj ET", |doc, page| {
        let font = dictionary! { "Resources" => dictionary! { "Font" => dictionary! { "Helv" => helvetica() } } };
        let look = form(doc, [0, 0, 100, 20], font, "BT /Helv 10 Tf 2 5 Td (note) Tj ET");
        let note = |flags: i64| {
            dictionary! {
                "Type" => "Annot", "Subtype" => "FreeText", "F" => flags, "AP" => dictionary! { "N" => look },
                "Rect" => vec![200.into(), 300.into(), 400.into(), 340.into()],
            }
        };
        let (hidden, shown) = (doc.add_object(note(2)), doc.add_object(note(4)));
        page.set("Annots", vec![hidden.into(), shown.into()]);
    });
    assert_eq!(editable(&t), "pagenote");
    assert_eq!(t.letters[4].matrix.as_coeffs(), [20.0, 0.0, 0.0, 20.0, 204.0, 310.0]);
    let kind = t.streams[t.letters[4].place.stream].kind;
    assert!(matches!(kind, StreamKind::Annotation { index: 1, id: Some(_) }), "{kind:?}");
}

#[test]
fn scan_text_is_not_editable() {
    let t = one_page("BT /F1 10 Tf 3 Tr 72 700 Td (scanned) Tj 0 Tr 0 -20 Td (typed) Tj 7 Tr 0 -20 Td (cut) Tj ET");
    assert_eq!((editable(&t), visible(&t)), ("typed".into(), "typed".into()));
    assert_eq!(t.letters.len(), 15, "the others are still known");
}

#[test]
fn covered_text_is_not_editable() {
    let write = |text: &str| format!("0 g BT /F1 10 Tf 100 700 Td ({text}) Tj ET");
    let white_box = "1 g 95 695 60 20 re f";
    let t = one_page(&format!("{} {white_box} {}", write("old"), write("new")));
    assert_eq!((editable(&t), visible(&t)), ("new".into(), "new".into()));

    // The box only reaches the first letter, or lies elsewhere because it's cut off.
    let t = one_page(&format!("{} 1 g 95 695 11 20 re f", write("old")));
    assert_eq!(editable(&t), "ld");
    let t = one_page(&format!("{} q 0 0 50 50 re W n {white_box} Q", write("old")));
    assert_eq!(editable(&t), "old");

    // You can see through this one.
    let glass = page_with(&format!("{} /Half gs {white_box}", write("old")), |_, page| {
        let states = dictionary! { "Half" => dictionary! { "ca" => 0.5 } };
        let fonts = dictionary! { "F1" => helvetica() };
        page.set("Resources", dictionary! { "ExtGState" => states, "Font" => fonts });
    });
    assert_eq!(editable(&glass), "old");
}

#[test]
fn text_outside_its_clip_or_the_page_is_not_editable() {
    let t = one_page(
        "BT /F1 10 Tf 72 700 Td (on) Tj 0 200 Td (above the page) Tj ET
         q 0 0 50 50 re W n BT /F1 10 Tf 72 600 Td (cut away) Tj ET Q",
    );
    assert_eq!((editable(&t), visible(&t)), ("on".into(), "on".into()));
}

#[test]
fn hidden_layers_are_not_editable() {
    let content =
        "/OC /Off BDC BT /F1 10 Tf 72 700 Td (secret) Tj ET EMC /OC /On BDC BT /F1 10 Tf 72 700 Td (plain) Tj ET EMC";
    let mut layers = vec![];
    let builder = PdfBuilder::new().font("F1", "Helvetica").page_with(612.0, 792.0, content, |doc, page| {
        layers = ["Off", "On"]
            .map(|name| doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal(name) }))
            .to_vec();
        let names = dictionary! { "Off" => layers[0], "On" => layers[1] };
        page.set("Resources", dictionary! { "Properties" => names });
    });
    let root = builder.root;
    let (mut doc, _) = builder.finish();
    let all: Vec<Object> = layers.iter().map(|&l| l.into()).collect();
    let properties = dictionary! { "OCGs" => all, "D" => dictionary! { "OFF" => vec![layers[0].into()] } };
    doc.get_dictionary_mut(root).unwrap().set("OCProperties", properties);
    let t = page_text(bytes(doc));
    assert_eq!((editable(&t), visible(&t)), ("plain".into(), "plain".into()));
}

/// A font with two-byte codes that isn't stored in the file.
fn wide_font(doc: &mut Document, encoding: &str, readings: &[(&str, &str)]) -> ObjectId {
    let descendant = dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Nowhere", "DW" => 500,
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
    };
    let descendant = doc.add_object(descendant);
    let mut font = dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Nowhere", "Encoding" => encoding,
        "DescendantFonts" => vec![descendant.into()],
    };
    if !readings.is_empty() {
        font.set("ToUnicode", to_unicode(doc, readings));
    }
    doc.add_object(font)
}

fn with_font(content: &str, make: impl FnOnce(&mut Document) -> ObjectId) -> Arc<PageText> {
    page_with(content, |doc, page| {
        let font = make(doc);
        page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => helvetica(), "W" => font } });
    })
}

#[test]
fn unreadable_font_is_not_editable() {
    let content = "BT /W 10 Tf 72 700 Td <00240025> Tj /F1 10 Tf (plain) Tj ET";
    let t = with_font(content, |doc| wide_font(doc, "Identity-H", &[]));
    assert_eq!((editable(&t), visible(&t)), ("plain".into(), "plain".into()));
    assert_eq!(places(&t)[2], ("p", 82.0, 700.0), "the unreadable letters still take up room");
    assert!(t.letters[0].visible && t.letters[0].text.is_empty());

    let readable = with_font(content, |doc| wide_font(doc, "Identity-H", &[("0024", "ő"), ("0025", "fi")]));
    assert_eq!(editable(&readable), "őfiplain");
    assert_eq!(readable.letters[1].text, "fi", "one letter shape can stand for two characters");
    // Symbols from a private range mean nothing outside their own font.
    let symbols = with_font(content, |doc| wide_font(doc, "Identity-H", &[("0024", "\u{E001}"), ("0025", "\u{7}")]));
    assert_eq!(editable(&symbols), "plain");
}

#[test]
fn stored_characters_become_the_ones_people_type() {
    let read = |stored: &str| {
        let content = "BT /W 10 Tf 72 700 Td <0024> Tj ET";
        editable(&with_font(content, |doc| wide_font(doc, "Identity-H", &[("0024", stored)])))
    };
    let stored = ["\u{A0}", "\n", "\t", "\u{2028}", "\u{AD}", "\u{FB01}", "\u{FB03}", "\u{F0DE}", "\u{F0DF}", "é"];
    assert_eq!(stored.map(read), [" ", " ", " ", " ", "-", "fi", "ffi", "fi", "fl", "é"]);
}

#[test]
fn other_writing_directions_are_not_editable() {
    let content = "BT /W 10 Tf 72 700 Td <00240025> Tj ET BT /F1 10 Tf 72 600 Td (plain) Tj ET";
    for reading in ["א", "ع", "ह", "ไ"] {
        let t = with_font(content, |doc| wide_font(doc, "Identity-H", &[("0024", reading), ("0025", "a")]));
        assert_eq!(editable(&t), "aplain", "{reading}");
    }
    let t = with_font(content, |doc| wide_font(doc, "Identity-V", &[("0024", "日"), ("0025", "本")]));
    assert_eq!((editable(&t), visible(&t)), ("plain".into(), "日本plain".into()));
    // Chinese and Japanese in rows are fine.
    let t = with_font(content, |doc| wide_font(doc, "Identity-H", &[("0024", "日"), ("0025", "本")]));
    assert_eq!(editable(&t), "日本plain");
}

#[test]
fn colour_clip_and_the_instructions_behind_them() {
    let t = one_page(
        "/F1 10 Tf 0.2 0.4 0.6 rg q 50 650 200 100 re W n BT 100 700 Td (A) Tj ET Q
         /DeviceCMYK cs 0 1 1 0 scn 1 w BT 100 600 Td (B) Tj ET
         q 0 0 300 300 re 100 100 50 50 re W n BT 100 200 Td (C) Tj ET Q",
    );
    let [a, b, c] = &t.letters[..] else { panic!() };
    assert_eq!(a.color, Some([51, 102, 153, 255]));
    let settings = |l: &Letter| {
        let all: Vec<_> = t.state_of(l).settings.iter().map(|s| String::from_utf8_lossy(&s.bytes)).collect();
        all.join(" ")
    };
    assert_eq!(settings(a), "0.2 0.4 0.6 rg");
    assert_eq!(settings(b), "/DeviceCMYK cs 0 1 1 0 scn 1 w");
    let clip = t.state_of(a).clip.unwrap();
    assert_eq!((clip.bounds, clip.exact), (Rect::new(50.0, 650.0, 250.0, 750.0), true));
    assert_eq!(t.state_of(b).clip, None);
    assert_eq!(t.state_of(c).clip.unwrap().bounds, Rect::new(0.0, 0.0, 300.0, 300.0));
    assert!(!t.state_of(c).clip.unwrap().exact, "two boxes at once aren't one box");
}

#[test]
fn lines_and_boxes() {
    let t = one_page(
        "72 698 60 0.5 re f 2 w 100 500 m 200 500 l S
         q 0 1 -1 0 300 300 cm 10 0 50 20 re S Q
         10 10 m 20 10 l 20 30 l 10 30 l h 40 40 5 5 re B*
         50 50 m 60 60 70 80 90 90 c S 1 1 5 5 re n",
    );
    let found: Vec<_> = t.shapes.iter().map(|s| (s.kind, s.bounds())).collect();
    let expected = [
        (ShapeKind::Fill, Rect::new(72.0, 698.0, 132.0, 698.5)),
        (ShapeKind::Line, Rect::new(100.0, 499.0, 200.0, 501.0)),
        (ShapeKind::Frame, Rect::new(280.0, 310.0, 300.0, 360.0)),
        (ShapeKind::Fill, Rect::new(10.0, 10.0, 20.0, 30.0)),
        (ShapeKind::Fill, Rect::new(40.0, 40.0, 45.0, 45.0)),
    ];
    assert_eq!(found, expected);
    let text = |n: usize| {
        let (shape, stream) = (&t.shapes[n], &t.streams[t.shapes[n].stream]);
        let (first, last) = (&stream.ops[shape.ops.start], &stream.ops[shape.ops.end - 1]);
        String::from_utf8_lossy(&stream.bytes[first.range.start..last.range.end]).into_owned()
    };
    assert_eq!((text(0).as_str(), text(1).as_str()), ("72 698 60 0.5 re", "100 500 m 200 500 l"));
    assert_eq!((text(3).as_str(), text(4).as_str()), ("10 10 m 20 10 l 20 30 l 10 30 l h", "40 40 5 5 re"));
    assert_eq!(t.shapes[1].corners[0], Point::new(100.0, 501.0));
}

#[test]
fn a_form_that_draws_itself_stops() {
    let builder = PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, "/Loop Do");
    let (mut doc, pages) = builder.finish();
    let looped = doc.new_object_id();
    let resources = dictionary! {
        "XObject" => dictionary! { "Loop" => looped }, "Font" => dictionary! { "F1" => helvetica() },
    };
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
        "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    };
    doc.objects.insert(looped, Stream::new(dict, b"BT /F1 9 Tf 9 9 Td (x) Tj ET /Loop Do".to_vec()).into());
    let page = doc.get_dictionary_mut(pages[0]).unwrap();
    page.set("Resources", dictionary! { "XObject" => dictionary! { "Loop" => looped } });
    assert_eq!(places(&page_text(bytes(doc))), [("x", 9.0, 9.0)]);
}

/// Random but valid instructions, to compare my reading of them with the drawing engine's.
fn random_content(dice: &mut Dice) -> Vec<String> {
    let one = |_| {
        let mut n = |from: i32, to: i32| from + dice.roll((to - from) as usize) as i32;
        let (x, y, small) = (n(0, 600), n(0, 780), n(-3, 12));
        let (scale, skew) = (["1", "0.5", "-1", "2", "0.01"][n(0, 5) as usize], n(-1, 2));
        match n(0, 36) {
            0 | 1 => "BT".into(),
            2 | 3 => "ET".into(),
            4 | 5 => "q".into(),
            6 | 7 => "Q".into(),
            8 | 9 => format!("/F1 {small} Tf"),
            10 => "/F2 8 Tf".into(),
            11 => "/Missing 9 Tf".into(),
            12 => "/W 11 Tf <00240025> Tj".into(),
            13 => "/T3 10 Tf (ab) Tj".into(),
            14 => format!("{x} {y} Td"),
            15 => format!("{small} -7 TD"),
            16 => format!("{scale} {skew} 0 {scale} {x} {y} Tm"),
            17 => "T*".into(),
            18 | 19 => "(some Text) Tj".into(),
            20 => "[(A) 120.5 (V a) -300 (\\351)] TJ".into(),
            21 => "(next line) '".into(),
            22 => format!("{small} 0.5 (spaced out) \""),
            23 => format!("{small} Tc"),
            24 => format!("{small} Tw"),
            25 => format!("{} Tz", small * 20),
            26 => format!("{small} TL"),
            27 => format!("{small} Ts"),
            28 | 29 => format!("{} Tr", small.rem_euclid(8)),
            30 => format!("{scale} 0 {skew} 1 {small} {small} cm"),
            31 => format!("{x} {y} 100 50 re {}", ["W n", "f", "S", "W* f", "h"][small.rem_euclid(5) as usize]),
            32 => "/State gs".into(),
            33 => "/Form Do".into(),
            34 => "/OC /Off BDC (secret) Tj EMC".into(),
            _ => "EMC (x) Tj /Tag BMC 1 2 3 Td 5 Tj".into(),
        }
    };
    (0..80).map(one).collect()
}

/// A page with every kind of font, a layer that's off, and a drawing with its own instructions.
fn odd_page(page: &str, inside: &str, vertical: bool, own_resources: bool) -> Vec<u8> {
    let mut layer = (0, 0);
    let builder = PdfBuilder::new().page_with(612.0, 792.0, page, |doc, page| {
        let second = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => "Times-Roman", "FirstChar" => 65,
            "LastChar" => 67, "Widths" => vec![700.into(), 650.into(), 600.into()],
        });
        let shape = doc.add_object(Stream::new(dictionary! {}, b"500 0 0 0 500 500 d1 0 0 400 400 re f".to_vec()));
        let drawn = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "FirstChar" => 97, "LastChar" => 98,
            "FontBBox" => vec![0.into(), 0.into(), 500.into(), 500.into()], "Widths" => vec![500.into(), 400.into()],
            "FontMatrix" => vec![Object::Real(0.002), 0.into(), 0.into(), Object::Real(0.002), 0.into(), 0.into()],
            "CharProcs" => dictionary! { "a" => shape, "b" => shape },
            "Encoding" => dictionary! { "Differences" => vec![97.into(), "a".into(), "b".into()] },
        });
        let wide = wide_font(doc, if vertical { "Identity-V" } else { "Identity-H" }, &[("0024", "x")]);
        layer = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Off") });
        let mut resources = dictionary! {
            "Font" => dictionary! { "F1" => helvetica(), "F2" => second, "T3" => drawn, "W" => wide },
            "ExtGState" => dictionary! { "State" => dictionary! { "Font" => vec![second.into(), 7.into()], "LW" => 2 } },
            "Properties" => dictionary! { "Off" => layer },
        };
        let own = if own_resources { dictionary! { "Resources" => resources.clone() } } else { dictionary! {} };
        let inner = form(doc, [0, 0, 612, 792], own, inside);
        resources.set("XObject", dictionary! { "Form" => inner });
        page.set("Resources", resources);
    });
    let root = builder.root;
    let (mut doc, _) = builder.finish();
    let properties = dictionary! { "OCGs" => vec![layer.into()], "D" => dictionary! { "OFF" => vec![layer.into()] } };
    doc.get_dictionary_mut(root).unwrap().set("OCProperties", properties);
    bytes(doc)
}

#[test]
fn agrees_with_the_drawing_engine_on_random_pages() {
    let mut dice = Dice(0x9E3779B97F4A7C15);
    let mut letters = 0;
    for round in 0..400 {
        let mut lists = [random_content(&mut dice), random_content(&mut dice)];
        let (vertical, own) = (dice.roll(2) == 0, dice.roll(2) == 0);
        let read = |lists: &[Vec<String>; 2]| {
            let file = odd_page(&lists[0].join(" "), &lists[1].join(" ").replace("/Form Do", ""), vertical, own);
            Source::from_bytes("random.pdf", file, None).unwrap().page_text(0)
        };
        let text = read(&lists);
        if !text.agrees {
            // Leave out whatever doesn't matter, so that what's left shows the cause.
            for list in 0..2 {
                for i in (0..lists[list].len()).rev() {
                    let removed = lists[list].remove(i);
                    if read(&lists).agrees {
                        lists[list].insert(i, removed);
                    }
                }
            }
            panic!("round {round}: page {:?}, form {:?}, vertical {vertical}, own {own}", lists[0], lists[1]);
        }
        letters += text.letters.len();
    }
    assert!(letters > 50_000, "only {letters} letters");
}

#[test]
fn agrees_on_all_test_files() {
    #[derive(Default)]
    struct Totals {
        pages: usize,
        letters: usize,
        editable: usize,
        time: Duration,
        slowest: (Duration, String),
    }
    let totals = Mutex::new(Totals::default());
    for_each_real_file(|name, bytes| {
        let Ok(source) = Source::from_bytes(name, bytes, None) else { return Ok(()) };
        for index in 0..source.page_ids.len() {
            let start = Instant::now();
            let text = source.page_text(index);
            let took = start.elapsed();
            if !text.agrees {
                return Err(format!("page {} differs from the drawing", index + 1));
            }
            let mut t = totals.lock().unwrap();
            t.pages += 1;
            t.letters += text.letters.len();
            t.editable += text.letters.iter().filter(|l| l.editable).count();
            t.time += took;
            if took > t.slowest.0 {
                t.slowest = (took, format!("{name}, page {}", index + 1));
            }
        }
        Ok(())
    });
    let t = totals.into_inner().unwrap();
    let average = t.time / t.pages.max(1) as u32;
    println!("{} pages, {} letters, {} editable, {average:?} a page", t.pages, t.letters, t.editable);
    println!("slowest: {:?} for {}", t.slowest.0, t.slowest.1);
}
