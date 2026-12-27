//! Smaller files: a dialog shows the size of every choice, and the app remembers what you chose.

mod common;

use common::{
    pdf::{Dice, PdfBuilder, simple},
    *,
};
use gpui::*;
use image::{ExtendedColorType, RgbImage, codecs::jpeg::JpegEncoder};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_app::{SaveLocked, SaveSmaller};
use pdf_core::{SaveOptions, Shrink, to_bytes_with};
use std::{
    path::{Path, PathBuf},
    prelude::v1::test,
    slice::from_ref,
};

const LEVELS: [Shrink; 4] = [Shrink::None, Shrink::Light, Shrink::Medium, Shrink::Strong];

/// A page with a photo that's two inches wide and has 600 pixels for each of them.
fn photo_page(name: &str) -> PathBuf {
    let mut dice = Dice(5);
    let photo = RgbImage::from_fn(1200, 900, |x, y| {
        let noise = dice.roll(12) as u32;
        [(x / 6 + noise) as u8, (y / 4 + noise) as u8, 90 + noise as u8].into()
    });
    let mut data = vec![];
    JpegEncoder::new_with_quality(&mut data, 95).encode(&photo, 1200, 900, ExtendedColorType::Rgb8).unwrap();
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => 1200, "Height" => 900, "BitsPerComponent" => 8,
        "ColorSpace" => "DeviceRGB", "Filter" => "DCTDecode",
    };
    let builder = PdfBuilder::new().page_with(400., 300., "q 144 0 0 108 20 20 cm /P Do Q", |doc, page| {
        let picture = doc.add_object(Stream::new(dict, data));
        page.set("Resources", dictionary! { "XObject" => dictionary! { "P" => picture } });
    });
    file(name, &builder.build())
}

/// How many pixels the picture in a file has in a row.
fn width(path: &Path) -> i64 {
    let doc = lopdf::Document::load(path).unwrap();
    let width = |dict: &Dictionary| dict.get(b"Width").and_then(Object::as_i64).ok();
    doc.objects.values().find_map(|o| width(&o.as_stream().ok()?.dict)).unwrap()
}

fn open_dialog(s: &mut Screen) {
    s.act(SaveSmaller);
    s.wait(1.);
}

/// What's chosen in the dialog, if it's there.
fn level(s: &mut Screen) -> Option<Shrink> {
    s.how(|d, cx| d.chosen(cx)).flatten().map(|how| how.shrink)
}

#[test]
fn sizes_are_shown_first() {
    let mut s = Screen::new(&[photo_page("ticket.pdf")]);
    open_dialog(&mut s);
    let document = s.project(|p, _| p.document().clone());
    let sizes = LEVELS
        .map(|shrink| Some(to_bytes_with(&document, &SaveOptions { shrink, ..Default::default() }).unwrap().len()));
    assert_eq!(s.how(|d, _| d.sizes()), Some(sizes));
    // You asked for a smaller file, so that's what you get if you don't choose anything else.
    assert_eq!(level(&mut s), Some(Shrink::Medium));
    s.shot("smaller");
    s.dark();
    s.shot("smaller-dark");
}

#[test]
fn a_smaller_file_stays_small() {
    let ticket = photo_page("ticket.pdf");
    let mut s = Screen::new(from_ref(&ticket));
    let small = ticket.with_file_name("small.pdf");
    let suggested = s.save_to(Some(small.clone()));
    open_dialog(&mut s);
    s.keys("up");
    assert_eq!(level(&mut s), Some(Shrink::Light));
    s.keys("up up down down down down enter");
    s.wait(1.);
    assert_eq!(s.how(|_, _| ()), None);
    assert_eq!(suggested.borrow().as_deref(), Some(&*ticket.with_file_name("ticket (smaller).pdf")));
    assert_eq!(width(&small), 192);
    assert!(s.project(|p, _| p.is_saved()));
    // Saving again after a change doesn't bring the large picture back.
    s.keys("cmd-r cmd-s");
    assert!(s.project(|p, _| p.is_saved()));
    assert_eq!(width(&small), 192);
    assert_eq!(s.question(), None);
    // The next time, it starts with the last choice.
    open_dialog(&mut s);
    assert_eq!(level(&mut s), Some(Shrink::Strong));
    s.keys("escape");
    s.wait(1.);
    s.act(SaveLocked);
    s.wait(1.);
    assert_eq!(s.how(|d, _| d.sizes()[3]).flatten().map(|size| size < 10_000), Some(true));
    s.type_text("a");
    s.keys("tab a");
    assert_eq!(level(&mut s), Some(Shrink::Strong));
    s.keys("escape");
    s.wait(1.);
    // But a plain copy has everything.
    let large = ticket.with_file_name("large.pdf");
    s.save_to(Some(large.clone()));
    s.keys("cmd-shift-s");
    assert_eq!((width(&large), width(&small)), (1200, 192));
    s.keys("cmd-r cmd-s");
    assert_eq!(width(&large), 1200);
}

#[test]
fn nothing_is_saved_unless_you_say_so() {
    let ticket = photo_page("ticket.pdf");
    let mut s = Screen::new(from_ref(&ticket));
    let asked = s.save_to(None);
    open_dialog(&mut s);
    s.keys("down escape");
    s.wait(1.);
    assert_eq!((s.how(|_, _| ()), asked.borrow().clone()), (None, None));
    // It's asked again, but only once if you ask twice.
    let twice = |_: AnyView, window: &mut Window, cx: &mut App| {
        (0..2).for_each(|_| window.dispatch_action(Box::new(SaveSmaller), cx));
    };
    s.cx.update_window(s.window, twice).unwrap();
    s.wait(1.);
    assert!(s.has_dialog());
    s.keys("escape");
    s.wait(1.);
    assert!(!s.has_dialog());
    // Without a place there's no file either, and Save still means a new one.
    open_dialog(&mut s);
    s.keys("down enter");
    s.wait(1.);
    assert!(asked.borrow().is_some());
    assert_eq!(s.project(|p, _| p.path().map(Path::to_path_buf)), None);
    // An empty window has nothing to save.
    let mut s = Screen::new(&[]);
    open_dialog(&mut s);
    assert_eq!(s.how(|_, _| ()), None);
}

#[test]
fn it_says_when_nothing_gets_smaller() {
    let mut s = Screen::new(&[file("text.pdf", &simple("Seat 14C", 1))]);
    open_dialog(&mut s);
    assert_eq!(s.how(|d, _| d.is_small_already()), Some(true));
    s.shot("nothing-smaller");
    let mut s = Screen::new(&[photo_page("ticket.pdf")]);
    open_dialog(&mut s);
    assert_eq!(s.how(|d, _| d.is_small_already()), Some(false));
}

#[test]
fn the_arrow_beside_the_button_leads_there() {
    let ticket = photo_page("ticket.pdf");
    let mut s = Screen::new(from_ref(&ticket));
    let copy = ticket.with_file_name("copy.pdf");
    let from_menu = |s: &mut Screen, y: f32| {
        s.click(point(px(1079.), px(26.)));
        s.wait(1.);
        s.shot("save-menu");
        s.click(point(px(1023.), px(y)));
        s.wait(1.);
    };
    s.save_to(Some(copy.clone()));
    from_menu(&mut s, 55.);
    assert_eq!((s.how(|_, _| ()), width(&copy)), (None, 1200));
    // The whole row counts, also where it says how large the file will be.
    from_menu(&mut s, 79.);
    for (x, y, wanted) in [(383., 170., Shrink::Light), (740., 252., Shrink::Strong), (600., 211., Shrink::Medium)] {
        s.click(point(px(x), px(y)));
        assert_eq!(level(&mut s), Some(wanted));
    }
    s.click(point(px(644.), px(342.)));
    s.wait(1.);
    assert_eq!((s.how(|_, _| ()), width(&copy)), (None, 1200), "it was cancelled");
    from_menu(&mut s, 79.);
    s.click(point(px(383.), px(170.)));
    s.click(point(px(716.), px(342.)));
    s.wait(1.);
    assert_eq!((s.how(|_, _| ()), width(&copy)), (None, 440));
    // The menu is there as well when there's nothing new to save.
    assert!(s.project(|p, _| p.is_saved()));
    from_menu(&mut s, 79.);
    assert!(s.how(|_, _| ()).is_some());
    let mut s = Screen::sized(&[ticket], size(px(760.), px(520.)));
    open_dialog(&mut s);
    s.shot("smaller-narrow");
}
