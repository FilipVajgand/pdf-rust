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

/// Click the size and type another one, without selecting the old one first.
#[test]
fn a_click_selects_the_whole_size() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.click_after("Boarding");
    let field = bar("size");
    let end = field + point(px(10.), px(0.));
    let size = |s: &mut Screen| s.editor(|e, _, _| e.shown().size).unwrap();
    // A double click on a word would only take what's behind the point.
    for (clicks, typed) in [(1, "12.5"), (1, "14.5"), (2, "16.5"), (3, "18.5")] {
        s.click_with(field, NONE, clicks);
        s.type_text(typed);
        s.keys("enter");
        assert_eq!(size(&mut s).to_string(), typed, "{clicks} clicks");
    }
    // Another click goes between the digits.
    s.click(field);
    s.wait(1.);
    s.click(end);
    s.keys("backspace");
    s.type_text("7");
    s.keys("enter");
    assert_eq!(size(&mut s), 18.7);
    // Digits that you choose with the mouse are the ones you mean.
    s.drag(end, field + point(px(3.), px(0.)));
    s.type_text(".2");
    s.keys("enter");
    assert_eq!(size(&mut s), 18.2);
}

/// Types a size for the first of two texts. `leave` is what happens next. Returns their sizes then.
fn sizes_after(leave: impl FnOnce(&mut Screen)) -> (Screen, Vec<f64>) {
    let mut s = Screen::new(&[page(&[at(50., 200., "Boarding at 14"), at(50., 100., "Seat 7A")].concat())]);
    s.click_after("Boarding");
    s.click(bar("size"));
    s.keys("cmd-a");
    s.type_text("20");
    leave(&mut s);
    let sizes = s.boxes(0).iter().map(|b| b.styles[0].size).collect();
    (s, sizes)
}

#[test]
fn a_typed_size_counts_however_you_go_on() {
    type Way<'a> = (&'a str, &'a dyn Fn(&mut Screen), f64);
    let beside = point(px(900.), px(600.));
    let ways: [Way; 12] = [
        ("Enter", &|s| s.keys("enter"), 20.),
        ("Tab", &|s| s.keys("tab"), 20.),
        ("Tab back", &|s| s.keys("shift-tab"), 20.),
        ("the same text", &|s| s.click_after("Board"), 20.),
        ("another text", &|s| s.click_after("Seat"), 20.),
        ("beside the text", &|s| s.click(beside), 20.),
        ("a right click", &|s| s.right_click(beside), 20.),
        ("the title", &|s| s.click(point(px(500.), px(4.))), 20.),
        ("larger", &|s| s.click(bar("larger")), 21.),
        ("a tool", &|s| s.act(pdf_app::AddText), 20.),
        ("a dialog", &|s| s.act(pdf_app::Sign), 20.),
        ("Escape", &|s| s.keys("escape"), 12.),
    ];
    for (name, leave, size) in ways {
        let (mut s, sizes) = sizes_after(leave);
        assert_eq!(sizes, [size, 12.], "{name}");
        if s.has_dialog() {
            s.keys("escape");
            s.wait(1.);
        }
        // It's one step, however often you've left the field since.
        s.click_after("Board");
        s.keys(if name == "larger" { "cmd-z cmd-z" } else { "cmd-z" });
        let first = s.boxes(0).iter().find(|b| b.text().starts_with("Board")).unwrap().styles[0].size;
        assert_eq!(first, 12., "{name}: undone");
    }
}

/// Then the field still has the keyboard when you come back.
#[test]
fn half_a_size_does_not_count_while_another_window_is_in_front() {
    let (mut s, _) = sizes_after(|s| s.keys("backspace"));
    let first = s.here();
    let second = s.open_window(page(&at(50., 200., "Another one")));
    s.activate(&second);
    s.go_to(&first);
    s.activate(&first);
    assert_eq!(s.boxes(0)[0].styles[0].size, 12.);
    s.type_text("4");
    s.keys("enter");
    assert_eq!(s.boxes(0)[0].styles[0].size, 24.);
    s.keys("cmd-z");
    assert!(s.boxes(0).iter().all(|b| b.styles[0].size == 12.));
}

#[test]
fn the_keyboard_goes_from_the_size_back_to_the_text() {
    for key in ["enter", "tab", "shift-tab", "escape"] {
        let (mut s, _) = sizes_after(|s| s.keys(key));
        s.type_text("!");
        assert_eq!(s.lines(0)[0], "Boarding! at 14", "{key}");
    }
}

#[test]
fn the_keyboard_comes_back_from_an_open_list() {
    let title = point(px(500.), px(4.));
    for control in ["font", "color"] {
        for with_mouse in [false, true] {
            let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
            s.click_after("Boarding");
            let closed = s.shot("list-closed");
            s.click(bar(control));
            s.wait(0.5);
            assert!(s.shot("list-open") != closed, "{control}");
            if with_mouse {
                s.click(title)
            } else {
                s.keys("escape")
            }
            s.wait(0.5);
            s.type_text("!");
            assert_eq!(s.lines(0), ["Boarding! at 14"], "{control}, with the mouse: {with_mouse}");
        }
    }
}

#[test]
fn a_size_that_makes_no_sense_goes_away() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.click_after("Boarding");
    let field = |s: &mut Screen| {
        let shot = s.shot("size-field");
        let at = bar("size");
        (0..80).map(|i| color(&shot, at + point(px(-20. + i as f32 / 2.), px(0.)))).collect::<Vec<_>>()
    };
    let before = field(&mut s);
    for key in ["enter", "tab", "escape"] {
        s.click(bar("size"));
        s.keys("cmd-a");
        s.type_text("abc");
        s.keys(key);
        s.wait(1.);
        assert!(field(&mut s) == before, "{key}: it still says abc");
    }
}

#[test]
fn a_typed_size_is_saved() {
    let target = file("a.pdf", b"").with_file_name("result.pdf");
    let size = |path: &std::path::Path| {
        let t = pdf_core::Source::open(path, None).ok().unwrap().page_text(0);
        TextBox::from_block(&t, &t.blocks()[0]).styles[0].size
    };
    let (mut s, _) = sizes_after(|s| {
        s.save_to(Some(target.clone()));
        s.keys("cmd-s");
    });
    assert_eq!((size(&target), s.project(|p, _| p.is_saved())), (20., true));
    // It's a change, so closing asks about it.
    s.click(bar("size"));
    s.keys("cmd-a");
    s.type_text("30");
    s.keys("cmd-w");
    assert!(s.question().is_some());
    s.answer("Save");
    assert_eq!(size(&target), 30.);
}

#[test]
fn quitting_asks_about_a_typed_size() {
    let (mut s, _) = sizes_after(|s| s.act(pdf_app::Quit));
    assert!(s.question().is_some());
    s.answer("Cancel");
    assert_eq!(s.boxes(0)[0].styles[0].size, 20.);
}

/// After a click on the title, the field still has the keyboard. The old size is a new one by then.
#[test]
fn a_typed_size_can_be_taken_back_in_its_field() {
    let (mut s, sizes) = sizes_after(|s| s.click(point(px(500.), px(4.))));
    assert_eq!(sizes[0], 20.);
    s.keys("cmd-a");
    s.type_text("12");
    s.keys("enter");
    assert_eq!(s.boxes(0)[0].styles[0].size, 12.);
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
