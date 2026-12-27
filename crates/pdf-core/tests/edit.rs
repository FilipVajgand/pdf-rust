//! What changed text does to the page: the new text is there, and nothing else moves.

mod common;

use common::{PdfBuilder, for_each_real_file, poppler_text, text_page};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Bitmap, Color, Document, Edit, FontUse, PageFonts, PageId, PageText, Source, Style, TextBox, draw, installed,
    kurbo::{Affine, Point, Rect, Vec2},
    layout, to_bytes,
};
use std::{path::Path, sync::Arc};

const SCALE: f64 = 2.0;

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name)).unwrap()
}

/// A document, its first page, and the fonts to change it with.
struct Open {
    d: Document,
    ids: Vec<PageId>,
    f: PageFonts,
}

fn open(bytes: Vec<u8>) -> Open {
    let source = Source::from_bytes("test.pdf", bytes, None).unwrap();
    let mut d = Document::default();
    let ids = d.insert(0, &source);
    Open { d, ids, f: PageFonts::new(&source, 0) }
}

impl Open {
    fn boxed(&self, start: &str) -> TextBox {
        let boxes = self.f.text().blocks().into_iter().map(|b| TextBox::from_block(self.f.text(), &b));
        let all: Vec<TextBox> = boxes.collect();
        let texts: Vec<String> = all.iter().map(TextBox::text).collect();
        all.into_iter().find(|b| b.text().starts_with(start)).unwrap_or_else(|| panic!("{start:?} isn't in {texts:?}"))
    }

    fn put(&self, b: &TextBox) -> Document {
        let mut d = self.d.clone();
        d.set_edit(self.ids[0], None, Some(Edit::Text(b.clone())));
        d
    }
}

/// Replaces the first `old` with `new`, as if someone typed it.
fn change(f: &PageFonts, b: &mut TextBox, old: &str, new: &str) {
    let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
    let start = text[..text.find(old).unwrap_or_else(|| panic!("no {old:?} in {text:?}"))].chars().count();
    f.type_in(b, start..start + old.chars().count(), new, None);
}

/// A letter as a person sees it: what it says and where it is.
type Seen = (String, Point);

fn seen(t: &PageText) -> Vec<Seen> {
    let ink = t.letters.iter().filter(|l| l.visible && !l.text.trim().is_empty());
    ink.map(|l| (l.text.clone(), l.origin())).collect()
}

/// Where the letters of a box should be on the page.
fn expected(b: &TextBox, f: &PageFonts) -> Vec<Seen> {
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
fn compare(mut found: Vec<Seen>, mut wanted: Vec<Seen>) -> Result<(), String> {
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
fn area(b: &TextBox, f: &PageFonts) -> Rect {
    // TeX's large brackets hang far below their line.
    let is_large = |s: &Style| matches!(s.font, FontUse::Pdf(i) if f.text().fonts[i].name.starts_with("CMEX"));
    let more = b.usual_size * if b.styles.iter().any(is_large) { 3.0 } else { 0.35 };
    let bounds = layout(b, f).bounds.inflate(more, more);
    b.frame.transform_rect_bbox(bounds)
}

/// Compares two pictures of a page outside of some areas.
fn same_outside(before: &Bitmap, after: &Bitmap, page: &pdf_core::Page, areas: &[Rect]) -> Result<(), String> {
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
fn check(o: &Open, before: &TextBox, b: &TextBox) -> Result<Arc<Source>, String> {
    let d = o.put(b);
    let bytes = to_bytes(&d).map_err(|e| e.to_string())?;
    let saved = Source::from_bytes("saved.pdf", bytes, None).map_err(|e| e.to_string())?;
    let t = o.f.text();
    let from = b.from.as_ref().unwrap();
    let mine: std::collections::HashSet<usize> =
        from.letters.iter().copied().chain(from.copies.iter().map(|c| c.1)).collect();
    let others = t.letters.iter().enumerate().filter(|(i, l)| !mine.contains(i) && l.visible);
    let mut wanted: Vec<Seen> =
        others.filter(|(_, l)| !l.text.trim().is_empty()).map(|(_, l)| (l.text.clone(), l.origin())).collect();
    wanted.extend(expected(b, &o.f));
    // Text can also be pushed off the page.
    let page = t.area.inset(-0.01);
    wanted.retain(|w| page.contains(w.1));
    let copies = saved.page_text(0);
    if copies.letters.iter().any(|l| l.text.is_empty()) || !from.copies.is_empty() {
        // Letters nobody can read, or drawn twice, are only checked in the picture.
    } else {
        let mut found = seen(&copies);
        found.retain(|f| page.contains(f.1));
        compare(found, wanted)?;
    }
    let picture = |d: &Document| draw(&d.pages[0], SCALE as f32, None).map_err(|e| e.to_string());
    let (old, new) = (picture(&o.d)?, picture(&d)?);
    same_outside(&old, &new, &d.pages[0], &[area(before, &o.f), area(b, &o.f)])?;
    let mut reopened = Document::default();
    reopened.insert(0, &saved);
    if picture(&reopened)?.bgra != new.bgra {
        return Err("the saved file looks different from the screen".into());
    }
    Ok(saved)
}

fn text_of(source: &Source, page: usize) -> String {
    let t = source.page_text(page);
    t.blocks().iter().map(|b| TextBox::from_block(&t, b).text() + "\n").collect()
}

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

fn helvetica() -> Dictionary {
    dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" }
}

fn page(content: &str) -> Open {
    open(PdfBuilder::new().font("F1", "Helvetica").page(500.0, 200.0, content).build())
}

fn visible(saved: &Source, text: &str) -> bool {
    let t = saved.page_text(0);
    t.letters.iter().filter(|l| text.contains(&l.text)).all(|l| l.visible) && text_of(saved, 0).contains(text)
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

#[test]
fn text_stays_in_its_layer() {
    let content = "/OC /Notes BDC q 48 90 72 20 re W n BT /F1 12 Tf 50 95 Td (1 December) Tj ET Q EMC";
    let mut layer = None;
    let builder = PdfBuilder::new().page_with(400.0, 200.0, content, |doc, page| {
        let id = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Notes") });
        layer = Some(id);
        page.set(
            "Resources",
            dictionary! {
                "Font" => dictionary! { "F1" => helvetica() }, "Properties" => dictionary! { "Notes" => id },
            },
        );
    });
    let root = builder.root;
    let (mut doc, _) = builder.finish();
    let layer = Object::from(layer.unwrap());
    let states = dictionary! { "Order" => vec![layer.clone()], "ON" => vec![layer.clone()] };
    let layers = dictionary! { "OCGs" => vec![layer], "D" => states };
    doc.get_dictionary_mut(root).unwrap().set("OCProperties", layers);
    let o = open(common::bytes(doc));
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 December 2026");
    check(&o, &before, &b).unwrap();

    // Switch the layer off: all of the text is gone.
    let mut saved = lopdf::Document::load_mem(&to_bytes(&o.put(&b)).unwrap()).unwrap();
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
    assert!(draw(&d.pages[0], 1.0, None).unwrap().bgra.iter().all(|&b| b == 255));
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

/// A form with two filled-in fields, and a note with text as Preview adds it.
fn form() -> Vec<u8> {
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
    common::bytes(doc)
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
        let doc = &saved.doc;
        let page = doc.get_dictionary(saved.page_ids[0]).unwrap();
        let notes = doc.dereference(page.get(b"Annots").unwrap()).unwrap().1.as_array().unwrap();
        let mut names = vec![];
        for note in notes {
            let note = doc.dereference(note).unwrap().1.as_dict().unwrap();
            let name = note.get(b"T").or(note.get(b"Contents")).unwrap();
            names.push(String::from_utf8_lossy(name.as_str().unwrap()).into_owned());
        }
        assert_eq!(names, left, "{new}");
        let root = doc.catalog().unwrap();
        let form = doc.dereference(root.get(b"AcroForm").unwrap()).unwrap().1.as_dict().unwrap();
        let fields = form.get(b"Fields").unwrap().as_array().unwrap().len();
        assert_eq!(fields, left.iter().filter(|l| **l != "Call me").count(), "{new}");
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
            let blocks = o.f.text().blocks();
            if blocks.is_empty() || o.f.text().letters.len() > 20_000 {
                continue;
            }
            let before = TextBox::from_block(o.f.text(), &blocks[dice.roll(blocks.len())]);
            let mut b = before.clone();
            for _ in 0..1 + dice.roll(3) {
                let start = dice.roll(b.chars.len() + 1);
                let end = (start + dice.roll(4)).min(b.chars.len());
                o.f.type_in(&mut b, start..end, dice.pick(&texts), None);
            }
            if dice.roll(4) == 0 {
                b.frame =
                    Affine::translate(Vec2::new(dice.roll(50) as f64 - 25.0, dice.roll(50) as f64 - 25.0)) * b.frame;
            }
            check(&o, &before, &b)
                .map_err(|e| format!("page {}, {:?} -> {:?}: {e}", index + 1, before.text(), b.text()))?;
        }
        Ok(())
    });
}
