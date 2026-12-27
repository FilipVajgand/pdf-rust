mod common;

use common::{BLACK, PdfBuilder, WHITE, open, pixel, text_page};
use lopdf::{Object, Stream, dictionary};
use pdf_core::{Bitmap, Part, draw, installed, kurbo::Point};
use std::{sync::mpsc, time::Duration};

#[test]
fn draws_a_rectangle_where_expected() {
    let d = open(PdfBuilder::new().page(200.0, 100.0, "1 0 0 rg 20 30 50 40 re f").build());
    let b = draw(&d.pages[0], 2.0, None).unwrap();
    assert_eq!((b.width, b.height), (400, 200));
    assert_eq!(pixel(&b, 90.0, 100.0), [255, 0, 0]);
    for (x, y) in [(37.0, 100.0), (143.0, 100.0), (90.0, 57.0), (90.0, 143.0)] {
        assert_eq!(pixel(&b, x, y), WHITE, "{x},{y}");
    }
}

#[test]
fn a_part_equals_the_same_cut_from_the_whole() {
    let content = format!("{} 0.2 0.5 0.9 rg 100 650 m 300 760 400 500 200 600 c f", text_page("Flight LH 1234"));
    let d = open(PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, &content).build());
    let whole = draw(&d.pages[0], 1.5, None).unwrap();
    let part = Part { x: 101, y: 37, width: 340, height: 303 };
    let cut = draw(&d.pages[0], 1.5, Some(part)).unwrap();
    assert_eq!((cut.width, cut.height), (340, 303));
    let mut worst = 0;
    for y in 0..part.height {
        for x in 0..part.width {
            let a = pixel(&whole, (x + part.x) as f64, (y + part.y) as f64);
            let b = pixel(&cut, x as f64, y as f64);
            worst = worst.max((0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap());
        }
    }
    assert_eq!(worst, 0, "tiles must join up without a visible seam");
}

#[test]
fn rotated_and_cropped_pages_map_points_to_where_they_are_drawn() {
    for own in [0, 90, 180, 270] {
        let file = PdfBuilder::new().page_with(400.0, 500.0, "0 g 100 100 10 10 re f", |_, page| {
            page.set("CropBox", vec![50.into(), 60.into(), 350.into(), 460.into()]);
            page.set("Rotate", own);
        });
        let mut d = open(file.build());
        let id = d.pages[0].id;
        for turns in 0..4 {
            let page = &d.pages[0];
            let b = draw(page, 1.0, None).unwrap();
            let size = page.size();
            assert_eq!(size, if (own / 90 + turns) % 2 == 0 { (300.0, 400.0) } else { (400.0, 300.0) });
            assert_eq!((b.width as f64, b.height as f64), size);
            let p = page.to_view() * Point::new(105.0, 105.0);
            assert_eq!(pixel(&b, p.x, p.y), BLACK, "own {own} turns {turns}");
            for (dx, dy) in [(9.0, 0.0), (-9.0, 0.0), (0.0, 9.0), (0.0, -9.0)] {
                assert_eq!(pixel(&b, p.x + dx, p.y + dy), WHITE, "own {own} turns {turns}");
            }
            d.rotate(&[id], 1);
        }
    }
}

#[test]
fn turning_a_page_right_puts_its_top_on_the_right() {
    let mut d = open(PdfBuilder::new().page(200.0, 100.0, "0 g 0 90 200 10 re f").build());
    d.rotate(&[d.pages[0].id], 1);
    let b = draw(&d.pages[0], 1.0, None).unwrap();
    assert_eq!((b.width, b.height), (100, 200));
    assert_eq!((pixel(&b, 95.0, 100.0), pixel(&b, 5.0, 100.0)), (BLACK, WHITE));
}

#[test]
fn finds_installed_fonts_by_any_of_their_names() {
    let fonts = installed();
    let name = |n: &str, bold, italic| fonts.by_name(n, bold, italic).map(|f| fonts.face(f).postscript.clone());
    for (asked, bold, italic, expected) in [
        ("Georgia", false, false, "Georgia"),
        ("Georgia,Bold", false, false, "Georgia-Bold"),
        ("Georgia", true, true, "Georgia-BoldItalic"),
        ("ABCDEF+Georgia-Italic", false, false, "Georgia-Italic"),
        ("ArialMT", false, false, "ArialMT"),
        ("Arial-BoldMT", false, false, "Arial-BoldMT"),
        ("Arial,BoldItalic", false, false, "Arial-BoldItalicMT"),
        ("Arial", false, false, "ArialMT"),
        ("TimesNewRoman", false, false, "TimesNewRomanPSMT"),
        ("TimesNewRomanPS-BoldMT", false, false, "TimesNewRomanPS-BoldMT"),
        ("Times New Roman", true, false, "TimesNewRomanPS-BoldMT"),
        ("CourierNew,Bold", false, false, "CourierNewPS-BoldMT"),
        ("Helvetica-Oblique", false, false, "Helvetica-Oblique"),
        ("Times-Roman", false, false, "Times-Roman"),
    ] {
        assert_eq!(name(asked, bold, italic).as_deref(), Some(expected), "{asked}");
    }
    assert_eq!(name("ABCDEF+NoSuchFont", false, false), None);
    assert_eq!(name("", false, false), None);
}

#[test]
fn lists_font_families_without_the_hidden_ones() {
    let families = installed().families();
    assert!(families.iter().any(|f| f == "Georgia") && families.iter().any(|f| f == "Arial"));
    assert!(families.iter().all(|f| !f.starts_with('.')));
    assert!(families.is_sorted_by_key(|f| f.to_lowercase()));
}

#[test]
fn fonts_that_are_not_embedded_use_the_mac_font() {
    let draw_with = |font: &str| {
        let mut b = PdfBuilder::new();
        let id = b.doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => font, "Encoding" => "WinAnsiEncoding",
        });
        let page = b.page_with(300.0, 100.0, "BT /F1 40 Tf 20 40 Td (Gate 42) Tj ET", |_, page| {
            let fonts = dictionary! { "F1" => id };
            page.set("Resources", dictionary! { "Font" => fonts });
        });
        draw(&open(page.build()).pages[0], 1.0, None).unwrap().bgra
    };
    let georgia = draw_with("Georgia-Bold");
    assert!(georgia == draw_with("Georgia,Bold"));
    assert!(georgia != draw_with("TimesNewRomanPS-BoldMT"));
}

#[test]
fn broken_content_draws_without_a_crash() {
    let junk = "q q q BT /Nope 12 Tf (x) Tj [ ( ) << >> /A 1e99 0 0 1 2 3 cm 5 5 re W n /X Do BI ID EI \u{1}";
    let d = open(PdfBuilder::new().page(100.0, 100.0, junk).build());
    assert_eq!(draw(&d.pages[0], 1.0, None).unwrap().width, 100);
}

#[test]
fn a_pattern_much_larger_than_its_steps_is_drawn_anyway() {
    // One damaged number can ask for billions of copies on top of each other.
    let far = 429_496_729_643_i64;
    for area in [[0, 0, far, 10], [far, 10, 0, 0], [0, 0, 10, far], [-far, -far, 10, 10], [0, 0, far, far]] {
        let file = PdfBuilder::new().page_with(200.0, 100.0, "/Pattern cs /P1 scn 0 0 200 100 re f", |doc, page| {
            let pattern = dictionary! {
                "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1,
                "BBox" => area.map(Object::from).to_vec(), "XStep" => 10, "YStep" => 10,
                "Resources" => dictionary! {},
            };
            let pattern = doc.add_object(Stream::new(pattern, b"1 0 0 rg 0 0 5 5 re f".to_vec()));
            page.set("Resources", dictionary! { "Pattern" => dictionary! { "P1" => pattern } });
        });
        let page = open(file.build()).pages[0].clone();
        let (done, wait) = mpsc::channel();
        std::thread::spawn(move || done.send(draw(&page, 1.0, None)));
        let b = wait.recv_timeout(Duration::from_secs(5)).expect("it takes too long").unwrap();
        for (x, y, color) in [(12.0, 97.0, [255, 0, 0]), (17.0, 97.0, WHITE), (12.0, 92.0, WHITE)] {
            assert_eq!(pixel(&b, x, y), color, "{area:?}: {x},{y}");
        }
    }
}

#[test]
fn refuses_impossible_sizes() {
    let d = open(PdfBuilder::new().page(100.0, 100.0, "").build());
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 1000.0] {
        assert!(draw(&d.pages[0], scale, None).is_err(), "{scale}");
    }
    // A small part of a hugely magnified page is fine.
    let part = Part { x: 90_000, y: 90_000, width: 64, height: 64 };
    assert!(draw(&d.pages[0], 1000.0, Some(part)).is_ok());
}

#[test]
fn drawing_works_from_any_thread() {
    fn check<T: Send + Sync>() {}
    check::<pdf_core::Document>();
    check::<Bitmap>();
}
