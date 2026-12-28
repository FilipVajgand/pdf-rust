//! What changed text does to the page: the new text is there, and nothing else moves.

mod common;

use common::{PdfBuilder, editing::*, for_each_real_file, pixel, poppler_text, text_page};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Color, Document, Edit, FontUse, PageFonts, PageText, Source, Style, TextBox, draw, installed,
    kurbo::{Affine, Vec2},
    layout, to_bytes,
};
use std::collections::HashSet;

#[test]
fn one_becomes_twelve_december() {
    for (file, start, old, new) in [
        ("chrome-letter.pdf", "Signed on 1", "1 December", "12 December"),
        ("chrome-letter.pdf", "This agreement", "1 December", "12 December"),
        ("chrome-ticket.pdf", "1 December", "1 December", "12 December"),
        ("chrome-ticket.pdf", "Please be at", "1 December", "12 December"),
        ("macos-invoice.pdf", "1 December", "1 December", "12 December"),
    ] {
        let o = open(sample(file));
        let before = o.boxed(start);
        let mut b = before.clone();
        change(&o.f, &mut b, old, new);
        let saved = check(&o, &before, &b).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(text_of(&saved, 0).contains(new), "{file}: {}", text_of(&saved, 0));
        // A line stays one line.
        assert_eq!(layout(&b, &o.f).lines.len(), layout(&before, &o.f).lines.len(), "{file}");
    }
}

#[test]
fn neighbours_in_same_instruction_stay() {
    for content in [
        "BT /F1 12 Tf 50 100 Td [(Date: 1 Dec) -9000 (Seat 14C) -9000 (Gate B)] TJ (, open) Tj ET",
        "BT /F1 12 Tf 2 Tc 4 Tw 90 Tz 20 TL 50 100 Td (Date: 1 Dec                         Seat 14C) Tj T* (Gate B) Tj ET",
        "BT /F1 12 Tf 20 TL 50 100 Td (Date: 1 Dec) ' (Seat 14C) ' 3 1 (Gate B) \" ET",
    ] {
        let o = open(PdfBuilder::new().font("F1", "Helvetica").page(500.0, 200.0, content).build());
        for (start, old, new) in
            [("Date", "1", "12"), ("Seat", "14C", "7"), ("Gate", "B", "B27 or C3"), ("Date", "Date: ", "")]
        {
            let before = o.boxed(start);
            let mut b = before.clone();
            change(&o.f, &mut b, old, new);
            check(&o, &before, &b).unwrap_or_else(|e| panic!("{start} in {content}: {e}"));
        }
    }
}

#[test]
fn clipped_text_is_not_cut() {
    for content in [
        // Cut to its table cell.
        "q 48 90 72 20 re W n BT /F1 12 Tf 50 95 Td (1 December) Tj ET Q BT /F1 12 Tf 300 95 Td (Next) Tj ET",
        // Two of them, and a colour that's only set inside.
        "q 0 0 300 200 re W n q 48 90 72 20 re W n 1 0 0 rg BT /F1 12 Tf 50 95 Td (1 December) Tj ET Q 0 1 0 rg \
         BT /F1 12 Tf 300 95 Td (Next) Tj ET Q",
        // Nothing ends it.
        "48 90 72 20 re W n 0 0 1 rg BT /F1 12 Tf 50 95 Td (1 December) Tj ET",
        // In a changed coordinate system.
        "q 48 90 72 20 re W n 2 0 0 2 0 0 cm .5 g BT /F1 6 Tf 25 47.5 Td (1 December) Tj ET Q",
    ] {
        let o = open(PdfBuilder::new().font("F1", "Helvetica").page(500.0, 200.0, content).build());
        let before = o.boxed("1 Dec");
        let mut b = before.clone();
        change(&o.f, &mut b, "1 December", "12 December 2026, noon");
        check(&o, &before, &b).unwrap_or_else(|e| panic!("{content}: {e}"));
        // All of it can be seen, in the colour it had.
        let t = Source::from_bytes("saved.pdf", to_bytes(&o.put(&b)).unwrap(), None).unwrap().page_text(0);
        let color = o.f.text().letters[0].color;
        let new: Vec<_> = t.letters.iter().filter(|l| l.text == "n" || l.text == "6").collect();
        assert_eq!(new.len(), 3, "{content}");
        assert!(new.iter().all(|l| l.visible && l.color == color), "{content}: {new:?}");
    }
}

#[test]
fn every_line_has_its_own_clip() {
    let lines = ["Please arrive at the airport at", "least two hours before your", "flight leaves."];
    let line = |(i, text): (usize, &&str)| {
        let y = 150 - 14 * i as i32;
        format!("q 48 {} 180 14 re W n BT /F1 12 Tf 50 {y} Td ({text}) Tj ET Q\n", y - 4)
    };
    let o = page(&lines.iter().enumerate().map(line).collect::<String>());
    let before = o.boxed("Please");
    assert_eq!(before.from.as_ref().unwrap().lines.len(), 3);
    for (old, new) in [("arrive", "be there"), ("two", "three or four"), ("flight", "aeroplane"), ("Please", "")] {
        let mut b = before.clone();
        change(&o.f, &mut b, old, new);
        check(&o, &before, &b).unwrap_or_else(|e| panic!("{new}: {e}"));
    }
}

/// Two pages that share a header, which is a drawing of its own.
fn shared_header() -> Vec<u8> {
    let mut header = None;
    let mut b = PdfBuilder::new().font("F1", "Helvetica");
    for n in 1..=2 {
        let content = format!("q 1 0 0 1 10 20 cm /Head Do Q BT /F1 12 Tf 50 50 Td (Page {n}) Tj ET");
        b = b.page_with(400.0, 200.0, &content, |doc, page| {
            let font = dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Times-Roman", "Encoding" => "WinAnsiEncoding",
            };
            let id = *header.get_or_insert_with(|| {
                let resources = dictionary! { "Font" => dictionary! { "F1" => font.clone() } };
                let dict = dictionary! {
                    "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
                    "BBox" => vec![0.into(), 0.into(), 130.into(), 200.into()],
                };
                doc.add_object(Stream::new(dict, b"0 0 1 rg BT /F1 14 Tf 40 130 Td (Signed on 1) Tj ET".to_vec()))
            });
            let helvetica = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
            page.set(
                "Resources",
                dictionary! { "XObject" => dictionary! { "Head" => id }, "Font" => dictionary! { "F1" => helvetica } },
            );
        });
    }
    b.build()
}

#[test]
fn shared_header_changes_on_one_page_only() {
    let o = open(shared_header());
    let before = o.boxed("Signed on 1");
    let mut b = before.clone();
    // This also makes it too wide for the drawing it's in.
    change(&o.f, &mut b, "on 1", "on 12 December");
    let saved = check(&o, &before, &b).unwrap();
    assert!(text_of(&saved, 0).contains("Signed on 12 December\n"), "{}", text_of(&saved, 0));
    assert!(text_of(&saved, 1).contains("Signed on 1\n"), "{}", text_of(&saved, 1));
    let t = saved.page_text(0);
    assert!(t.letters.iter().all(|l| l.visible), "{:?}", t.letters);
    let blue = t.letters.iter().filter(|l| l.color == Some([0, 0, 255, 255])).count();
    assert_eq!(blue, "Signed on 12 December".len());
}

/// A page with things that other editors lose: a gradient, letters that are drawings, see-through text.
fn colourful() -> Vec<u8> {
    let content = "q 20 20 100 50 re W n /Sh sh Q BT /T3 20 Tf 150 40 Td (AAA) Tj ET \
                   /Pattern cs /P1 scn BT /F1 30 Tf 50 100 Td (Gradient) Tj ET \
                   0 g /Half gs BT /F1 12 Tf 250 100 Td (Half 1 there) Tj ET /Full gs \
                   1 0 0 RG 0.5 w 2 Tr 0 0 1 rg BT /F1 20 Tf 50 150 Td (Both) Tj ET 0 Tr \
                   0 g BT /F1 12 Tf 250 150 Td (Plain 1 text) Tj ET";
    let page = PdfBuilder::new().page_with(400.0, 200.0, content, |doc, page| {
        let helvetica = dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
        };
        let a =
            doc.add_object(Stream::new(Dictionary::new(), b"600 0 0 0 500 700 d1 0 0 m 250 700 l 500 0 l f".to_vec()));
        let type3 = dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "FirstChar" => 65, "LastChar" => 65,
            "FontBBox" => vec![0.into(), 0.into(), 600.into(), 700.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "Widths" => vec![600.into()], "CharProcs" => dictionary! { "A" => a },
            "Encoding" => dictionary! { "Differences" => vec![65.into(), "A".into()] },
        };
        let numbers = |n: &[f64]| n.iter().map(|&n| Object::from(n)).collect::<Vec<_>>();
        let shading = dictionary! {
            "ShadingType" => 2, "ColorSpace" => "DeviceRGB", "Coords" => numbers(&[20.0, 0.0, 220.0, 0.0]),
            "Extend" => vec![true.into(), true.into()],
            "Function" => dictionary! {
                "FunctionType" => 2, "Domain" => numbers(&[0.0, 1.0]), "N" => 1,
                "C0" => numbers(&[1.0, 0.0, 0.0]), "C1" => numbers(&[0.0, 0.0, 1.0]),
            },
        };
        page.set("Resources", dictionary! {
            "Font" => dictionary! { "F1" => helvetica, "T3" => type3 },
            "Shading" => dictionary! { "Sh" => shading.clone() },
            "Pattern" => dictionary! { "P1" => dictionary! { "PatternType" => 2, "Shading" => shading } },
            "ExtGState" => dictionary! { "Half" => dictionary! { "ca" => 0.5 }, "Full" => dictionary! { "ca" => 1.0 } },
        });
    });
    page.build()
}

#[test]
fn gradient_and_type3_survive() {
    let o = open(colourful());
    for (start, old, new) in
        [("Plain", "1", "12"), ("Half", "1", "12"), ("Gradient", "ad", "a"), ("Both", "o", "oo"), ("AAA", "A", "AA")]
    {
        let before = o.boxed(start);
        let mut b = before.clone();
        change(&o.f, &mut b, old, new);
        let saved = check(&o, &before, &b).unwrap_or_else(|e| panic!("{start}: {e}"));
        // The changed text looks like it did: same colours, and nothing else is in another one.
        let count = |t: &PageText| {
            let mut colors: Vec<_> = t.letters.iter().filter(|l| l.text != " ").map(|l| l.color).collect();
            colors.sort();
            colors.dedup();
            colors
        };
        assert_eq!(count(&saved.page_text(0)), count(o.f.text()), "{start}");
    }
}

fn arial(size: f64) -> Style {
    Style {
        font: FontUse::Installed(installed().by_name("ArialMT", false, false).unwrap()),
        size,
        stretch: 1.0,
        slant: 0.0,
        rise: 0.0,
        spacing: 0.0,
        color: Color::Rgb([200, 0, 0]),
        copies: vec![],
        marks: vec![],
    }
}

/// A new box with its first line at this place.
fn new_box(f: &PageFonts, x: f64, y: f64, text: &str) -> TextBox {
    let mut b = TextBox::new(Affine::new([1.0, 0.0, 0.0, -1.0, x, y]), arial(12.0), None);
    f.type_in(&mut b, 0..0, text, None);
    b
}

#[test]
fn unbalanced_page_still_places_text() {
    for content in [
        "BT /F1 12 Tf 50 100 Td (Plain) Tj ET",
        "2 0 0 2 10 10 cm 0 1 0 rg BT /F1 12 Tf 50 60 Td (Scaled) Tj ET",
        "q 2 0 0 2 10 10 cm q 0.5 0 0 0.5 0 0 cm 0 0 20 20 re W n BT /F1 12 Tf 50 60 Td (Open) Tj",
        "1 0 0 1 30 30 cm Q Q BT /F1 12 Tf 50 60 Td (Extra) Tj ET q",
        "BT /F1 12 Tf 3 Tr 5 Tc 50 Tz 50 100 Td (Hidden) Tj ET",
    ] {
        let o = open(PdfBuilder::new().font("F1", "Helvetica").page(300.0, 200.0, content).build());
        let b = new_box(&o.f, 100.0, 150.0, "New Őry text");
        let d = o.put(&b);
        let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
        let mut wanted = seen(o.f.text());
        wanted.extend(expected(&b, &o.f));
        compare(seen(&saved.page_text(0)), wanted).unwrap_or_else(|e| panic!("{content}: {e}"));
        let t = saved.page_text(0);
        assert!(t.letters.iter().rev().take(12).all(|l| l.color == Some([200, 0, 0, 255])), "{content}");
        let picture = |d: &Document| draw(&d.pages[0], SCALE as f32, None).unwrap();
        same_outside(&picture(&o.d), &picture(&d), &d.pages[0], &[area(&b, &o.f)]).unwrap();
    }
}

#[test]
fn old_text_is_gone_from_every_object() {
    // The same words are also kept for people who listen to the page, and for copying.
    let content = "BT /F1 12 Tf 50 150 Td (Public) Tj ET \
                   /Span <</ActualText (Secret name) /MCID 3>> BDC BT /F1 12 Tf 50 100 Td (Secret name) Tj ET EMC \
                   /Span /Said BDC BT /F1 12 Tf 50 50 Td (Hidden name) Tj ET EMC";
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(300.0, 200.0, content, |doc, page| {
        let said = doc.add_object(dictionary! { "ActualText" => Object::string_literal("Hidden name"), "Lang" => Object::string_literal("en") });
        let helvetica = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        page.set("Resources", dictionary! {
            "Properties" => dictionary! { "Said" => said }, "Font" => dictionary! { "F1" => helvetica },
        });
    });
    let o = open(page.build());
    let mut d = o.d.clone();
    for start in ["Secret", "Hidden"] {
        let before = o.boxed(start);
        let mut b = before.clone();
        change(&o.f, &mut b, start, "Someone's");
        check(&o, &before, &b).unwrap();
        d.set_edit(o.ids[0], None, Some(Edit::Text(b)));
    }
    let bytes = to_bytes(&d).unwrap();
    let file = lopdf::Document::load_mem(&bytes).unwrap();
    let mut all = vec![];
    for object in file.objects.values() {
        all.extend(format!("{object:?}").into_bytes());
        if let Ok(stream) = object.as_stream() {
            all.extend(stream.decompressed_content().unwrap_or_else(|_| stream.content.clone()));
        }
    }
    let has = |word: &str| all.windows(word.len()).any(|w| w == word.as_bytes());
    assert!(has("Public") && has("MCID"));
    assert!(!has("Secret") && !has("Hidden"));
    assert_eq!(
        poppler_text(&bytes).unwrap().split_whitespace().collect::<Vec<_>>(),
        ["Public", "Someone's", "name", "Someone's", "name"]
    );
}

#[test]
fn deleting_a_box() {
    for (file, start) in [
        ("chrome-ticket.pdf", "Boarding pass"),
        ("chrome-letter.pdf", "This agreement"),
        ("macos-invoice.pdf", "Sunny Side Studio"),
    ] {
        let o = open(sample(file));
        let before = o.boxed(start);
        let mut b = before.clone();
        o.f.type_in(&mut b, 0..before.chars.len(), "", None);
        let saved = check(&o, &before, &b).unwrap_or_else(|e| panic!("{file}: {e}"));
        let count = |text: String| text.matches(start).count();
        assert_eq!(count(text_of(&saved, 0)) + 1, count(text_of(&o.d.pages[0].source, 0)), "{file}");
    }
}

#[test]
fn moving_a_box() {
    for (file, start) in
        [("chrome-ticket.pdf", "José"), ("chrome-letter.pdf", "This agreement"), ("macos-invoice.pdf", "Invoice")]
    {
        let o = open(sample(file));
        let before = o.boxed(start);
        let mut b = before.clone();
        b.frame = Affine::translate(Vec2::new(35.0, -20.0)) * b.frame;
        check(&o, &before, &b).unwrap_or_else(|e| panic!("{file}: {e}"));
        // Turned, too.
        b.frame *= Affine::rotate(0.4);
        check(&o, &before, &b).unwrap_or_else(|e| panic!("{file}, turned: {e}"));
    }
}

#[test]
fn unchanged_boxes_change_nothing() {
    let o = open(sample("chrome-ticket.pdf"));
    let b = o.boxed("José");
    let d = o.put(&b);
    assert_eq!(draw(&d.pages[0], 2.0, None).unwrap().bgra, draw(&o.d.pages[0], 2.0, None).unwrap().bgra);
    assert_eq!(to_bytes(&d).unwrap().len(), to_bytes(&o.d).unwrap().len());
}

#[test]
fn several_boxes_at_once() {
    let mut o = open(sample("chrome-ticket.pdf"));
    let id = o.ids[0];
    let mut wanted = vec![];
    for (start, old, new) in
        [("1 December", "1", "12"), ("José", "José", "Zoé"), ("14C", "C", "D"), ("Total", "Total", "Σ")]
    {
        let mut b = o.boxed(start);
        change(&o.f, &mut b, old, new);
        assert_eq!(o.d.set_edit(id, None, Some(Edit::Text(b.clone()))), wanted.len());
        wanted.push(b);
    }
    // One of them changes again, and one goes back to how it was.
    let first = wanted[0].chars.len();
    o.f.type_in(&mut wanted[0], first..first, " 8 pm", None);
    assert_eq!(o.d.set_edit(id, Some(0), Some(Edit::Text(wanted[0].clone()))), 0);
    o.d.set_edit(id, Some(2), None);
    let saved = Source::from_bytes("saved.pdf", to_bytes(&o.d).unwrap(), None).unwrap();
    let text = text_of(&saved, 0);
    for line in ["12 December 2026 8 pm", "Zoé Müller-Őry", "14C", "Σ"] {
        assert!(text.contains(line), "{line:?} isn't in {text}");
    }
    assert!(!text.contains("José") && !text.contains("14D"));
}

#[test]
fn edits_stay_with_their_page() {
    // The same page twice, changed differently, and both turned.
    let mut o = open(sample("chrome-ticket.pdf"));
    let source = o.d.pages[0].source.clone();
    let again = o.d.insert(1, &source);
    for (id, new) in [(o.ids[0], "12"), (again[0], "31")] {
        let mut b = o.boxed("1 December");
        change(&o.f, &mut b, "1", new);
        o.d.set_edit(id, None, Some(Edit::Text(b)));
    }
    o.d.rotate(&[o.ids[0], again[0]], 1);
    let bytes = to_bytes(&o.d).unwrap();
    let saved = Source::from_bytes("saved.pdf", bytes.clone(), None).unwrap();
    for (page, date) in [(0, "12 December 2026"), (1, "31 December 2026")] {
        let t = saved.page_text(page);
        assert!(t.blocks().iter().any(|b| TextBox::from_block(&t, b).text() == date), "{date}");
    }
    // Pictures and fonts are in the file once.
    assert!(bytes.len() < to_bytes(&open(sample("chrome-ticket.pdf")).d).unwrap().len() * 13 / 10);
}

#[test]
fn other_programs_read_the_new_text() {
    let o = open(sample("chrome-letter.pdf"));
    let mut b = o.boxed("Signed on 1");
    change(&o.f, &mut b, "1 December 2026 in Paris", "19 October 2027 in Győr");
    let text = poppler_text(&to_bytes(&o.put(&b)).unwrap()).unwrap();
    assert!(text.contains("Signed on 19 October 2027 in Győr"), "{text}");
    assert!(!text.contains("Paris"));
}

#[test]
fn simple_pages_stay_simple() {
    let o = open(PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, &text_page("Call 1 now")).build());
    let mut b = o.boxed("Call");
    change(&o.f, &mut b, "1", "12");
    let file = lopdf::Document::load_mem(&to_bytes(&o.put(&b)).unwrap()).unwrap();
    let content = String::from_utf8(file.get_page_content(file.page_iter().next().unwrap())).unwrap();
    // "Call 1" is still the original instruction, and the rest follows in one piece.
    assert!(content.contains("(Call 1)") && content.contains("(2 now)") && content.len() < 160, "{content}");
}

#[test]
fn next_cell_does_not_cover_longer_text() {
    // Each cell's background is painted right before its text.
    let o = page(
        "0.9 g 40 90 80 20 re f 0 g BT /F1 12 Tf 50 95 Td (1 December) Tj ET \
         0.8 g 120 90 80 20 re f 0 0 1 rg BT /F1 12 Tf 190 95 Td (B) Tj ET",
    );
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 December 2026");
    let saved = check(&o, &before, &b).unwrap();
    assert!(visible(&saved, "12 December 2026"), "{}", text_of(&saved, 0));
    // Moved below something, it still ends up above it.
    let mut b = before.clone();
    b.frame = Affine::translate(Vec2::new(75.0, 0.0)) * b.frame;
    assert!(visible(&check(&o, &before, &b).unwrap(), "1 December"));
}

#[test]
fn marked_words_do_not_cover_the_words_before() {
    let o = page(
        "BT /F1 12 Tf 50 95 Td (Call 1) Tj ET 1 1 0 rg 82 92 60 14 re f \
         0 0 1 rg BT /F1 12 Tf 84 95 Td (Jane now) Tj ET",
    );
    let before = o.boxed("Call 1");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "2 or 3 or 4 or 5");
    let saved = check(&o, &before, &b).unwrap();
    assert!(visible(&saved, "Call 2 or 3 or 4 or 5 Jane now"), "{}", text_of(&saved, 0));
}

#[test]
fn sections_inside_text_stay_whole() {
    let o = page(
        "BT /F1 12 Tf 50 100 Td /P <</MCID 0>> BDC (On 1 December ) Tj /Span <</Lang (en)>> BDC (we fly) Tj EMC \
         ( home) Tj EMC ET",
    );
    let before = o.boxed("On 1");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "12");
    check(&o, &before, &b).unwrap();
    let file = lopdf::Document::load_mem(&to_bytes(&o.put(&b)).unwrap()).unwrap();
    let content = file.get_page_content(file.page_iter().next().unwrap());
    // Sections and pieces of text never overlap halfway.
    let mut open = vec![];
    for op in pdf_core::content::read(&content) {
        match op.name(&content) {
            name @ (b"BT" | b"BDC" | b"q") => open.push(name.to_vec()),
            b"ET" => assert_eq!(open.pop().unwrap(), b"BT"),
            b"EMC" => assert_eq!(open.pop().unwrap(), b"BDC"),
            b"Q" => assert_eq!(open.pop().unwrap(), b"q"),
            _ => {}
        }
    }
    assert!(open.is_empty());
}

/// Text in a layer: marked as such on the page, in a drawing that's in the layer, or in a note that is. There's
/// no room for more text in any of them.
fn layered(way: &str) -> Vec<u8> {
    let text = "q 48 90 72 20 re W n BT /F1 12 Tf 50 95 Td (1 December) Tj ET Q";
    let content = match way {
        "page" => format!("/OC /Notes BDC {text} EMC"),
        "drawing" => "/Card Do".to_owned(),
        _ => String::new(),
    };
    let mut layer = None;
    let builder = PdfBuilder::new().page_with(400.0, 200.0, &content, |doc, page| {
        let id = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Notes") });
        layer = Some(id);
        let fonts = dictionary! { "F1" => helvetica() };
        let bounds: Vec<Object> = vec![48.into(), 90.into(), 120.into(), 110.into()];
        let mut card = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds.clone(),
            "Resources" => dictionary! { "Font" => fonts.clone() },
        };
        if way == "drawing" {
            card.set("OC", id);
        }
        let card = doc.add_object(Stream::new(card, text.as_bytes().to_vec()));
        page.set(
            "Resources",
            dictionary! {
                "Font" => fonts, "Properties" => dictionary! { "Notes" => id }, "XObject" => dictionary! { "Card" => card },
            },
        );
        if way == "note" {
            let note = dictionary! {
                "Type" => "Annot", "Subtype" => "FreeText", "F" => 4, "Rect" => bounds, "OC" => id,
                "AP" => dictionary! { "N" => card },
            };
            page.set("Annots", vec![note.into()]);
        }
    });
    let root = builder.root;
    let (mut doc, _) = builder.finish();
    let layer = Object::from(layer.unwrap());
    let states = dictionary! { "Order" => vec![layer.clone()], "ON" => vec![layer.clone()] };
    let layers = dictionary! { "OCGs" => vec![layer], "D" => states };
    doc.get_dictionary_mut(root).unwrap().set("OCProperties", layers);
    common::bytes(doc)
}

/// Whether nothing is left of a page when its layer is switched off.
fn is_empty_without_layer(d: &Document) -> bool {
    let mut saved = lopdf::Document::load_mem(&to_bytes(d).unwrap()).unwrap();
    let mut switched = 0;
    for object in saved.objects.values_mut() {
        let Ok(root) = object.as_dict_mut() else { continue };
        let Ok(layers) = root.get_mut(b"OCProperties").and_then(Object::as_dict_mut) else { continue };
        let all = layers.get(b"OCGs").unwrap().clone();
        layers.set("D", dictionary! { "OFF" => all });
        switched += 1;
    }
    assert_eq!(switched, 1);
    let d = common::open(common::bytes(saved));
    draw(&d.pages[0], 1.0, None).unwrap().bgra.iter().all(|&b| b == 255)
}

#[test]
fn text_stays_in_its_layer() {
    for way in ["page", "drawing", "note"] {
        let o = open(layered(way));
        // The drawing engine shows notes whatever their own layer is.
        assert!(way == "note" || is_empty_without_layer(&o.d), "{way}: it's in the layer to begin with");
        let before = o.boxed("1 Dec");
        for new in ["2 December", "12 December 2026"] {
            let mut b = before.clone();
            change(&o.f, &mut b, "1 December", new);
            check(&o, &before, &b).unwrap_or_else(|e| panic!("{way}, {new}: {e}"));
            assert!(is_empty_without_layer(&o.put(&b)), "{way}, {new}");
        }
    }
}

/// A page that uses a drawing twice, and that drawing uses another one.
fn nested() -> Vec<u8> {
    let content = "q 1 0 0 1 20 100 cm /Card Do Q q 0.7 0.7 -0.7 0.7 260 20 cm 0 0.5 0 rg /Card Do Q";
    let page = PdfBuilder::new().page_with(400.0, 200.0, content, |doc, page| {
        let drawing = |size: [i64; 2], resources: Option<Dictionary>, content: &str| {
            let bounds: Vec<Object> = vec![0.into(), 0.into(), size[0].into(), size[1].into()];
            let mut dict = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds };
            if let Some(resources) = resources {
                dict.set("Resources", resources);
            }
            Stream::new(dict, content.as_bytes().to_vec())
        };
        // This one has no names of its own: it uses those of the drawing around it.
        let date = doc.add_object(drawing([72, 20], None, "BT /F1 12 Tf 2 5 Td (1 December) Tj ET"));
        let resources = dictionary! {
            "Font" => dictionary! { "F1" => helvetica() }, "XObject" => dictionary! { "Date" => date },
        };
        let card = drawing([150, 60], Some(resources), "0 0 150 60 re S q 1 0 0 1 10 10 cm /Date Do Q");
        let card = doc.add_object(card);
        page.set("Resources", dictionary! { "XObject" => dictionary! { "Card" => card } });
    });
    page.build()
}

#[test]
fn drawing_inside_drawing() {
    let o = open(nested());
    let t = o.f.text();
    let boxes: Vec<TextBox> = t.blocks().iter().map(|b| TextBox::from_block(t, b)).collect();
    assert_eq!(boxes.len(), 2);
    for (i, before) in boxes.iter().enumerate() {
        // The first change fits into the small drawing, the second one doesn't, and the third one leaves both.
        for new in ["9 Dec", "12 December 26", "12 December 2026, at noon"] {
            let mut b = before.clone();
            change(&o.f, &mut b, "1 December", new);
            let saved = check(&o, before, &b).unwrap_or_else(|e| panic!("{i}: {new}: {e}"));
            let text = text_of(&saved, 0);
            assert!(text.contains(new) && text.contains("1 December\n"), "{i}: {text}");
            assert!(visible(&saved, new));
            let color = t.letters[before.from.as_ref().unwrap().letters[0]].color;
            let same = saved.page_text(0).letters.iter().filter(|l| l.color == color).count();
            assert_eq!(same, new.len(), "{i}: {new}");
        }
    }
}

#[test]
fn two_changes_in_one_drawing() {
    let page = PdfBuilder::new().page_with(400.0, 200.0, "/Card Do", |doc, page| {
        let bounds: Vec<Object> = vec![0.into(), 0.into(), 150.into(), 200.into()];
        let resources = dictionary! { "Font" => dictionary! { "F1" => helvetica() } };
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds, "Resources" => resources,
        };
        let content = "BT /F1 12 Tf 40 150 Td (From 1 May) Tj 0 -100 Td (To 2 May) Tj ET";
        let card = doc.add_object(Stream::new(dict, content.as_bytes().to_vec()));
        page.set("Resources", dictionary! { "XObject" => dictionary! { "Card" => card } });
    });
    let o = open(page.build());
    // One fits into the drawing, and one has to leave it.
    for (first, second) in [("11", "22 or 23 or 24 or 25"), ("11 or 12 or 13 or 14", "22")] {
        let mut d = o.d.clone();
        for (start, old, new) in [("From", "1", first), ("To", "2", second)] {
            let mut b = o.boxed(start);
            change(&o.f, &mut b, old, new);
            d.set_edit(o.ids[0], None, Some(Edit::Text(b)));
        }
        let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
        for text in [format!("From {first} May"), format!("To {second} May")] {
            assert!(visible(&saved, &text), "{text:?} isn't in {}", text_of(&saved, 0));
        }
        let t = saved.page_text(0);
        assert!(t.letters.iter().all(|l| t.fonts[l.font].name == "Helvetica" && !t.fonts[l.font].missing));
    }
}

#[test]
fn drawing_that_borrows_names_keeps_them() {
    // The badge has no names of its own, so it uses the page's "Head".
    let page = PdfBuilder::new().page_with(400.0, 200.0, "/Head Do /Badge Do", |doc, page| {
        let drawing = |content: &str| {
            let bounds: Vec<Object> = vec![0.into(), 0.into(), 400.into(), 200.into()];
            let dict = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds };
            Stream::new(dict, content.as_bytes().to_vec())
        };
        let head = doc.add_object(drawing("BT /F1 12 Tf 20 150 Td (1 December) Tj ET"));
        let badge = doc.add_object(drawing("q 1 0 0 1 0 -100 cm /Head Do Q"));
        page.set(
            "Resources",
            dictionary! {
                "Font" => dictionary! { "F1" => helvetica() },
                "XObject" => dictionary! { "Head" => head, "Badge" => badge },
            },
        );
    });
    let o = open(page.build());
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "12");
    let text = text_of(&check(&o, &before, &b).unwrap(), 0);
    assert!(text.contains("12 December\n1 December") || text.contains("1 December\n12 December"), "{text}");
}

#[test]
fn outlined_text_stays_outlined() {
    // It has to leave the area it's cut to, and takes its look along.
    let o = page("q 48 90 72 20 re W n 1 Tr 0.3 w 0 0.4 0 RG BT /F1 12 Tf 50 95 Td (1 December) Tj ET Q");
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 December 2026");
    let t = check(&o, &before, &b).unwrap().page_text(0);
    let new = t.letters.iter().rfind(|l| l.text == "6").unwrap();
    let state = t.state_of(new);
    assert_eq!((state.mode, state.line_width, new.color), (1, 0.3, o.f.text().letters[0].color));
}

#[test]
fn broken_page_still_shows_new_text() {
    // An outline without its numbers ends the drawing, so nobody sees the rest.
    let o = page("q 2 0 0 2 0 0 cm BT /F1 12 Tf 50 50 Td (1 December) Tj ET l BT /F1 12 Tf 9 9 Td (Never) Tj ET");
    let b = new_box(&o.f, 20.0, 150.0, "New text");
    let saved = Source::from_bytes("saved.pdf", to_bytes(&o.put(&b)).unwrap(), None).unwrap();
    assert!(visible(&saved, "New text") && visible(&saved, "1 December"), "{}", text_of(&saved, 0));
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "12");
    check(&o, &before, &b).unwrap();
}

/// Damaged files can end in the middle of something, which would then swallow everything that comes after it.
#[test]
fn cut_off_page_still_shows_new_text() {
    let picture = "BI /W 9 /H 9 /CS /G /BPC 8 ID abc";
    for end in [
        "(Cut",
        "(Cut (off) ",
        "<4142",
        "[(Cut) -20",
        "<</A 1",
        "/Artifact <</A (1",
        picture,
        "% Cut",
        "/Na",
        "1 0 0 1 9",
    ] {
        let o = page(&format!("BT /F1 12 Tf 50 50 Td (1 December) Tj ET\n{end}"));
        let d = o.put(&new_box(&o.f, 20.0, 150.0, "New text"));
        let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
        assert!(visible(&saved, "New text") && visible(&saved, "1 December"), "{end}: {}", text_of(&saved, 0));
        // Changed text can go to the end of the page, too.
        let before = o.boxed("1 Dec");
        let mut b = before.clone();
        change(&o.f, &mut b, "1", "12");
        check(&o, &before, &b).unwrap_or_else(|e| panic!("{end}: {e}"));
    }
}

#[test]
fn letters_drawn_twice_stay_bold() {
    let o = page(
        "BT /F1 12 Tf 50 100 Td (1 December) Tj ET BT /F1 12 Tf 50.4 100 Td (1 December) Tj ET \
         BT /F1 12 Tf 200 100 Td (Next) Tj ET",
    );
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "12");
    let saved = check(&o, &before, &b).unwrap();
    let count = |text: &str| saved.page_text(0).letters.iter().filter(|l| l.text == text).count();
    assert_eq!((count("1"), count("2"), count("D")), (2, 2, 2));
    // It's still one box, in which every letter has its copy.
    let t = saved.page_text(0);
    let blocks = t.blocks();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks.iter().map(|b| b.copies.len()).max(), Some("12 December".len()));
}

/// The old text can be seen, but only because the box that comes later hardly touches it.
#[test]
fn a_box_beside_the_text_does_not_hide_what_is_new() {
    for (text, shape) in [
        ("1 December", "113.5 90 80 30 re"),
        ("1 December", "115 90 80 30 re"),
        ("1 December", "116 90 80 30 re"),
        ("1 December", "120 90 80 30 re"),
        // There's only a gap where this one is.
        ("1 December   at noon", "117 90 m 125 90 l 125 120 l 121 123 l 117 120 l"),
    ] {
        let o = page(&format!("BT /F1 12 Tf 50 100 Td ({text}) Tj ET 0.9 g {shape} f"));
        let before = o.boxed("1 Dec");
        let mut b = before.clone();
        change(&o.f, &mut b, "December", "DecemberWWW");
        let picture = draw(&o.put(&b).pages[0], 2.0, None).unwrap();
        // The page has a height of 200, and these letters go from 116 to 150.
        let ink = (240..250).flat_map(|x| (182..200).map(move |y| (f64::from(x), f64::from(y))));
        let ink = ink.filter(|&(x, y)| pixel(&picture, x, y)[0] < 60).count();
        assert!(ink > 20, "{text} {shape}: {ink}");
    }
}

/// The date in two looks, one a little beside the other.
fn date_with_shadow(below: &str, between: &str, above: &str) -> Open {
    let date = |x: f64, y: f64, look: &str| format!("q {look} BT /F1 12 Tf {x} {y} Td (1 December) Tj ET Q\n");
    let content = date(50.8, 99.2, below) + between + &date(50.0, 100.0, above);
    let faint = dictionary! { "ca" => 0.3 };
    let numbers = |all: &[i64]| Object::from(all.iter().map(|&n| n.into()).collect::<Vec<Object>>());
    let shades = dictionary! {
        "FunctionType" => 2, "Domain" => numbers(&[0, 1]), "N" => 1,
        "C0" => numbers(&[0, 1, 0]), "C1" => numbers(&[0, 0, 1]),
    };
    let shades = dictionary! {
        "ShadingType" => 2, "ColorSpace" => "DeviceRGB", "Coords" => numbers(&[0, 0, 300, 0]), "Function" => shades,
    };
    let shades = dictionary! { "Shades" => dictionary! { "PatternType" => 2, "Shading" => shades } };
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(300.0, 200.0, &content, |_, page| {
        page.set("Resources", dictionary! { "ExtGState" => dictionary! { "Faint" => faint }, "Pattern" => shades });
    });
    open(page.build())
}

/// The looks of every letter with this text, in the order they're painted.
fn looks(saved: &Source, text: &str) -> Vec<(u8, Option<[u8; 4]>)> {
    let t = saved.page_text(0);
    t.letters.iter().filter(|l| l.text == text).map(|l| (t.state_of(l).mode, l.color)).collect()
}

/// Some text has a shadow or a bright line around it, which is the same text again below it.
#[test]
fn shadows_keep_their_look() {
    let black = [0, 0, 0, 255];
    for (below, wanted) in [
        ("0.7 g", (0, [179, 179, 179, 255])),
        ("/Faint gs", (0, [0, 0, 0, 77])),
        ("1 Tr 3 w 1 1 0 RG", (1, [255, 255, 0, 255])),
    ] {
        let o = date_with_shadow(below, "", "0 g");
        let before = o.boxed("1 Dec");
        assert_eq!(before.styles.len(), 1);
        let wanted = |above| vec![(wanted.0, Some(wanted.1)), (0, Some(above))];
        // Some letters have to move, others are new.
        let mut b = before.clone();
        change(&o.f, &mut b, "1", "12");
        let saved = check(&o, &before, &b).unwrap();
        for text in ["1", "2", "D", "r"] {
            assert_eq!(looks(&saved, text)[..2], wanted(black), "{below} {text}");
        }
        // A new color is for the letters, not for what's around them, even if both were the same in between.
        for color in [[179; 3], [255, 0, 0]] {
            b.restyle(0..b.chars.len(), |s| s.set_color(Color::Rgb(color)));
        }
        let saved = check(&o, &before, &b).unwrap();
        for text in ["1", "2", "D"] {
            assert_eq!(looks(&saved, text), wanted([255, 0, 0, 255]), "{below} {text}");
        }
    }
    // Unless that only makes them bolder.
    let shades = "/Pattern cs /Shades scn";
    for (below, above) in [("0 g", "0 g"), ("1 Tr 0.5 w 0 G", "0 g"), (shades, shades)] {
        let o = date_with_shadow(below, "", above);
        let before = o.boxed("1 Dec");
        let mut b = before.clone();
        for color in [[0, 0, 255], [255, 0, 0]] {
            b.restyle(0..10, |s| s.set_color(Color::Rgb(color)));
        }
        let saved = check(&o, &before, &b).unwrap();
        assert_eq!(looks(&saved, "D"), [(0, Some([255, 0, 0, 255])); 2], "{below}");
    }
}

#[test]
fn different_shadows_in_one_line() {
    let line = |x: f64, y: f64, color: &str, text: &str| format!("{color} rg BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n");
    let both = |x: f64, color: &str, text: &str| line(x + 0.8, 99.2, color, text) + &line(x, 100.0, "0 0 0", text);
    let o = page(&(both(50.0, "1 0.5 0", "Gate 3") + &both(88.0, "0 0.5 1", "Seat 4")));
    let before = o.boxed("Gate 3");
    assert_eq!((before.text().as_str(), before.styles.len()), ("Gate 3 Seat 4", 2));
    let mut b = before.clone();
    change(&o.f, &mut b, "3", "35");
    change(&o.f, &mut b, "4", "46");
    b.restyle(0..b.chars.len(), |s| {
        s.set_size(24.0);
        s.set_color(Color::Rgb([200, 0, 0]));
    });
    let saved = check(&o, &before, &b).unwrap();
    let shadow = |text: &str| looks(&saved, text)[0].1.unwrap();
    assert_eq!(["5", "6", "G", "S"].map(|text| shadow(text)[0]), [255, 0, 255, 0]);
    // Its distance grows with the letters.
    let t = saved.page_text(0);
    let places: Vec<_> = t.letters.iter().filter(|l| l.text == "5").map(|l| l.origin()).collect();
    assert!((places[0] - places[1] - Vec2::new(1.6, -1.6)).hypot() < 0.01, "{places:?}");
}

#[test]
fn shadows_stay_below_their_letters() {
    let is_below = |saved: &Source, text: &str| {
        let colors: Vec<u8> = looks(saved, text).into_iter().map(|look| look.1.unwrap()[0]).collect();
        assert_eq!(colors, [179, 0], "{text}");
    };
    // Something that comes between the two would cover the new part of the shadow.
    let o = date_with_shadow("0.7 g", "0.9 g 116 90 80 30 re f\n", "0 g");
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "December", "December, 6 h");
    let saved = check(&o, &before, &b).unwrap();
    is_below(&saved, "6");
    is_below(&saved, "h");
    let mut d = Document::default();
    d.insert(0, &saved);
    let picture = draw(&d.pages[0], 4.0, None).unwrap();
    // Both are visible around the "6".
    let left = 4.0 * find(&saved.page_text(0), "6").0;
    let around = (0..35).flat_map(|x| (0..45).map(move |y| (left + f64::from(x), 360.0 + f64::from(y))));
    let colors: HashSet<[u8; 3]> = around.map(|(x, y)| pixel(&picture, x, y)).collect();

    assert!(colors.contains(&[179; 3]) && colors.contains(&[0; 3]), "{colors:?}");

    // A word in the shadow's color comes later than the text.
    let line = |x: f64, y: f64, gray: f64, text: &str| format!("{gray} g BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n");
    let date = line(50.8, 99.2, 0.7, "1 December at the") + &line(50.0, 100.0, 0.0, "1 December at the");
    let next = line(50.0, 86.0, 0.0, "gate in Terminal") + &line(138.0, 86.0, 0.7, "A");
    let o = page(&(date + &next));
    let before = o.boxed("1 Dec");
    assert_eq!(before.text(), "1 December at the gate in Terminal A");
    let mut b = before.clone();
    change(&o.f, &mut b, "1", "2");
    is_below(&check(&o, &before, &b).unwrap(), "2");
}

#[test]
fn turned_text() {
    for (turn, page_turns) in [("0 1 -1 0 100 50", 0), ("0.8 0.6 -0.6 0.8 100 50", 90), ("-1 0 0 -1 300 100", 270)] {
        let content = format!("BT /F1 12 Tf {turn} Tm (On 1 December at noon) Tj ET");
        let o = open(
            PdfBuilder::new()
                .font("F1", "Helvetica")
                .page_with(400.0, 300.0, &content, |_, page| {
                    page.set("Rotate", page_turns);
                })
                .build(),
        );
        let before = o.boxed("On 1");
        let mut b = before.clone();
        change(&o.f, &mut b, "1", "12");
        assert!(visible(&check(&o, &before, &b).unwrap(), "On 12 December at noon"));
    }
}

#[test]
fn form_fields_and_notes_become_page_text() {
    let o = open(form());
    for (start, old, new, left) in [
        ("1 Dec", "1", "12", ["name", "Call me"]),
        ("1 Dec", "1 December", "12 December 2026, noon", ["name", "Call me"]),
        ("Call", "me", "us", ["name", "date"]),
    ] {
        let before = o.boxed(start);
        let mut b = before.clone();
        change(&o.f, &mut b, old, new);
        let saved = check(&o, &before, &b).unwrap_or_else(|e| panic!("{new}: {e}"));
        assert!(visible(&saved, new), "{}", text_of(&saved, 0));

        // Its field or note is gone, and the others still are what they were.
        let fields = left.iter().filter(|l| **l != "Call me").count();
        assert_eq!(fields_and_notes(&saved), (left.map(str::to_owned).to_vec(), fields), "{new}");
    }
}

#[test]
fn undo_brings_the_old_text_back() {
    let o = open(sample("chrome-ticket.pdf"));
    let mut h = pdf_core::History::new(o.d.clone());
    let picture = |d: &Document| draw(&d.pages[0], 1.0, None).unwrap().bgra;
    let old = picture(h.now());
    let mut b = o.boxed("1 December");
    let (mut slot, mut last) = (None, old.clone());
    for text in ["2", "3"] {
        let end = b.chars.len();
        o.f.type_in(&mut b, end..end, text, None);
        h.change(Some(1), |d| slot = Some(d.set_edit(o.ids[0], slot, Some(Edit::Text(b.clone())))));
        let now = picture(h.now());
        assert_ne!(now, last, "{text}");
        last = now;
    }
    assert_eq!((slot, h.now().pages[0].edits().len()), (Some(0), 1));
    let new = picture(h.now());
    assert_ne!(old, new);
    h.undo();
    assert_eq!(picture(h.now()), old);
    h.redo();
    assert_eq!(picture(h.now()), new);
}

/// Changes boxes of real files at random and checks all of the above.
#[test]
fn real_files_only_change_where_edited() {
    let texts = ["2", "12 December", "Ő", "ß", "", "a much longer text than before, ", " ", "\n"];
    for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |n| n.parse().unwrap());
        // EDITS=100 tries many more, and SEED=1 tries others.
        let mut dice = common::Dice(source.page_ids.len() as u64 + 7 + 1000 * number("SEED", 0));
        for _ in 0..number("EDITS", 2) {
            let index = dice.roll(source.page_ids.len());
            let mut d = Document::default();
            let ids = d.insert(0, &source);
            let o = Open { d: d.only(&[ids[index]]), ids: vec![ids[index]], f: PageFonts::new(&source, index) };
            let mut blocks = o.f.text().blocks();
            if blocks.is_empty() || o.f.text().letters.len() > 20_000 {
                continue;
            }
            let mut changed = vec![];
            for _ in 0..(1 + dice.roll(3)).min(blocks.len()) {
                let before = TextBox::from_block(o.f.text(), &blocks.swap_remove(dice.roll(blocks.len())));
                let mut b = before.clone();
                for _ in 0..1 + dice.roll(3) {
                    let start = dice.roll(b.chars.len() + 1);
                    let end = (start + dice.roll(4)).min(b.chars.len());
                    o.f.type_in(&mut b, start..end, dice.pick(&texts), None);
                }
                if dice.roll(4) == 0 {
                    let by = Vec2::new(dice.roll(50) as f64 - 25.0, dice.roll(50) as f64 - 25.0);
                    b.frame = Affine::translate(by) * b.frame;
                }
                changed.push((before, b));
            }
            check_all(&o, &changed.iter().map(|(before, b)| (before, b)).collect::<Vec<_>>()).map_err(|e| {
                let texts: Vec<_> = changed.iter().map(|(before, b)| (before.text(), b.text())).collect();
                format!("page {}, {texts:?}: {e}", index + 1)
            })?;
        }
        Ok(())
    });
}

#[test]
fn a_new_box_without_letters_changes_nothing() {
    let content = "BT /F1 12 Tf 50 100 Td (Hello) Tj ET";
    let o = open(PdfBuilder::new().font("F1", "Helvetica").page(300.0, 200.0, content).build());
    for text in ["", " ", "  \n "] {
        let d = o.put(&new_box(&o.f, 50.0, 150.0, text));
        assert!(d.pages[0].delta().unwrap().is_none(), "{text:?}");
        assert_eq!(d.pages[0].boxes().len(), 1);
    }
}
