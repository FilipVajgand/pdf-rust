//! Editing text in the window. What counts is what the saved file would say.
#![allow(clippy::cloned_ref_to_slice_refs)]

mod common;

use common::{CMD, SHIFT, Screen, color, file, pdf::PdfBuilder};
use gpui::*;
use pdf_core::{Align, Color, FontUse, TextBox, installed};
use std::{path::PathBuf, prelude::v1::test};

const NONE: Modifiers = Modifiers { control: false, alt: false, shift: false, platform: false, function: false };
/// The outline of a box that's in the way: #D98A00.
const AMBER: [u8; 3] = [0xD9, 0x8A, 0x00];

fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pdf-core/tests/files").join(name)
}

fn page(content: &str) -> PathBuf {
    let b = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold");
    file("page.pdf", &b.page(400.0, 300.0, content).build())
}

fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n")
}

fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 14.0 * i as f64, text)).collect()
}

const PARAGRAPH: [&str; 3] = ["Please arrive at the airport at", "least two hours before your", "flight leaves."];

fn is_near(a: Pixels, b: Pixels, off: f32) -> bool {
    f32::from(a - b).abs() < off
}

/// The fonts that a word is written with in the saved file.
fn fonts_of(s: &mut Screen, word: &str) -> Vec<String> {
    let t = s.saved(0);
    let boxes: Vec<TextBox> = t.blocks().iter().map(|b| TextBox::from_block(&t, b)).collect();
    let b = boxes.iter().find(|b| b.text().contains(word)).unwrap();
    let start = b.text()[..b.text().find(word).unwrap()].chars().count();
    let chars = &b.chars[start..start + word.chars().count()];
    let mut fonts: Vec<String> =
        chars.iter().filter_map(|c| c.was?.letter).map(|l| t.fonts[t.letters[l].font].name.clone()).collect();
    fonts.dedup();
    fonts
}

// Typing

#[test]
fn type_two_into_date() {
    let mut s = Screen::new(&[sample("chrome-letter.pdf")]);
    s.click_after("Signed on 1");
    assert_eq!(s.around_caret(), ("Signed on 1".into(), " December 2026 in Paris".into()));
    s.type_text("2");
    assert!(s.lines(0).contains(&"Signed on 12 December 2026 in Paris".to_owned()), "{:?}", s.lines(0));
    assert_eq!(s.around_caret().0, "Signed on 12");
    s.shot("typed-date");
    // The caret is where the next letter goes.
    let (caret, digits) = (s.caret(), s.find(0, "12"));
    assert!(is_near(caret.left(), digits.right(), 1.5), "{caret:?} {digits:?}");
    assert!(caret.top() < digits.center().y && caret.bottom() > digits.center().y);
}

#[test]
fn the_picture_shows_what_was_typed() {
    let mut s = Screen::new(&[page(&at(50., 200., "1 December"))]);
    s.click_after("1 December");
    s.type_text("MMMM");
    let typed = s.find(0, "MMMM");
    let shot = s.shot("typed");
    let is_dark = |x: u32| {
        let y = (f32::from(typed.top()) * 2.) as u32..(f32::from(typed.bottom()) * 2.) as u32;
        y.into_iter().any(|y| shot.get_pixel(x, y).0[..3].iter().all(|c| *c < 90))
    };
    let xs = (f32::from(typed.left()) * 2.) as u32..(f32::from(typed.right()) * 2.) as u32;
    assert!(xs.filter(|x| is_dark(*x)).count() > 40);
}

#[test]
fn click_types_where_it_points_and_elsewhere_ends_it() {
    let mut s = Screen::new(&[page(&[at(50., 200., "Gate 14"), at(50., 100., "Seat 7A")].concat())]);
    s.click_after("Gate ");
    s.type_text("B");
    s.click_after("Seat 7");
    s.type_text("7");
    assert_eq!(s.lines(0), ["Gate B14", "Seat 77A"]);
    let page = s.page(0);
    s.click(page.origin + point(page.size.width - px(20.), page.size.height - px(20.)));
    assert!(!s.is_editing());
    s.type_text("x");
    assert_eq!(s.lines(0), ["Gate B14", "Seat 77A"]);
    // A changed box can be changed again.
    s.click_after("Gate B");
    s.type_text("2");
    assert_eq!(s.lines(0), ["Gate B214", "Seat 77A"]);
    assert_eq!(s.project(|p, _| p.document().pages[0].edits().len()), 2);
}

#[test]
fn looking_at_text_changes_nothing() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate");
    s.keys("shift-left left right cmd-c escape escape");
    assert!(s.project(|p, _| p.is_saved() && p.document().pages[0].edits().is_empty()));
}

#[test]
fn deleting_and_new_lines() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding starts at gate 14"))]);
    s.click_after("gate 14");
    s.keys("backspace backspace");
    assert_eq!(s.lines(0), ["Boarding starts at gate"]);
    s.keys("alt-backspace");
    assert_eq!(s.around_caret().0, "Boarding starts at ");
    s.keys("cmd-backspace");
    assert_eq!(s.around_caret(), (String::new(), String::new()));
    s.type_text("Now");
    s.keys("enter");
    s.type_text("or later");
    assert_eq!(s.lines(0), ["Now", "or later"]);
    s.keys("cmd-up delete alt-delete");
    assert_eq!(s.around_caret(), (String::new(), "\nor later".into()));
}

#[test]
fn accent_input() {
    let mut s = Screen::new(&[page(&at(50., 200., "Cafe 14"))]);
    s.click_after("Cafe");
    s.keys("backspace");
    // The accent is there before its letter is.
    s.editor(|e, window, cx| e.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx));
    s.settle();
    assert_eq!(s.around_caret(), ("Caf´".into(), " 14".into()));
    assert_eq!(s.editor(|e, window, cx| e.marked_text_range(window, cx)), Some(3..4));
    s.shot("accent");
    s.editor(|e, window, cx| e.replace_text_in_range(None, "é", window, cx));
    s.settle();

    assert_eq!(s.lines(0), ["Café 14"]);
    assert_eq!(s.editor(|e, window, cx| e.marked_text_range(window, cx)), None);
    assert_eq!(s.around_caret(), ("Café".into(), " 14".into()));
    // Holding down a key offers accents for the letter that's already there.
    s.editor(|e, window, cx| e.replace_text_in_range(Some(3..4), "ê", window, cx));
    s.settle();
    assert_eq!(s.lines(0), ["Cafê 14"]);
    // The Mac counts characters differently than people do.
    s.type_text("😀");
    let (text, selected) = s.editor(|e, window, cx| {
        let selected = e.selected_text_range(true, window, cx).unwrap().range;
        (e.text_for_range(4..6, &mut None, window, cx), selected)
    });
    assert_eq!((text.as_deref(), selected), (Some("😀"), 6..6));
    s.keys("cmd-z cmd-z");
    assert_eq!(s.lines(0), ["Cafe 14"]);
}

// Undo

#[test]
fn undo_removes_typing_burst() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    s.type_text("5 and 6");
    s.keys("backspace backspace");
    assert_eq!(s.lines(0), ["Gate 145 and"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 145 and 6"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 14"]);
    assert_eq!(s.around_caret().0, "Gate 14");
    assert!(s.is_editing());
    s.keys("cmd-shift-z");
    assert_eq!(s.lines(0), ["Gate 145 and 6"]);
    assert_eq!(s.around_caret().0, "Gate 145 and 6");
    // It goes on from there.
    s.type_text("7");
    assert_eq!(s.lines(0), ["Gate 145 and 67"]);
    s.keys("cmd-z cmd-z");
    assert_eq!(s.lines(0), ["Gate 14"]);
    assert!(s.project(|p, _| p.is_saved()));
}

#[test]
fn typing_somewhere_else_is_another_step() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    s.type_text("56");
    s.keys("cmd-left");
    s.type_text("My ");
    assert_eq!(s.lines(0), ["My Gate 1456"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 1456"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 14"]);
}

#[test]
fn undo_after_leaving_the_box() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    s.type_text("5");
    s.keys("escape escape");
    assert!(!s.is_editing());
    let before = s.page(0);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 14"]);
    // Nothing jumps around for that.
    assert_eq!(s.page(0), before);
}

// The box

#[test]
fn drag_handle_wraps_then_double_click_unwraps() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding starts at gate 14"))]);
    s.click_after("gate");
    let words = s.find(0, "Boarding starts at");
    let right = s.handle(true);
    s.drag(right, point(words.right() + px(10.), right.y));
    assert_eq!(s.lines(0), ["Boarding starts at", "gate 14"]);
    s.shot("wrapped");
    let right = s.handle(true);
    assert!(is_near(right.x, words.right() + px(10.), 4.));
    s.click_with(right, NONE, 2);
    assert_eq!(s.lines(0), ["Boarding starts at gate 14"]);
    // Dragging is one step.
    s.keys("cmd-z");
    assert_eq!(s.lines(0).len(), 2);
    s.keys("cmd-z");
    assert_eq!(s.project(|p, _| p.document().pages[0].edits().len()), 0);
}

#[test]
fn the_left_handle_keeps_the_right_side() {
    let mut s = Screen::new(&[page(&lines(50., 200., &PARAGRAPH))]);
    let before = s.find(0, "Please");
    s.click_after("airport");
    let (left, right) = (s.handle(false), s.handle(true));
    s.drag(left, left + point(px(60.), px(0.)));
    assert!(is_near(s.handle(true).x, right.x, 1.), "{right:?}");
    assert!(is_near(s.find(0, "Please").left(), before.left() + px(60.), 1.5));
    assert!(s.lines(0).len() > 3, "{:?}", s.lines(0));
    // A paragraph goes back to the width it had.
    let left = s.handle(false);
    s.click_with(left, NONE, 2);
    assert_eq!(s.lines(0), PARAGRAPH);
}

#[test]
fn drag_outline_moves() {
    let mut s = Screen::new(&[page(&[at(50., 200., "Gate 14"), at(50., 100., "Seat 7A")].concat())]);
    s.click_after("Gate");
    let (gate, seat) = (s.find(0, "Gate 14"), s.find(0, "Seat 7A"));
    let top = s.outline();
    let edge = point(top.center().x, top.top());
    s.drag(edge, edge + point(px(80.), px(40.)));
    let moved = s.find(0, "Gate 14");
    assert!(is_near(moved.left(), gate.left() + px(80.), 1.) && is_near(moved.top(), gate.top() + px(40.), 1.));
    assert_eq!(s.find(0, "Seat 7A"), seat);
    s.keys("cmd-z");
    assert_eq!(s.find(0, "Gate 14"), gate);
}

#[test]
fn amber_when_overlapping() {
    let mut s = Screen::new(&[page(&[at(50., 200., "1 December"), at(125., 200., "Paris")].concat())]);
    let edge = |s: &mut Screen| {
        let b = s.outline();
        let shot = s.shot("in-the-way");
        color(&shot, point(b.left() + px(20.), b.top()))
    };
    s.click_after("1");
    assert!(!s.editor(|e, _, _| e.is_in_the_way()));
    assert_ne!(edge(&mut s), AMBER);
    s.type_text("2 or 13");
    assert!(s.editor(|e, _, _| e.is_in_the_way()));
    assert_eq!(edge(&mut s), AMBER);
    s.keys("cmd-z");
    assert!(!s.editor(|e, _, _| e.is_in_the_way()));
}

#[test]
fn escape_then_backspace_deletes() {
    let mut s = Screen::new(&[page(&[at(50., 200., "Gate 14"), at(50., 100., "Seat 7A")].concat())]);
    s.click_after("Gate");
    s.keys("escape");
    assert!(s.editor(|e, _, _| e.is_box_selected()));
    s.type_text("x");
    assert_eq!(s.lines(0), ["Gate 14", "Seat 7A"]);
    s.keys("backspace");
    assert_eq!(s.lines(0), ["Seat 7A"]);
    assert!(!s.is_editing());
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["Gate 14", "Seat 7A"]);
    // Enter goes back into the text.
    s.click_after("Seat");
    s.keys("escape enter");
    assert_eq!(s.selected_text(), "Seat 7A");
    // A click on the outline selects the box as well.
    let b = s.outline();
    s.click(point(b.center().x, b.bottom()));
    s.keys("delete");
    assert_eq!(s.lines(0), ["Gate 14"]);
}

#[test]
fn pointing_at_text_shows_its_box() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    let gate = s.find(0, "Gate 14");
    let at = point(gate.center().x, gate.top() - px(2.));
    let around = |shot: &image::RgbaImage| {
        (-6..7).map(|dy| color(shot, at + point(px(0.), px(dy as f32 / 2.)))).collect::<Vec<_>>()
    };
    let before = around(&s.shot("not-pointing"));
    assert!(before.iter().all(|c| *c == [255; 3]));
    s.move_to(gate.center(), None);
    assert!(around(&s.shot("pointing")).iter().any(|c| *c != [255; 3]));
    s.move_to(gate.center() + point(px(0.), px(80.)), None);
    assert_eq!(around(&s.shot("not-pointing")), before);
}

// Selecting

#[test]
fn selection_by_word_and_line() {
    let mut s = Screen::new(&[page(&lines(50., 200., &PARAGRAPH))]);
    let word = s.find(0, "hours").center();
    s.click_with(word, NONE, 2);
    assert_eq!(s.selected_text(), "hours");
    s.shot("selected");
    s.click_with(word, NONE, 3);
    assert_eq!(s.selected_text(), PARAGRAPH[1]);
    // Dragging after a double click goes on by words.
    let (from, to) = (s.find(0, "arrive").center(), s.find(0, "airport"));
    s.press(from, NONE, 1);
    s.release(from, NONE, 1);
    s.press(from, NONE, 2);
    s.move_to(point(to.left() + px(3.), to.center().y), Some(MouseButton::Left));
    s.release(to.center(), NONE, 2);
    assert_eq!(s.selected_text(), "arrive at the airport");
    // Typing replaces it.
    s.type_text("be on time");
    assert!(s.lines(0)[0].starts_with("Please be on time at"), "{:?}", s.lines(0));
}

#[test]
fn selection_with_mouse_and_keys() {
    let mut s = Screen::new(&[page(&lines(50., 200., &PARAGRAPH))]);
    let (from, to) = (s.find(0, "arrive"), s.find(0, "the airport"));
    s.drag(point(from.left() + px(0.5), from.center().y), point(to.right() - px(0.5), to.center().y));
    assert_eq!(s.selected_text(), "arrive at the airport");
    let word = s.find(0, "Please");
    s.click_with(point(word.left() + px(0.5), word.center().y), SHIFT, 1);
    assert_eq!(s.selected_text(), "Please ");
    s.keys("cmd-a");
    assert_eq!(s.selected_text(), PARAGRAPH.join(" "));
    s.keys("left shift-right shift-right");
    assert_eq!(s.selected_text(), "Pl");
    s.keys("right alt-shift-right");
    assert_eq!(s.selected_text(), "ease");
    s.keys("cmd-shift-down");
    assert_eq!(s.selected_text(), PARAGRAPH.join(" ")[2..]);
    s.keys("cmd-up shift-end");
    assert_eq!(s.selected_text(), PARAGRAPH[0]);
}

#[test]
fn arrow_keys_go_up_and_down() {
    let mut s = Screen::new(&[page(&lines(50., 200., &PARAGRAPH))]);
    s.click_after("Please arrive");
    let x = |s: &mut Screen| s.caret().left();
    let start = x(&mut s);
    s.keys("down");
    assert!(s.around_caret().0.starts_with(&format!("{} least", PARAGRAPH[0])));
    assert!(is_near(x(&mut s), start, 8.));
    // The last line is shorter than where the caret came from, but going back up finds that place again.
    s.keys("cmd-up end down down");
    assert_eq!(s.around_caret().1, "");
    s.keys("up up");
    assert_eq!(s.around_caret().0, PARAGRAPH[0]);
    s.keys("up");
    assert_eq!(s.around_caret().0, "");
    s.keys("cmd-down down");
    assert_eq!(s.around_caret().1, "");
}

#[test]
fn copy_cut_and_paste() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    let word = s.find(0, "14").center();
    s.click_with(word, NONE, 2);
    s.keys("cmd-c");
    let copied = |s: &mut Screen| s.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied(&mut s).as_deref(), Some("14"));
    s.keys("cmd-x cmd-left cmd-v");
    assert_eq!(s.lines(0), ["14Gate"]);
    // Text from other programs often comes with a line break at its end.
    s.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("1\t2\r\n".into())));
    s.keys("cmd-v");
    assert_eq!(s.lines(0), ["141 2Gate"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["14Gate"]);
}

// The bar

/// The middle of a control in the bar above the page.
fn bar(control: &str) -> Point<Pixels> {
    let x = match control {
        "font" => 100.,
        "smaller" => 214.,
        "size" => 250.,
        "larger" => 286.,
        "bold" => 322.,
        "italic" => 350.,
        "color" => 386.,
        "left" => 422.,
        "center" => 450.,
        "right" => 478.,
        "justify" => 506.,
        _ => panic!("no {control:?}"),
    };
    point(px(219. + x), px(52. + 20.))
}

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
    s.keys("cmd-i");
    assert_eq!(fonts_of(&mut s, "Boarding!"), ["Helvetica-Oblique"]);
}

#[test]
fn bar_changes_the_color() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.click_after("Boarding");
    s.click(bar("color"));
    s.shot("colors");
    // The first row starts with black, the second one with red.
    s.click(bar("color") + point(px(6.), px(60.)));
    let red = |b: &TextBox| match b.styles[0].color {
        Color::File { seen: Some([r, g, b, _]), .. } => r > 180 && g < 80 && b < 80,
        other => panic!("{other:?}"),
    };
    assert!(red(&s.boxes(0)[0]), "{:?}", s.boxes(0)[0].styles[0].color);
    s.type_text("s");
    assert_eq!(s.lines(0), ["Boardings at 14"]);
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

// What the app tells you

#[test]
fn swap_notice_text() {
    let mut s = Screen::new(&[sample("chrome-letter.pdf")]);
    s.click_after("Signed on 1");
    s.type_text("9");
    let text = "“9” isn't in this PDF's Georgia, so that word uses the Georgia on this Mac.";
    assert_eq!(s.told(), [text]);
    s.wait(1.);
    s.shot("notice");
    // Once is enough.
    s.type_text("9");
    s.keys("backspace backspace");
    s.type_text("9");
    assert_eq!(s.told(), [text]);
}

#[test]
fn scan_offers_add_text() {
    let scan = "q 300 0 0 200 50 50 cm 0.8 g 0 0 1 1 re f Q BT 3 Tr /F1 12 Tf 60 200 Td (Hidden words) Tj ET";
    let mut s = Screen::new(&[page(scan)]);
    let at = s.page(0).center();
    s.click(at);
    assert_eq!(s.told(), ["This page is a picture, so there's no text that can be changed. You can add text on top."]);
    assert!(!s.is_editing());
    s.wait(1.);
    s.shot("scan");
    // Once is enough.
    s.click(at);
    assert_eq!(s.told().len(), 1);
    // The offer puts a caret where you clicked.
    s.click(point(px(1000.), px(700.)));
    s.type_text("Seat 7A");
    assert_eq!(s.lines(0), ["Seat 7A"]);
    let text = s.find(0, "Seat 7A");
    assert!(is_near(text.left(), at.x, 2.) && is_near(text.center().y, at.y, 4.), "{text:?} {at:?}");
}

#[test]
fn an_empty_page_says_nothing() {
    let mut s = Screen::new(&[page("")]);
    let at = s.page(0).center();
    s.click(at);
    assert_eq!(s.told(), [""; 0]);
}

// Around it

#[test]
fn works_on_rotated_page() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding at 14"))]);
    s.keys("cmd-r");
    let words = s.find(0, "Boarding at 14");
    assert!(words.size.height > words.size.width, "the text runs down");
    let digits = s.find(0, "14");
    s.click(point(digits.center().x, digits.bottom() - px(1.)));
    s.type_text("5");
    assert_eq!(s.lines(0), ["Boarding at 145"]);
    s.shot("rotated");
    let caret = s.caret();
    assert!(caret.size.width > caret.size.height && is_near(caret.center().y, s.find(0, "145").bottom(), 2.));
    let bottom = s.handle(true);
    let at = s.find(0, "at");
    s.drag(bottom, point(bottom.x, at.bottom() + px(10.)));
    assert_eq!(s.lines(0), ["Boarding at", "145"]);
}

#[test]
fn typing_at_the_bottom_scrolls() {
    let mut s = Screen::new(&[page(&lines(50., 60., &["The last line", "of the page"]))]);
    s.keys("cmd-= cmd-= cmd-= cmd-=");
    let (view, text) = (s.pages(), s.find(0, "The last"));
    let way = point(view.left() + px(200.), view.bottom() - px(200.)) - text.origin;
    s.scroll(view.center(), way.x.into(), way.y.into(), NONE);
    s.click_after("The last");
    assert!(s.page(0).bottom() > view.bottom() + px(50.));
    s.keys("cmd-down");
    for _ in 0..4 {
        s.keys("enter");
    }
    let caret = s.caret();
    assert!(caret.bottom() <= view.bottom() && caret.top() >= view.top(), "{caret:?} in {view:?}");
}

#[test]
fn the_page_list_takes_over() {
    let two = PdfBuilder::new().font("F1", "Helvetica").page(400.0, 300.0, &at(50., 200., "Gate 14"));
    let mut s = Screen::new(&[file("two.pdf", &two.page(400.0, 300.0, &at(50., 200., "Seat 7A")).build())]);
    s.click_after("Gate");
    s.type_text("s");
    let second = s.thumbnail(1).center();
    s.click(second);
    assert!(!s.is_editing());
    s.keys("backspace");
    assert_eq!(s.order(), "two1");
    assert_eq!(s.lines(0), ["Gates 14"]);
    // The box is gone with its page.
    s.click_after("Gates");
    let first = s.page_id(0);
    s.workspace_update(|w, _, cx| w.project.update(cx, |p, cx| p.select(vec![first], cx)));
    s.workspace_update(|w, _, cx| w.project.update(cx, |p, cx| p.delete(cx)));
    assert!(!s.is_editing());
}

#[test]
fn menus_reach_the_text() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate");
    s.act(pdf_app::SelectAll);
    assert_eq!(s.selected_text(), "Gate 14");
    s.act(gpui_component::input::Cut);
    assert_eq!(s.lines(0), [""; 0]);
    s.act(pdf_app::Undo);
    assert_eq!(s.lines(0), ["Gate 14"]);
    let _ = CMD;
}

/// How long it takes from pressing a key until the letter is on screen, on a page of every real file. This is
/// slower than the app, because everything runs one after the other here.
#[test]
#[ignore = "only prints times: cargo test -p pdf-app --release --test editing -- --ignored --nocapture"]
fn typing_time() {
    let mut times: Vec<(f64, String)> = vec![];
    let mut dice = common::pdf::Dice(7);
    for (name, bytes) in common::pdf::real_files() {
        let Ok(source) = pdf_core::Source::from_bytes(&name, bytes, None) else { continue };
        let mut document = pdf_core::Document::default();
        let ids = document.insert(0, &source);
        let page = document.only(&[ids[dice.roll(ids.len())]]);
        let boxes = page.pages[0].boxes();
        if boxes.is_empty() {
            continue;
        }
        let mut s = Screen::new(&[file("one.pdf", &pdf_core::to_bytes(&page).unwrap())]);
        let id = s.page_id(0);
        let b = dice.pick(&boxes);
        let middle = b.text.frame * b.bounds.center();
        let at = s.view(|v, cx| v.position_of(id, middle, cx)).unwrap();
        let seen = s.pages().center();
        s.scroll(seen, 0., f32::from(seen.y - at.y), NONE);
        let at = s.view(|v, cx| v.position_of(id, middle, cx)).unwrap();
        s.click(at);
        if !s.is_editing() {
            continue;
        }
        s.type_text("e");
        let mut own: Vec<f64> = vec![];
        for _ in 0..5 {
            let key = Keystroke { key: "e".into(), key_char: Some("e".into()), ..Default::default() };
            let start = std::time::Instant::now();
            s.cx.update_window(s.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            s.cx.run_until_parked();
            own.push(start.elapsed().as_secs_f64() * 1000.);
        }
        own.sort_by(f64::total_cmp);
        times.push((own[2], name));
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].0;
    println!("{} pages: half within {:.1} ms, 9 of 10 within {:.1} ms", times.len(), at(0.5), at(0.9));
    times.iter().rev().take(8).for_each(|(ms, name)| println!("{ms:6.1} ms  {name}"));
}
