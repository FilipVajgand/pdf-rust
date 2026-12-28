#![allow(clippy::cloned_ref_to_slice_refs)]

mod common;

use common::{CMD, SHIFT, Screen, file, pdf};
use gpui::*;
use lopdf::{EncryptionState, EncryptionVersion, Permissions, dictionary};
use pdf::{PdfBuilder, bytes, poppler_text, simple};
use pdf_core::Source;
use std::prelude::v1::test;

fn right_of(b: Bounds<Pixels>) -> Point<Pixels> {
    b.center() + point(b.size.width / 2. + px(2.), px(0.))
}

/// The buttons above the page list, from left to right.
fn button(index: usize) -> Point<Pixels> {
    point(px([26., 82., 137., 193.][index]), px(52. + 17.))
}

#[test]
fn clicking_selects_one_shift_a_range_and_cmd_adds() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 5))]);
    assert_eq!(s.selected(), [1]);
    let at = [0, 1, 2, 3].map(|i| s.thumbnail(i).center());
    s.click(at[1]);
    assert_eq!(s.selected(), [2]);
    s.click_with(at[3], SHIFT, 1);
    assert_eq!(s.selected(), [2, 3, 4]);
    s.click_with(at[2], CMD, 1);
    assert_eq!(s.selected(), [2, 4]);
    s.click_with(at[0], CMD, 1);
    assert_eq!(s.selected(), [1, 2, 4]);
    s.keys("cmd-a");
    assert_eq!(s.selected(), [1, 2, 3, 4, 5]);
    s.keys("right");
    assert_eq!(s.selected(), [5]);
    s.keys("left");
    assert_eq!(s.selected(), [4]);
    s.keys("up up");
    assert_eq!(s.selected(), [1]);
    s.keys("down");
    assert_eq!(s.selected(), [3]);
}

#[test]
fn clicking_a_thumbnail_shows_that_page() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let (first, at) = (s.page(0).origin.y, s.thumbnail(2).center());
    s.click(at);
    assert_eq!(s.page(2).origin.y, first);
}

#[test]
fn dragging_a_page_moves_it() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 4))]);
    let (from, to) = (s.thumbnail(0).center(), right_of(s.thumbnail(2)));
    s.drag(from, to);
    assert_eq!(s.order(), "a2 a3 a1 a4");
    assert_eq!(s.selected(), [3]);
}

#[test]
fn dragging_one_of_several_selected_pages_moves_them_all() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 4))]);
    let at = [0, 1, 2, 3].map(|i| s.thumbnail(i));
    s.click(at[0].center());
    s.click_with(at[2].center(), CMD, 1);
    s.drag(at[2].center(), right_of(at[3]));
    assert_eq!(s.order(), "a2 a4 a1 a3");
}

#[test]
fn a_line_shows_where_dragged_pages_will_go() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 4))]);
    let (from, to) = (s.thumbnail(0).center(), right_of(s.thumbnail(1)));
    s.press(from, Modifiers::default(), 1);
    s.move_to(from + point(px(10.), px(10.)), Some(MouseButton::Left));
    s.move_to(to, Some(MouseButton::Left));
    s.shot("dragging");
    s.release(to, Modifiers::default(), 1);
    assert_eq!(s.order(), "a2 a1 a3 a4");
}

#[test]
fn rotate_delete_undo_and_redo() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let at = s.thumbnail(1).center();
    s.click(at);
    s.keys("cmd-r");
    assert_eq!(s.project(|p, _| p.document().pages.iter().map(|p| p.turns).collect::<Vec<_>>()), [0, 1, 0]);
    s.shot("turned");
    s.keys("cmd-l cmd-l");
    assert_eq!(s.project(|p, _| p.document().pages[1].turns), 3);
    s.keys("backspace");
    assert_eq!((s.order().as_str(), s.selected()), ("a1 a3", vec![2]));
    s.keys("cmd-z");
    assert_eq!(s.order(), "a1 a2 a3");
    s.keys("cmd-shift-z");
    assert_eq!(s.order(), "a1 a3");
}

#[test]
fn deleting_every_page_can_be_undone() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 2))]);
    let at = s.thumbnail(0).center();
    s.click(at);
    s.keys("cmd-a backspace");
    assert_eq!(s.order(), "");
    s.keys("cmd-z");
    assert_eq!(s.order(), "a1 a2");
}

#[test]
fn backspace_does_nothing_before_the_page_list_is_clicked() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 2))]);
    s.keys("backspace");
    assert_eq!(s.order(), "a1 a2");
}

#[test]
fn save_as_picks_a_file_and_cmd_s_keeps_writing_to_it() {
    let original = file("a.pdf", &simple("A", 3));
    let before = std::fs::read(&original).unwrap();
    let mut s = Screen::new(&[original.clone()]);
    let target = original.with_file_name("result.pdf");
    let _ = std::fs::remove_file(&target);
    let suggested = s.save_to(Some(target.clone()));
    let at = s.thumbnail(0).center();
    s.click(at);
    s.keys("backspace cmd-s");
    assert_eq!(suggested.take(), Some(original.with_file_name("a (edited).pdf")), "the original is never the default");
    assert_eq!(Source::open(&target, None).unwrap().page_ids.len(), 2);
    assert!(s.project(|p, _| p.is_saved()));
    s.keys("backspace cmd-s");
    assert_eq!(suggested.take(), None, "the second save doesn't ask again");
    assert_eq!(Source::open(&target, None).unwrap().page_ids.len(), 1);
    assert_eq!(std::fs::read(&original).unwrap(), before);
}

#[test]
fn names_are_suggested_for_merged_files_and_repeated_edits() {
    let (a, b) = (file("a.pdf", &simple("A", 1)), file("b.pdf", &simple("B", 1)));
    let mut s = Screen::new(&[a.clone(), b]);
    let suggested = s.save_to(None);
    s.keys("cmd-shift-s");
    assert_eq!(suggested.take(), Some(a.with_file_name("a (merged).pdf")));
    let edited = file("a (edited).pdf", &simple("A", 1));
    let mut s = Screen::new(&[edited.clone()]);
    let suggested = s.save_to(None);
    s.keys("cmd-shift-s");
    assert_eq!(suggested.take(), Some(edited.with_file_name("a (edited 2).pdf")));
}

#[test]
fn a_missing_pdf_ending_is_added() {
    let original = file("a.pdf", &simple("A", 1));
    let mut s = Screen::new(&[original.clone()]);
    s.save_to(Some(original.with_file_name("no ending")));
    s.keys("cmd-shift-s");
    assert!(Source::open(&original.with_file_name("no ending.pdf"), None).is_ok());
}

#[test]
fn selected_pages_can_be_saved_on_their_own() {
    let original = file("a.pdf", &simple("Page", 4));
    let mut s = Screen::new(&[original.clone()]);
    let target = original.with_file_name("part.pdf");
    let suggested = s.save_to(Some(target.clone()));
    let at = [1, 3].map(|i| s.thumbnail(i).center());
    s.click(at[0]);
    s.click_with(at[1], CMD, 1);
    s.cx.update_window(s.window, |_, window, cx| window.dispatch_action(Box::new(pdf_app::SaveSelectedPages), cx))
        .unwrap();
    s.settle();
    assert_eq!(suggested.take(), Some(original.with_file_name("a (2 pages).pdf")));
    let part = std::fs::read(target).unwrap();
    assert_eq!(Source::from_bytes("part", part.clone(), None).unwrap().page_ids.len(), 2);
    if let Some(text) = poppler_text(&part) {
        assert_eq!(text.split_whitespace().collect::<Vec<_>>().join(" "), "Page 2 Page 4");
    }
    assert_eq!(s.order(), "a1 a2 a3 a4", "the document itself doesn't change");
}

#[test]
fn a_failed_save_says_so_and_keeps_the_changes() {
    let original = file("a.pdf", &simple("A", 2));
    let mut s = Screen::new(&[original.clone()]);
    s.save_to(Some(original.with_file_name("missing folder").join("x.pdf")));
    let at = s.thumbnail(0).center();
    s.click(at);
    s.keys("backspace cmd-s");
    let text = "“x.pdf” couldn't be saved.\nThe folder isn't there any more. Save it somewhere else.";
    assert_eq!(s.question().unwrap(), text);
    s.answer("OK");
    assert!(!s.project(|p, _| p.is_saved()));
}

fn locked(owner: &str, user: &str, permissions: Permissions) -> Vec<u8> {
    lock(PdfBuilder::new().page(300., 200., "").finish().0, owner, user, permissions)
}

fn lock(mut doc: lopdf::Document, owner: &str, user: &str, permissions: Permissions) -> Vec<u8> {
    let version = EncryptionVersion::V2 {
        document: &doc,
        owner_password: owner,
        user_password: user,
        key_length: 128,
        permissions,
    };
    let state = EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    bytes(doc)
}

#[test]
fn a_password_is_asked_until_it_fits() {
    let secret = file("secret.pdf", &locked("o", "open me", Permissions::all()));
    let mut s = Screen::new(&[secret.clone()]);
    s.wait(1.);
    s.shot("password");
    s.type_text("wrong");
    s.keys("enter");
    s.wait(1.);
    assert_eq!(s.order(), "");
    s.shot("password-again");
    // A click beside the dialog isn't an answer.
    s.click(point(px(550.), px(700.)));
    s.wait(1.);
    s.type_text("open me");
    s.keys("enter");
    s.wait(1.);
    assert_eq!(s.order(), "secret1");
}

#[test]
fn escape_skips_a_file_with_a_password() {
    let files = [file("secret.pdf", &locked("o", "u", Permissions::all())), file("b.pdf", &simple("B", 1))];
    let mut s = Screen::new(&files);
    s.wait(1.);
    s.keys("escape");
    s.wait(1.);
    assert_eq!(s.order(), "b1");
}

#[test]
fn the_locked_notice_is_shown_once() {
    let ticket = file("ticket.pdf", &locked("o", "", Permissions::PRINTABLE));
    let mut s = Screen::new(&[ticket.clone()]);
    let text = "The author marked this PDF as not to be changed.\nContinue only if you have the right to.";
    assert_eq!(s.question().unwrap(), text);
    s.answer("Cancel");
    assert_eq!(s.order(), "");
    let middle = point(px(550.), px(400.));
    s.drop_files(&[ticket.clone()], middle);
    s.answer("Continue");
    assert_eq!(s.order(), "ticket1");
    s.drop_files(&[ticket], middle);
    assert_eq!(s.question(), None);
    assert_eq!(s.order(), "ticket1 ticket1");
}

#[test]
fn a_signed_file_comes_with_a_warning() {
    let (mut doc, _) = PdfBuilder::new().page(300., 200., "").finish();
    let value = doc.add_object(dictionary! { "Type" => "Sig" });
    let field = doc.add_object(dictionary! { "FT" => "Sig", "V" => value });
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
    let mut s = Screen::new(&[file("contract.pdf", &bytes(doc))]);
    assert_eq!(s.question().unwrap(), "This PDF has a digital signature.\nSaving changes will break it.");
    s.answer("OK");
    assert_eq!(s.order(), "contract1");
    // Once is enough, but another file is another one.
    let contract = s.project(|p, _| p.document().pages[0].source.path.clone().unwrap());
    let list = s.thumbnail(0).center();
    s.drop_files(std::slice::from_ref(&contract), list);
    assert_eq!((s.question(), s.order().as_str()), (None, "contract1 contract1"));
    let copy = contract.with_file_name("copy.pdf");
    std::fs::copy(&contract, &copy).unwrap();
    s.drop_files(&[contract, copy], list);
    assert_eq!(s.question().unwrap(), "“copy.pdf” has a digital signature.\nSaving changes will break it.");
}

/// These are two things to know about a file, and each is said.
#[test]
fn a_locked_and_signed_file_says_both() {
    let (mut doc, _) = PdfBuilder::new().page(300., 200., "").finish();
    let value = doc.add_object(dictionary! { "Type" => "Sig" });
    let field = doc.add_object(dictionary! { "FT" => "Sig", "V" => value });
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
    let mut s = Screen::new(&[file("both.pdf", &lock(doc, "boss", "", Permissions::empty()))]);
    assert!(s.question().unwrap().starts_with("The author marked"));
    s.answer("Continue");
    assert!(s.question().unwrap().contains("digital signature"));
}

#[test]
fn a_file_that_is_not_a_pdf_is_named() {
    let notes = file("notes.txt", b"hello");
    let mut s = Screen::new(std::slice::from_ref(&notes));
    assert!(s.question().unwrap().starts_with("“notes.txt” couldn't be opened."));
    s.answer("OK");
    let folder = notes.with_file_name("Tickets");
    let _ = std::fs::create_dir(&folder);
    s.drop_files(&[folder], point(px(600.), px(400.)));
    let text = "“Tickets” couldn't be opened.\nThis is a folder. Add the files that are in it instead.";
    assert_eq!(s.question().unwrap(), text);
}

#[test]
fn closing_with_changes_asks_first() {
    let original = file("a.pdf", &simple("A", 2));
    let changed = || {
        let mut s = Screen::new(&[original.clone()]);
        let at = s.thumbnail(0).center();
        s.click(at);
        s.keys("backspace cmd-w cmd-w");
        assert_eq!((s.question().unwrap().as_str(), s.questions()), ("Save your changes to “a.pdf”?", 1));
        s
    };
    let mut s = changed();
    s.answer("Cancel");
    assert!(s.is_open());
    let mut s = changed();
    s.answer("Don't save");
    assert!(!s.is_open());
    let mut s = changed();
    let target = original.with_file_name("closed.pdf");
    s.save_to(Some(target.clone()));
    s.answer("Save");
    assert!(!s.is_open() && target.exists());
    let mut s = changed();
    s.save_to(None);
    s.answer("Save");
    assert!(s.is_open(), "cancelling the save dialog keeps the window");
}

#[test]
fn closing_without_changes_just_closes() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 2))]);
    s.keys("cmd-w");
    assert!(!s.is_open());
}

#[test]
fn the_buttons_above_the_page_list_work() {
    let original = file("a.pdf", &simple("A", 3));
    let mut s = Screen::new(&[original.clone()]);
    s.shot("buttons");
    let turns = |s: &mut Screen| s.project(|p, _| p.document().pages[0].turns);
    s.click(button(1));
    assert_eq!(turns(&mut s), 1);
    s.click(button(0));
    s.click(button(0));
    assert_eq!(turns(&mut s), 3);
    let suggested = s.save_to(None);
    s.click(button(3));
    assert_eq!(suggested.take(), Some(original.with_file_name("a (page 1).pdf")));
    s.click(button(2));
    assert_eq!(s.order(), "a2 a3");
}

#[test]
fn scrolling_selects_the_page_in_the_middle_of_the_view() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let (at, second) = (s.page(0).center(), s.page(1).origin.y - s.page(0).origin.y);
    s.scroll(at, 0., -f32::from(second), Modifiers::default());
    assert_eq!(s.selected(), [2]);
    // Several selected pages were picked on purpose.
    let thumbnails = [0, 2].map(|i| s.thumbnail(i).center());
    s.click(thumbnails[0]);
    s.click_with(thumbnails[1], CMD, 1);
    s.scroll(at, 0., -f32::from(second), Modifiers::default());
    assert_eq!(s.selected(), [1, 3]);
}

#[test]
fn files_dropped_together_undo_together() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let more = [file("b.pdf", &simple("B", 1)), file("c.pdf", &simple("C", 1))];
    s.drop_files(&more, point(px(700.), px(400.)));
    assert_eq!((s.order().as_str(), s.selected()), ("a1 b1 c1", vec![2, 3]));
    s.keys("cmd-z");
    assert_eq!(s.order(), "a1");
    s.keys("cmd-z");
    assert_eq!(s.order(), "a1", "the first file is where the document starts");
}

#[test]
fn a_name_that_is_taken_is_not_suggested() {
    let original = file("a.pdf", &simple("A", 1));
    file("a (edited).pdf", b"from last time");
    let mut s = Screen::new(&[original.clone()]);
    let suggested = s.save_to(None);
    s.keys("cmd-s");
    assert_eq!(suggested.take(), Some(original.with_file_name("a (edited 2).pdf")));
}

#[test]
fn adding_the_ending_never_replaces_a_file_unasked() {
    let original = file("a.pdf", &simple("A", 1));
    let other = file("other.pdf", b"something else");
    let mut s = Screen::new(&[original.clone()]);
    s.save_to(Some(original.with_file_name("other")));
    s.keys("cmd-s");
    assert_eq!(s.question().unwrap(), "“other.pdf” already exists. Do you want to replace it?");
    s.answer("Cancel");
    assert_eq!(std::fs::read(&other).unwrap(), b"something else");
    s.keys("cmd-s");
    s.answer("Replace");
    assert!(Source::open(&other, None).is_ok());
}

#[test]
fn several_locked_files_are_one_question() {
    let bytes = locked("o", "", Permissions::PRINTABLE);
    let mut s = Screen::new(&[file("out.pdf", &bytes), file("back.pdf", &bytes), file("b.pdf", &simple("B", 1))]);
    let text =
        "The author marked “out.pdf” and “back.pdf” as not to be changed.\nContinue only if you have the right to.";
    assert_eq!(s.question().unwrap(), text);
    s.answer("Cancel");
    assert_eq!(s.order(), "b1", "the other file still opens");
}

#[test]
fn quitting_with_changes_asks_first() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 2))]);
    s.keys("cmd-r cmd-q");
    assert_eq!(s.question().unwrap(), "Save your changes to “a.pdf”?");
    s.keys("cmd-q");
    assert_eq!(s.questions(), 1);
    s.answer("Cancel");
    assert!(s.is_open());
}

#[test]
fn holding_a_page_near_the_edge_scrolls_the_list() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 14))]);
    let (from, before) = (s.thumbnail(0).center(), s.thumbnail(13).origin.y);
    assert!(before > px(760.), "the last page starts out of sight");
    s.press(from, Modifiers::default(), 1);
    s.move_to(from + point(px(10.), px(10.)), Some(MouseButton::Left));
    let edge = point(px(150.), px(715.));
    s.move_to(edge, Some(MouseButton::Left));
    for _ in 0..200 {
        s.cx.advance_clock(std::time::Duration::from_millis(16));
        s.cx.run_until_parked();
    }
    s.settle();
    let last = s.thumbnail(13);
    assert!(last.bottom() < px(730.), "the last page is in sight: {last:?}");
    s.move_to(right_of(last), Some(MouseButton::Left));
    s.release(right_of(last), Modifiers::default(), 1);
    assert!(s.order().ends_with("a14 a1"), "{}", s.order());
}
