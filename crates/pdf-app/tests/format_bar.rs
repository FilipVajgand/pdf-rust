//! The bar that changes how text looks.

mod common;

use common::{pdf::PdfBuilder, *};
use gpui::*;
use pdf_core::{Align, Color, FontUse, TextBox, installed};
use std::prelude::v1::test;

#[test]
fn bar_changes_selected_words() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding starts at gate 14"))]);
    let word = s.find(0, "starts").center();
    s.click_with(word, NONE, 2);
    s.shot("bar");
    s.click(bar("bold"));
    assert_eq!(fonts_of(&mut s, "starts"), ["Helvetica-Bold"]);
    assert_eq!(
        (fonts_of(&mut s, "Boarding"), fonts_of(&mut s, "gate")),
        (vec!["Helvetica".into()], vec!["Helvetica".into()])
    );
    // The words are still selected, and the keyboard still goes to them.
    assert_eq!(s.selected_text(), "starts");
    s.keys("cmd-b");
    assert_eq!(fonts_of(&mut s, "starts"), ["Helvetica"]);
    s.click(bar("larger"));
    s.click(bar("larger"));
    let size = |s: &mut Screen, word: &str| {
        let b = s.boxes(0).into_iter().find(|b| b.text().contains(word)).unwrap();
        let i = b.text()[..b.text().find(word).unwrap()].chars().count();
        b.styles[b.chars[i].style].size
    };
    assert_eq!((size(&mut s, "starts"), size(&mut s, "gate")), (14., 12.));
    s.click(bar("smaller"));
    assert_eq!(size(&mut s, "starts"), 13.);
    s.type_text("ends");
    assert_eq!(s.lines(0), ["Boarding ends at gate 14"]);
}

#[test]
fn bar_shows_what_is_selected() {
    let content = "BT /F1 12 Tf 50 200 Td (Boarding ) Tj /F3 20 Tf (starts ) Tj /F1 12 Tf 1 0 0 rg (at nine) Tj ET";
    let b = PdfBuilder::new().font("F1", "Helvetica").font("F3", "Times-Bold");
    let mut s = Screen::new(&[file("mixed.pdf", &b.page(400., 300., content).build())]);
    s.click_after("Board");
    let shown = |s: &mut Screen| s.editor(|e, _, _| e.shown());
    let mixed = shown(&mut s);
    assert_eq!((mixed.family, mixed.size, mixed.color, mixed.bold), (None, None, None, false));
    // "Several fonts"
    let fonts = |s: &mut Screen| {
        let shot = s.shot("bar");
        let at = bar("font");
        (0..320).map(|i| color(&shot, at + point(px(-80. + i as f32 / 2.), px(0.)))).collect::<Vec<_>>()
    };
    let several = fonts(&mut s);
    let words = ["Boarding", "starts"].map(|word| s.find(0, word).center());
    s.click_with(words[0], NONE, 2);
    assert_eq!((shown(&mut s).family.as_deref(), shown(&mut s).size), (Some("Helvetica"), Some(12.)));
    assert!(fonts(&mut s) != several);
    s.click_with(words[1], NONE, 2);
    let word = shown(&mut s);
    assert_eq!((word.family.as_deref(), word.size, word.bold), (Some("Times"), Some(20.), true));
    // Enter in the field for the size leaves it as it is.
    s.click(bar("size"));
    s.keys("enter");
    assert_eq!(shown(&mut s).size, Some(20.));
    s.keys("cmd-a");
    assert!(fonts(&mut s) == several);
}

#[test]
fn bar_takes_any_sensible_size() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.click_after("Boarding");
    let sizes = [("12,5", 12.5), ("abc", 12.5), ("-3", 12.5), ("0", 12.5), ("5000", 999.), ("0.2", 1.), ("14.5", 14.5)];
    for (typed, size) in sizes {
        s.click(bar("size"));
        s.keys("cmd-a");
        s.type_text(typed);
        s.keys("enter");
        assert_eq!(s.editor(|e, _, _| e.shown().size), Some(size), "{typed}");
    }
}

#[test]
fn bold_that_no_font_has() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    s.type_text("𓀀");
    s.keys("shift-left");
    let before = s.told().len();
    s.click(bar("bold"));
    s.keys("cmd-i");
    let looks = ["bold", "italic"].map(|look| format!("No font on this Mac has these letters in {look}."));
    assert_eq!(s.told()[before..], looks);
}

#[test]
fn bar_changes_the_whole_box_without_a_selection() {
    let mut s = Screen::new(&[page(&[at(50., 200., "Boarding at 14"), at(50., 100., "Seat 7A")].concat())]);
    s.click_after("Boarding");
    s.click(bar("size"));
    s.keys("cmd-a");
    s.type_text("20");
    s.keys("enter");
    let sizes: Vec<f64> = s.boxes(0).iter().map(|b| b.styles[0].size).collect();
    assert_eq!(sizes, [20., 12.]);
    // The keyboard is back in the text.
    s.type_text("!");
    assert_eq!(s.lines(0)[0], "Boarding! at 14");
    // Also after a click on something else, with the field still open.
    s.click(bar("size"));
    s.click(bar("right"));
    s.type_text("!");
    assert_eq!(s.lines(0)[0], "Boarding!! at 14");
    s.keys("backspace");
    s.keys("cmd-i");
    assert_eq!(fonts_of(&mut s, "Boarding!"), ["Helvetica-Oblique"]);
}

#[test]
fn bar_changes_the_color() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.click_after("Boarding");
    // The first row starts with black, the second one with red.
    let place = bar("color") + point(px(6.), px(60.));
    let closed = color(&s.shot("colors-closed"), place);
    s.click(bar("color"));
    s.wait(0.5);
    assert_ne!(color(&s.shot("colors"), place), closed);
    s.click(place);
    let red = |b: &TextBox| match b.styles[0].color {
        Color::File { seen: Some([r, g, b, _]), .. } => r > 180 && g < 80 && b < 80,
        other => panic!("{other:?}"),
    };
    assert!(red(&s.boxes(0)[0]), "{:?}", s.boxes(0)[0].styles[0].color);
    s.wait(0.5);
    assert_eq!(color(&s.shot("colors-closed"), place), closed, "the colors are gone");
    s.type_text("s");
    assert_eq!(s.lines(0), ["Boardings at 14"]);
}

#[test]
fn bar_offers_the_colors_on_the_page() {
    let content = "BT /F1 12 Tf 50 200 Td 1 0 0 rg (Red) Tj 3 Tr 0 0 1 rg (Hidden) Tj 0 Tr 0 g 0 -20 Td (Black) Tj ET";
    let mut s = Screen::new(&[page(content)]);
    s.click_after("Black");
    assert_eq!(s.editor(|e, _, _| e.colors()), [[255, 0, 0], [0; 3]]);
}

#[test]
fn bar_aligns_the_box() {
    let mut s = Screen::new(&[page(&at(150., 200., "Total 12"))]);
    let before = s.find(0, "Total 12");
    s.click_after("Total 12");
    s.click(bar("right"));
    assert_eq!(s.editor(|e, _, _| e.text().align), Align::Right);
    s.type_text("5.00");
    let after = s.find(0, "Total 125.00");
    assert!(is_near(after.right(), before.right(), 1.) && after.left() < before.left() - px(10.));
}

#[test]
fn bar_fits_the_smallest_window() {
    let mut s = Screen::sized(&[page(&at(50., 200., "Boarding at 14"))], size(px(680.), px(420.)));
    let word = s.find(0, "at").center();
    s.click(word);
    s.shot("smallest");
    // Only the list of fonts gets narrower.
    let off = 1100. - 680. - (1100. - 219. - 532.);
    s.click(bar("justify") - point(px(off), px(0.)));
    assert_eq!(s.editor(|e, _, _| e.text().align), Align::Justify);
    s.click(bar("bold") - point(px(off), px(0.)));
    assert_eq!(fonts_of(&mut s, "Boarding"), ["Helvetica-Bold"]);
}

#[test]
fn bar_lists_the_fonts() {
    let mut s = Screen::new(&[sample("chrome-letter.pdf")]);
    s.click_after("Signed on 1");
    s.click(bar("font"));
    s.wait(0.5);
    s.shot("fonts");
    s.type_text("courier new");
    s.wait(0.5);
    s.shot("fonts-found");
    s.keys("enter");
    let font = s.editor(|e, _, _| e.text().font(0));
    let FontUse::Installed(face) = font else { panic!("{font:?}") };
    assert_eq!(installed().face(face).family, "Courier New");
    s.type_text("2");
    assert!(s.lines(0).contains(&"Signed on 12 December 2026 in Paris".to_owned()), "{:?}", s.lines(0));
}
