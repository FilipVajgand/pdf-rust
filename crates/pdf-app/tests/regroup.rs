//! Splitting and joining boxes in the window, and text that's in form fields and notes.

mod common;

use common::{
    pdf::{
        PdfBuilder,
        editing::{fields_and_notes, form},
    },
    *,
};
use gpui::*;
use pdf_core::Source;
use std::prelude::v1::test;

/// Two short lines. The app takes them for two boxes.
const APART: [&str; 2] = ["Gate 14 in hall B", "Boarding starts at 9:40 and ends at 10:05"];

/// What the text boxes on the first page say.
fn texts(s: &mut Screen) -> Vec<String> {
    s.project(|p, _| p.document().pages[0].boxes().iter().map(|b| b.text.text()).collect())
}

/// How many changes the first page has.
fn changes(s: &mut Screen) -> usize {
    s.project(|p, _| p.document().pages[0].edits().len())
}

fn chosen(s: &mut Screen) -> usize {
    s.view(|v, cx| v.chosen_boxes(cx).len())
}

fn choose(s: &mut Screen, words: &str) {
    let at = s.find(0, words).center();
    s.click_with(at, SHIFT, 1);
}

#[test]
fn split_then_edit_one_line() {
    let mut s = Screen::new(&[page(&lines(50., 200., &PARAGRAPH))]);
    let word = s.find(0, "hours").center();
    s.right_click(word);
    s.wait(0.5);
    s.shot("menu");
    // Nothing is selected, so there's nothing to cut or copy.
    s.keys("down down enter");
    s.wait(0.5);
    s.shot("split");
    assert_eq!(texts(&mut s), PARAGRAPH);
    assert_eq!((chosen(&mut s), s.is_editing()), (3, false));
    s.click_after("before your");
    s.type_text(" long and tiring");
    assert_eq!(s.lines(0), [PARAGRAPH[0], "least two hours before your long and tiring", PARAGRAPH[2]]);
    // Undo puts the lines together again, after what was typed.
    s.keys("cmd-z");
    assert_eq!(texts(&mut s), PARAGRAPH);
    s.keys("cmd-z");
    assert_eq!(texts(&mut s), [PARAGRAPH.join(" ")]);
    assert!(!s.is_editing());
    s.keys("cmd-shift-z");
    assert_eq!((texts(&mut s).len(), chosen(&mut s)), (3, 0));
}

#[test]
fn join_two_boxes() {
    let mut s = Screen::new(&[page(&lines(50., 200., &APART))]);
    assert_eq!(texts(&mut s), APART);
    let (first, second) = (s.find(0, "hall").center(), s.find(0, "starts").center());
    s.click(first);
    s.click_with(second, SHIFT, 1);
    assert_eq!((chosen(&mut s), s.is_editing()), (2, false));
    // Both have an outline.
    let blue = |shot: image::RgbaImage| shot.pixels().filter(|p| p.0[..3] == [0x16, 0x68, 0xDC]).count();
    let with = blue(s.shot("chosen"));
    s.keys("escape");
    assert!(with > blue(s.shot("not-chosen")) + 2000);
    s.click(first);
    s.click_with(second, SHIFT, 1);
    s.right_click(second);
    s.wait(0.5);
    s.shot("menu-join");
    s.keys("down enter");
    s.wait(0.5);
    s.shot("joined");
    assert_eq!(texts(&mut s), [APART.join("\n")]);
    // The new box is selected, so the next drag of its outline moves all of it.
    assert!(s.editor(|e, _, _| e.is_box_selected()));
    let (before, b) = (s.find(0, "Boarding"), s.outline());
    let edge = point(b.center().x, b.top());
    s.drag(edge, edge + point(px(40.), px(0.)));
    assert!(is_near(s.find(0, "Boarding").left(), before.left() + px(40.), 1.));
    // Moving it and joining are undone one after the other.
    s.keys("cmd-z cmd-z");
    assert_eq!((texts(&mut s), s.is_editing()), (APART.map(str::to_owned).to_vec(), false));
    assert!(s.project(|p, _| p.is_saved()));
}

#[test]
fn both_keep_what_was_typed() {
    let mut s = Screen::new(&[page(&(lines(50., 200., &PARAGRAPH) + &lines(50., 80., &["Gate 14"])))]);
    s.click_after("two hours");
    s.type_text(" or more");
    s.act(pdf_app::SplitBox);
    let mut found = texts(&mut s);
    found.sort();
    assert_eq!(found, ["Gate 14", PARAGRAPH[0], PARAGRAPH[2], "least two hours or more before your"]);
    assert_eq!((chosen(&mut s), changes(&mut s)), (3, 3));
    s.act(pdf_app::JoinBoxes);
    let mut found = texts(&mut s);
    found.sort();
    assert_eq!(found, ["Gate 14", &PARAGRAPH.join(" ").replace("hours", "hours or more")]);
    assert_eq!(changes(&mut s), 1);
    // Each is a step of its own.
    s.keys("cmd-z");
    assert_eq!(texts(&mut s).len(), 4);
    s.keys("cmd-z");
    assert_eq!(texts(&mut s).len(), 2);
    s.keys("cmd-z");
    assert!(s.project(|p, _| p.is_saved()));
}

#[test]
fn boxes_are_chosen_on_one_page() {
    let b = PdfBuilder::new().font("F1", "Helvetica");
    let b = b.page(400., 150., &at(50., 100., "Seat 12A")).page(400., 150., &at(50., 100., "Gate 14B"));
    let mut s = Screen::new(&[file("two.pdf", &b.build())]);
    choose(&mut s, "Seat");
    let gate = s.find(1, "Gate").center();
    s.click_with(gate, SHIFT, 1);
    let second = s.page_id(1);
    assert_eq!(s.view(|v, cx| v.chosen_boxes(cx)), [(second, 0)]);
    // Also if the first one is being edited.
    s.click_after("Seat");
    s.click_with(gate, SHIFT, 1);
    assert_eq!(s.view(|v, cx| v.chosen_boxes(cx)), [(second, 0)]);
}

#[test]
fn added_text_is_chosen_like_any_other() {
    let mut s = Screen::new(&[page(&lines(50., 200., &["Seat 12A"]))]);
    let below = s.find(0, "Seat").center() + point(px(0.), px(100.));
    s.add_text(0, below);
    s.type_text("Window");
    choose(&mut s, "Seat");
    assert_eq!(chosen(&mut s), 2);
    s.keys("backspace");
    // Nothing is left of the added one, but the other is still in the file.
    assert_eq!((s.lines(0), changes(&mut s)), (vec![], 1));
    s.keys("cmd-z");
    choose(&mut s, "Window");
    choose(&mut s, "Seat");
    s.act(pdf_app::JoinBoxes);
    assert_eq!((texts(&mut s), changes(&mut s)), (vec!["Seat 12A\nWindow".to_owned()], 1));
    // The app can tell two added ones apart.
    s.add_text(0, below + point(px(200.), px(0.)));
    s.type_text("One");
    s.add_text(0, below + point(px(200.), px(4.)));
    s.type_text("Two");
    assert!(s.editor(|e, _, _| e.is_in_the_way()));
    choose(&mut s, "Seat");
    s.keys("backspace");
    assert_eq!(s.lines(0), ["One"]);
}

#[test]
fn boxes_are_chosen_with_shift() {
    let mut s = Screen::new(&[page(&(lines(50., 200., &["Seat 12A"]) + &lines(50., 150., &["Gate 14"])))]);
    choose(&mut s, "Seat");
    assert_eq!(chosen(&mut s), 1);
    choose(&mut s, "Gate");
    assert_eq!(chosen(&mut s), 2);
    choose(&mut s, "Seat");
    assert_eq!(chosen(&mut s), 1);
    s.keys("escape");
    assert_eq!(chosen(&mut s), 0);
    // A normal click edits, and only that.
    choose(&mut s, "Seat");
    choose(&mut s, "Gate");
    s.click_after("Gate");
    assert_eq!((chosen(&mut s), s.is_editing()), (0, true));
    // Within the text that's being edited, Shift still selects letters.
    let end = s.find(0, "14");
    s.click_with(point(end.right() - px(1.), end.center().y), SHIFT, 1);
    assert_eq!((s.selected_text().as_str(), chosen(&mut s)), (" 14", 0));
    // Beside the text there's nothing to choose.
    choose(&mut s, "Seat");
    let beside = s.pages().bottom_right() - point(px(200.), px(200.));
    s.click_with(beside, SHIFT, 1);
    assert_eq!(chosen(&mut s), 0);
}

#[test]
fn backspace_deletes_the_chosen_ones() {
    let mut s = Screen::new(&[page(
        &(lines(50., 200., &["Seat 12A"]) + &lines(50., 150., &["Gate 14"]) + &lines(50., 100., &["Boarding 9:40"])),
    )]);
    choose(&mut s, "Seat");
    choose(&mut s, "Boarding");
    s.keys("backspace");
    assert_eq!((s.lines(0), chosen(&mut s)), (vec!["Gate 14".to_owned()], 0));
    s.keys("cmd-z");
    assert_eq!(s.lines(0).len(), 3);
    // What's undone isn't chosen any more. The menu can delete them too.
    s.keys("backspace");
    assert_eq!(s.lines(0).len(), 3);
    choose(&mut s, "Gate");
    choose(&mut s, "Boarding");
    let gate = s.find(0, "Gate").center();
    s.right_click(gate);
    s.wait(0.5);
    s.keys("down down enter");
    assert_eq!(s.lines(0), ["Seat 12A"]);
    // The menu for one that's chosen: joining needs another.
    choose(&mut s, "Seat");
    s.keys("shift-f10");
    s.wait(0.5);
    s.keys("down enter");
    assert_eq!(s.lines(0), [""; 0]);
    s.keys("cmd-z");
    choose(&mut s, "Seat");
    s.keys("delete");
    assert_eq!(s.lines(0), [""; 0]);
}

/// Undo changes the page, and then nobody knows whether the same boxes are still there.
#[test]
fn a_changed_page_has_nothing_chosen() {
    let mut s = Screen::new(&[page(&(lines(50., 200., &["Seat 12A"]) + &lines(50., 150., &["Gate 14"])))]);
    s.click_after("Seat");
    s.type_text("s");
    choose(&mut s, "Gate");
    assert_eq!(chosen(&mut s), 2);
    s.keys("cmd-z");
    assert_eq!(chosen(&mut s), 0);
    s.keys("backspace");
    assert_eq!(s.lines(0).len(), 2);
}

#[test]
fn text_in_other_directions_is_not_joined() {
    let turned = "BT /F1 12 Tf 0 1 -1 0 300 100 Tm (Stub) Tj ET\n";
    let mut s = Screen::new(&[page(&(lines(50., 200., &["Seat 12A"]) + turned))]);
    choose(&mut s, "Seat");
    choose(&mut s, "Stub");
    s.act(pdf_app::JoinBoxes);
    assert_eq!(s.told(), ["Only boxes with text in the same direction can be joined."]);
    assert_eq!(texts(&mut s).len(), 2);
}

#[test]
fn right_click_in_text() {
    let mut s = Screen::new(&[page(&lines(50., 200., &["Boarding starts at gate 14"]))]);
    let word = s.find(0, "starts").center();
    s.click_with(word, NONE, 2);
    s.right_click(word);
    s.wait(0.5);
    // Cut, then Copy.
    s.keys("down down enter");
    assert_eq!(s.copied().as_deref(), Some("starts"));
    assert_eq!(s.selected_text(), "starts");
    // Elsewhere the caret goes there, and that's where text is pasted.
    let gate = s.find(0, "gate");
    s.right_click(point(gate.left() + px(1.), gate.center().y));
    s.wait(0.5);
    s.keys("down enter");
    assert_eq!(s.lines(0), ["Boarding starts at startsgate 14"]);
    // There's nothing to cut, copy, split or join now, so it's the only choice.
    s.right_click(point(gate.left() - px(1.), gate.center().y));
    s.wait(0.5);
    s.keys("down down enter");
    assert_eq!(s.lines(0), ["Boarding starts at startsstartsgate 14"]);
}

#[test]
fn right_click_brings_the_keyboard_back() {
    let mut s = Screen::new(&[page(&lines(50., 200., &["Boarding at gate 14"]))]);
    s.click_after("Boarding");
    s.click(bar("size"));
    let gate = s.find(0, "gate");
    s.right_click(point(gate.left() + px(1.), gate.center().y));
    s.wait(0.5);
    s.keys("escape");
    s.type_text("the ");
    assert_eq!(s.lines(0), ["Boarding at the gate 14"]);
}

#[test]
fn right_click_on_a_selected_box() {
    let mut s = Screen::new(&[page(&(lines(50., 200., &["Seat 12A"]) + &lines(50., 150., &["Gate 14"])))]);
    let seat = s.find(0, "Seat").center();
    s.click(seat);
    s.keys("escape");
    s.right_click(seat);
    s.wait(0.5);
    assert!(s.editor(|e, _, _| e.is_box_selected()));
    // It can only be cut or copied, so the third choice is the first again.
    s.keys("down down down enter");
    assert_eq!((s.lines(0), s.copied().as_deref()), (vec!["Gate 14".to_owned()], Some("Seat 12A")));
}

#[test]
fn right_click_on_another_box() {
    let mut s = Screen::new(&[page(
        &(lines(50., 200., &["Seat 12A"]) + &lines(50., 150., &["Gate 14"]) + &lines(50., 100., &["Boarding 9:40"])),
    )]);
    choose(&mut s, "Seat");
    choose(&mut s, "Gate");
    let other = s.find(0, "Boarding").center();
    s.right_click(other);
    s.wait(0.5);
    s.keys("escape");
    assert_eq!((chosen(&mut s), s.editor(|e, _, _| e.text().text())), (0, "Boarding 9:40".to_owned()));
    // One alone is edited too.
    choose(&mut s, "Seat");
    let seat = s.find(0, "Seat").center();
    s.keys("escape");
    choose(&mut s, "Seat");
    s.right_click(seat);
    s.wait(0.5);
    s.keys("escape");
    s.type_text("Window ");
    assert!(s.lines(0)[0].contains("Window "), "{:?}", s.lines(0));
}

#[test]
fn right_click_beside_text_ends_editing() {
    let mut s = Screen::new(&[page(&lines(50., 200., &["Boarding"]))]);
    let word = s.find(0, "Boarding").center();
    s.click(word);
    let beside = s.pages().bottom_right() - point(px(200.), px(200.));
    s.right_click(beside);
    s.wait(0.5);
    s.keys("escape");
    assert!(!s.is_editing());
    assert_eq!(s.lines(0), ["Boarding"]);
}

/// The document as it would be saved right now.
fn saved(s: &mut Screen) -> std::sync::Arc<Source> {
    let document = s.project(|p, _| p.document().clone());
    Source::from_bytes("saved.pdf", pdf_core::to_bytes(&document).unwrap(), None).unwrap()
}

#[test]
fn edit_form_value() {
    let mut s = Screen::new(&[file("form.pdf", &form())]);
    s.click_after("1");
    s.type_text("2");
    s.shot("form");
    assert!(s.lines(0).contains(&"12 December".to_owned()), "{:?}", s.lines(0));
}

#[test]
fn edit_preview_text_box() {
    let mut s = Screen::new(&[file("form.pdf", &form())]);
    let note = s.find(0, "Call me");
    s.click_with(point(note.right() - px(4.), note.center().y), NONE, 2);
    s.type_text("us");
    assert!(s.lines(0).contains(&"Call us".to_owned()), "{:?}", s.lines(0));
    assert_eq!(fields_and_notes(&saved(&mut s)), (vec!["name".to_owned(), "date".to_owned()], 2));
}

#[test]
fn other_fields_still_work() {
    let mut s = Screen::new(&[file("form.pdf", &form())]);
    assert_eq!(fields_and_notes(&saved(&mut s)).1, 2);
    s.click_after("1");
    s.type_text("2");
    let after = saved(&mut s);
    assert_eq!(fields_and_notes(&after), (vec!["name".to_owned(), "Call me".to_owned()], 1));
    // The one that's left can still be filled in: it has its name, its value and its look.
    let doc = &after.doc;
    let mut fields = doc.objects.values().filter_map(|o| o.as_dict().ok()).filter(|d| d.has(b"FT"));
    let name = fields.find(|d| d.get(b"T").unwrap().as_str().unwrap() == b"name").unwrap();
    assert_eq!(name.get(b"V").unwrap().as_str().unwrap(), b"Jane Doe");
    assert!(name.has(b"AP") && name.has(b"DA"));
}
