//! Notes and form fields are drawn above the page. What's added there has to be visible all the same, and nothing else
//! may change.

mod common;

use common::{PdfBuilder, bytes, editing::*, for_each_real_file, pixel};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Bitmap, Color, Document, Edit, FontUse, Item, PageFonts, Picture, Source, StreamKind, Style, TextBox, draw,
    installed,
    kurbo::{Affine, Point, Rect},
    to_bytes,
};
use std::sync::Arc;

const RED: [u8; 3] = [200, 0, 0];

fn numbers(r: Rect) -> Vec<Object> {
    [r.x0, r.y0, r.x1, r.y1].map(Object::from).to_vec()
}

/// A page with some text and these notes: what kind each of them is, where it is, and how it's drawn from its own
/// corner. Form fields are named after their numbers.
fn page_with(content: &str, notes: &[(&str, Rect, &str)]) -> Open {
    let mut fields = vec![];
    let builder = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
        let group = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => numbers(Rect::new(0.0, 0.0, 200.0, 40.0)),
            "Group" => dictionary! { "S" => "Transparency" },
        };
        let group = doc.add_object(Stream::new(group, b"1 1 0 rg 0 0 200 40 re f".to_vec()));
        let mut list: Vec<Object> = vec![];
        for (i, (kind, area, drawing)) in notes.iter().enumerate() {
            let look = dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "BBox" => numbers(area.with_origin((0.0, 0.0))),
                "Resources" => dictionary! {
                    "Font" => dictionary! { "Helv" => helvetica() },
                    "ExtGState" => dictionary! {
                        "Marker" => dictionary! { "BM" => "Multiply" }, "Clear" => dictionary! { "ca" => 0 },
                    },
                    "XObject" => dictionary! { "Group" => group },
                },
            };
            let look = doc.add_object(Stream::new(look, drawing.as_bytes().to_vec()));
            let mut note = dictionary! {
                "Type" => "Annot", "Subtype" => *kind, "F" => 4, "Rect" => numbers(*area),
                "Contents" => Object::string_literal(format!("{i}")), "AP" => dictionary! { "N" => look },
            };
            if *kind == "Widget" {
                note.set("FT", "Tx");
                note.set("T", Object::string_literal(format!("field {i}")));
            }
            let id = doc.add_object(note);
            list.push(id.into());
            if *kind == "Widget" {
                fields.push(Object::from(id));
            }
        }
        page.set("Annots", list);
    });
    let (mut doc, _) = builder.finish();
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => fields });
    open(bytes(doc))
}

fn save(d: &Document) -> Arc<Source> {
    Source::from_bytes("saved.pdf", to_bytes(d).unwrap(), None).unwrap()
}

/// Which notes are left in the saved file, by their numbers, and how many form fields.
fn left(d: &Document) -> (Vec<String>, usize) {
    let saved = save(d);
    let doc = &saved.doc;
    let page = doc.get_dictionary(saved.page_ids[0]).unwrap();
    let list = page.get(b"Annots").map_or(&[][..], |list| doc.dereference(list).unwrap().1.as_array().unwrap());
    let says = |note: &Object| {
        let note = doc.dereference(note).unwrap().1.as_dict().unwrap();
        String::from_utf8_lossy(note.get(b"Contents").unwrap().as_str().unwrap()).into_owned()
    };
    let form = doc.catalog().unwrap().get(b"AcroForm").and_then(|form| doc.dereference(form));
    let form = form.and_then(|form| form.1.as_dict()?.get(b"Fields")?.as_array());
    (list.iter().map(says).collect(), form.map_or(0, Vec::len))
}

/// The page as it's shown, which has to be what other programs see in the saved file.
fn shown(d: &Document) -> Bitmap {
    let shown = draw(&d.pages[0], SCALE as f32, None).unwrap();
    let mut again = Document::default();
    again.insert(0, &save(d));
    assert!(draw(&again.pages[0], SCALE as f32, None).unwrap().bgra == shown.bgra);
    shown
}

/// How many pixels in an area of the page have about this colour.
fn count(b: &Bitmap, area: Rect, color: [u8; 3]) -> usize {
    let height = f64::from(b.height);
    let rows = (height - area.y1 * SCALE) as usize..(height - area.y0 * SCALE) as usize;
    let columns = (area.x0 * SCALE) as usize..(area.x1 * SCALE) as usize;
    let is_close = |p: [u8; 3]| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 30);
    rows.map(|y| columns.clone().filter(|&x| is_close(pixel(b, x as f64, y as f64))).count()).sum()
}

fn text(o: &Open, x: f64, y: f64, words: &str) -> Edit {
    let style = Style {
        font: FontUse::Installed(installed().by_name("Arial-BoldMT", true, false).unwrap()),
        size: 14.0,
        stretch: 1.0,
        slant: 0.0,
        rise: 0.0,
        spacing: 0.0,
        color: Color::Rgb(RED),
        copies: vec![],
        marks: vec![],
    };
    let mut b = TextBox::new(Affine::new([1.0, 0.0, 0.0, -1.0, x, y]), style, None);
    o.f.type_in(&mut b, 0..0, words, None);
    Edit::Text(b)
}

fn line(x0: f64, x1: f64, y: f64) -> Edit {
    Edit::Item(Item::ink(&[vec![Point::new(x0, y), Point::new(x1, y)]], 3.0, RED))
}

/// A picture that's red all over.
fn picture(o: &Open, area: Rect) -> Edit {
    let mut file = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(8, 8, RED.into()).write_to(&mut file, image::ImageFormat::Png).unwrap();
    let picture = Arc::new(Picture::read(&file.into_inner()).unwrap());
    // Items are placed from the top left.
    let area = Rect::new(area.x0, 200.0 - area.y1, area.x1, 200.0 - area.y0);
    Edit::Item(Item::picture(&picture).placed(&o.d.pages[0], area))
}

fn marker(area: Rect) -> Edit {
    let corners = [(area.x0, area.y0), (area.x1, area.y0), (area.x1, area.y1), (area.x0, area.y1)];
    Edit::Item(Item::highlight(&[corners.map(Point::from)], [255, 160, 160]))
}

fn with(o: &Open, edits: impl IntoIterator<Item = Edit>) -> Document {
    let mut d = o.d.clone();
    for edit in edits {
        d.set_edit(o.ids[0], None, Some(edit));
    }
    d
}

const FIELD: Rect = Rect::new(100.0, 80.0, 300.0, 120.0);

#[test]
fn what_is_added_over_a_field_is_visible() {
    for background in ["1 g", "0.85 0.9 1 rg", "1 1 0.6 rg"] {
        let look = format!("{background} 0 0 200 40 re f 0 g BT /Helv 12 Tf 2 25 Td (Sign here) Tj ET");
        let other = Rect::new(100.0, 20.0, 300.0, 60.0);
        for kind in ["Widget", "FreeText", "Stamp"] {
            let o = page_with("", &[(kind, FIELD, &look), (kind, other, &look)]);
            let area = Rect::new(170.0, 85.0, 230.0, 100.0);
            let things = [
                ("text", text(&o, 170.0, 88.0, "Jane"), RED, 200),
                ("ink", line(172.0, 228.0, 92.0), RED, 500),
                ("picture", picture(&o, area), RED, 3000),
                ("marker", marker(area), [255, 160, 160], 3000),
            ];
            for (name, thing, color, least) in things {
                let what = format!("{name} over {kind} with {background}");
                let before = shown(&o.d);
                let d = with(&o, [thing]);
                let after = shown(&d);
                let found = count(&after, area, if name == "marker" { multiplied(&before, color) } else { color });
                assert!(found > least, "{what}: {found}");
                // The field looks as before, and the other one is still a field.
                same_outside(&before, &after, &d.pages[0], &[area]).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(left(&d), (vec!["1".into()], usize::from(kind == "Widget")), "{what}");
            }
        }
    }
}

/// What a marker of this colour makes of the background in the middle of the field.
fn multiplied(before: &Bitmap, color: [u8; 3]) -> [u8; 3] {
    let below = pixel(before, 250.0 * SCALE, 100.0 * SCALE);
    std::array::from_fn(|i| (u32::from(below[i]) * u32::from(color[i]) / 255) as u8)
}

/// Only a field that would hide something has to go. Other people may still want to fill in the rest.
#[test]
fn fields_that_hide_nothing_stay_fields() {
    let letters = "0 g 1 w 0.5 0.5 199 39 re S BT /Helv 12 Tf 2 25 Td (Sign here) Tj ET";
    let filled = "1 g 0 0 200 40 re f 0 g BT /Helv 12 Tf 2 25 Td (Sign here) Tj ET";
    let see_through = "/Marker gs 1 1 0 rg 0 0 200 40 re f";
    let at_the_edge = "1 g 0 0 200 10 re f";
    let cut_off = "0 0 200 10 re W n 1 g 0 0 200 40 re f";
    let above_the_edge = Rect::new(165.0, 95.0, 235.0, 115.0);
    let inside = Rect::new(165.0, 85.0, 235.0, 105.0);
    let cases = [
        ("a field without a background", "Widget", FIELD, letters, inside),
        ("a field beside it", "Widget", FIELD, filled, Rect::new(20.0, 85.0, 90.0, 105.0)),
        ("a highlight", "Highlight", FIELD, see_through, inside),
        ("a highlight as Acrobat makes it", "Highlight", FIELD, "/Marker gs /Group Do", inside),
        ("a field with a background elsewhere", "Widget", FIELD, at_the_edge, above_the_edge),
        ("a field with a background that's cut off", "Widget", FIELD, cut_off, above_the_edge),
        ("a field with an invisible background", "Widget", FIELD, "/Clear gs 1 g 0 0 200 40 re f", inside),
        ("an empty field", "Widget", FIELD, "", inside),
        ("a field with a thin line", "Widget", FIELD, "0 g 0 10 200 0.8 re f", inside),
        // Its comment would be lost, and nobody sees that here.
        ("the icon of a comment", "Text", FIELD, filled, inside),
        ("a link", "Link", FIELD, filled, inside),
    ];
    for (what, kind, area, look, at) in cases {
        let o = page_with("", &[(kind, area, look)]);
        let edits = [text(&o, at.x0, at.y0 + 4.0, "Jane"), line(at.x0 + 2.0, at.x1 - 2.0, at.y0 + 2.0)];
        let d = with(&o, edits);
        assert_eq!(left(&d).0, ["0"], "{what}");
        if !matches!(kind, "Text" | "Link") {
            assert!(count(&shown(&d), at, RED) > 700 || kind == "Highlight", "{what}");
        }
        same_outside(&shown(&o.d), &shown(&d), &d.pages[0], &[at]).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
    // A picture inside a frame, and one that touches it.
    let o = page_with("", &[("Widget", FIELD, "2 w 1 1 198 38 re S")]);
    for (x0, left_there) in [(110.0, &["0"][..]), (100.5, &[])] {
        let d = with(&o, [picture(&o, Rect::new(x0, 90.0, 200.0, 110.0))]);
        assert_eq!(left(&d).0, left_there, "{x0}");
    }
    // A drawing goes round the field without touching it.
    let o = page_with("", &[("Widget", FIELD, filled)]);
    let around = [(90.0, 130.0), (90.0, 72.0), (90.0, 70.0), (92.0, 70.0), (310.0, 70.0)].map(Point::from);
    let d = with(&o, [Edit::Item(Item::ink(&[around.to_vec()], 3.0, RED))]);
    assert_eq!(left(&d).0, ["0"]);
}

#[test]
fn a_picture_covers_the_letters_and_lines_of_a_field() {
    for look in ["BT /Helv 12 Tf 2 25 Td (Sign here, please, if you want to) Tj ET", "2 w 0 20 m 200 20 l S"] {
        let o = page_with("", &[("Widget", FIELD, look)]);
        let area = Rect::new(120.0, 90.0, 200.0, 118.0);
        let d = with(&o, [picture(&o, area)]);
        let inner = area.inflate(-1.0, -1.0);
        let all = (inner.width() * SCALE) as usize * (inner.height() * SCALE) as usize;
        assert_eq!(count(&shown(&d), inner, RED), all, "{look}");
        assert_eq!(left(&d).0, [""; 0]);
    }
}

/// Those that become part of the page are below all others then.
#[test]
fn overlapping_notes_keep_their_order() {
    let [low, middle, top, apart] =
        [(100.0, 80.0), (140.0, 60.0), (180.0, 90.0), (300.0, 20.0)].map(|(x, y)| Rect::new(x, y, x + 80.0, y + 40.0));
    let fill = |color: &str| format!("{color} rg 0 0 80 40 re f 0 g BT /Helv 12 Tf 2 25 Td (Some words) Tj ET");
    let looks = [fill("0.6 0.8 1"), fill("1 0.8 0.6"), fill("0.7 1 0.7"), fill("0.9 0.9 0.9")];
    let notes: Vec<(&str, Rect, &str)> =
        [low, middle, top, apart].into_iter().zip(&looks).map(|(area, look)| ("Stamp", area, look.as_str())).collect();
    let o = page_with("", &notes);
    // For each of them, a place where only that one is, and which others were below it.
    for (at, others) in [
        ((104.0, 104.0), &["1", "2", "3"][..]),
        ((150.0, 62.0), &["2", "3"]),
        ((222.0, 94.0), &["3"]),
        ((304.0, 24.0), &["0", "1", "2"]),
    ] {
        let d = with(&o, [line(at.0, at.0 + 20.0, at.1)]);
        let area = Rect::new(at.0 - 3.0, at.1 - 3.0, at.0 + 23.0, at.1 + 3.0);
        same_outside(&shown(&o.d), &shown(&d), &d.pages[0], &[area]).unwrap_or_else(|e| panic!("{at:?}: {e}"));
        assert!(count(&shown(&d), area, RED) > 150, "{at:?}");
        assert_eq!(left(&d).0, others, "{at:?}");
    }
}

/// The icon of a comment is on top then, but the comment is still there.
#[test]
fn comments_below_a_note_stay_comments() {
    let (icon, stamp) = (Rect::new(100.0, 80.0, 120.0, 100.0), Rect::new(110.0, 80.0, 200.0, 120.0));
    let o = page_with("", &[("Text", icon, "1 1 0 rg 0 0 20 20 re f"), ("Stamp", stamp, "1 g 0 0 90 40 re f")]);
    let d = with(&o, [line(150.0, 180.0, 100.0)]);
    assert!(count(&shown(&d), Rect::new(147.0, 97.0, 183.0, 103.0), RED) > 200);
    assert_eq!(left(&d).0, ["0"]);
}

/// A marker that lies above a box colours it, also where that box becomes part of the page.
#[test]
fn a_box_below_a_marker_stays_below_it() {
    let (word, above) = (Rect::new(100.0, 80.0, 200.0, 120.0), Rect::new(150.0, 70.0, 250.0, 110.0));
    let filled = "0.8 0.9 1 rg 0 0 100 40 re f";
    let marker = "/Marker gs 1 1 0.4 rg 0 0 100 40 re f";
    for notes in [
        [("FreeText", word, filled), ("Highlight", above, marker)],
        [("Highlight", above, marker), ("FreeText", word, filled)],
    ] {
        let o = page_with("BT /F1 12 Tf 210 85 Td (Page) Tj ET", &notes);
        let d = with(&o, [line(110.0, 140.0, 100.0)]);
        let area = Rect::new(107.0, 97.0, 143.0, 103.0);
        same_outside(&shown(&o.d), &shown(&d), &d.pages[0], &[area]).unwrap_or_else(|e| panic!("{e}"));
        assert!(count(&shown(&d), area, RED) > 200);
    }
}

#[test]
fn longer_text_is_not_hidden_by_a_field_beside_it() {
    let filled = "1 1 0.8 rg 0 0 200 40 re f";
    let o = page_with("BT /F1 12 Tf 30 95 Td (1 December) Tj ET", &[("Widget", FIELD, filled)]);
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 December 2026, at noon");
    let saved = check(&o, &before, &b).unwrap();
    assert!(visible(&saved, "12 December 2026, at noon"));
    assert_eq!(left(&o.put(&b)).0, [""; 0]);
    // Shorter text doesn't get there.
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 Dec");
    check(&o, &before, &b).unwrap();
    assert_eq!(left(&o.put(&b)).0, ["0"]);
}

#[test]
fn a_field_is_back_when_the_text_goes() {
    let o = page_with("", &[("Widget", FIELD, "1 g 0 0 200 40 re f")]);
    let mut d = o.d.clone();
    let slot = d.set_edit(o.ids[0], None, Some(text(&o, 150.0, 95.0, "Jane")));
    assert_eq!(left(&d), (vec![], 0));
    d.set_edit(o.ids[0], Some(slot), None);
    assert_eq!(left(&d), (vec!["0".into()], 1));
}

/// Notes can be drawn larger than they are, turned, or as one of several states, and their page can be turned.
#[test]
fn fields_look_the_same_as_part_of_the_page() {
    for (matrix, bounds, turned) in [
        ([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 200.0, 40.0], 0),
        ([0.5, 0.0, 0.0, 0.5, 30.0, 10.0], [0.0, 0.0, 400.0, 80.0], 90),
        ([0.0, 1.0, -1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 40.0, 200.0], 270),
    ] {
        let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, "", |doc, page| {
            let mut state = |color: &str| {
                let look = dictionary! {
                    "Type" => "XObject", "Subtype" => "Form",
                    "BBox" => bounds.map(Object::from).to_vec(), "Matrix" => matrix.map(Object::from).to_vec(),
                    "Resources" => dictionary! { "Font" => dictionary! { "Helv" => helvetica() } },
                };
                let content = format!("{color} rg 0 0 400 400 re f 0 g BT /Helv 14 Tf 5 9 Td (Words) Tj ET");
                doc.add_object(Stream::new(look, content.into_bytes()))
            };
            let states: Dictionary = dictionary! { "Yes" => state("0.8 1 0.8"), "Off" => state("1 0.8 0.8") };
            let note = dictionary! {
                "Type" => "Annot", "Subtype" => "Widget", "F" => 4, "Rect" => numbers(FIELD), "FT" => "Btn",
                "T" => Object::string_literal("check"), "AS" => "Yes", "AP" => dictionary! { "N" => states },
            };
            page.set("Annots", vec![doc.add_object(note).into()]);
            page.set("Rotate", turned);
        });
        let o = open(page.build());
        let d = with(&o, [line(210.0, 260.0, 100.0)]);
        let area = Rect::new(207.0, 97.0, 263.0, 103.0);
        let (before, after) = (shown(&o.d), shown(&d));
        assert!(before.bgra != after.bgra);
        same_outside(&before, &after, &d.pages[0], &[area]).unwrap_or_else(|e| panic!("{turned}: {e}"));
        assert_eq!(left(&d).0.len(), 0, "{turned}");
    }
}

/// Draws a line through the middle of notes and fields in real files.
#[test]
fn real_files_show_what_is_added_over_their_notes() {
    for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let mut left = 12;
        for index in 0..source.page_ids.len().min(40) {
            let t = source.page_text(index);
            let is_note = |s: &&pdf_core::Stream| matches!(s.kind, StreamKind::Annotation { .. });
            let places: Vec<Rect> =
                t.streams.iter().filter(is_note).filter_map(|s| Some(s.start.clip?.bounds)).collect();
            for place in
                places.into_iter().filter(|p| p.width() > 12.0 && p.height() > 4.0 && t.area.contains(p.center()))
            {
                if left == 0 {
                    return Ok(());
                }
                left -= 1;
                let mut d = Document::default();
                let ids = d.insert(0, &source);
                let o = Open { d: d.only(&[ids[index]]), ids: vec![ids[index]], f: PageFonts::new(&source, index) };
                let (middle, half) = (place.center(), (place.width() / 2.0 - 3.0).min(30.0));
                let ends = [Point::new(middle.x - half, middle.y), Point::new(middle.x + half, middle.y)];
                let edit = Edit::Item(Item::ink(&[ends.to_vec()], 2.0, RED));
                let d = with(&o, [edit]);
                let area = Rect::from_points(ends[0], ends[1]).inflate(2.0, 2.0);
                let picture = |d: &Document| draw(&d.pages[0], SCALE as f32, None).unwrap();
                let (before, after) = (picture(&o.d), picture(&d));
                same_outside(&before, &after, &d.pages[0], &[area])
                    .map_err(|e| format!("page {index}, {place:?}: {e}"))?;
                // A tick or letter may still cross the line.
                let is_red = |&i: &u32| {
                    let at = d.pages[0].to_view() * ends[0].lerp(ends[1], f64::from(i) / 40.0);
                    let seen = pixel(&after, at.x * SCALE, at.y * SCALE);
                    seen.iter().zip(RED).all(|(a, b)| a.abs_diff(b) < 60)
                };
                let red = (0..=40).filter(is_red).count();
                if red < 25 {
                    return Err(format!("page {index}, {place:?}: only {red} of 41 points are visible"));
                }
            }
        }
        Ok(())
    });
}
