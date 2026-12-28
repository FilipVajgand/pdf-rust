//! Passwords of saved files: a new one, or the one that a file already had.

mod common;

use common::{pdf::simple, *};
use gpui::*;
use pdf_app::{SaveLocked, SaveSelectedPages, SaveSmaller};
use pdf_core::{OpenError, SaveOptions, Shrink, Source, sizes, to_bytes_with};
use std::{
    path::{Path, PathBuf},
    prelude::v1::test,
    slice::from_ref,
};

fn with(password: &str) -> SaveOptions {
    SaveOptions { password: Some(password.into()), ..Default::default() }
}

/// Two pages that open with "open me".
fn secret() -> PathBuf {
    file("secret.pdf", &to_bytes_with(&pdf::open(simple("Secret", 2)), &with("open me")).unwrap())
}

/// Another place in the same folder. Nothing is left there from the last time.
fn beside(path: &Path, name: &str) -> PathBuf {
    let path = path.with_file_name(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn opens_with(path: &Path, password: &str) -> bool {
    matches!(Source::open(path, None), Err(OpenError::NeedsPassword)) && Source::open(path, Some(password)).is_ok()
}

fn opens(path: &Path) -> bool {
    Source::open(path, None).is_ok()
}

fn unlock(s: &mut Screen) {
    s.wait(1.);
    s.type_text("open me");
    s.keys("enter");
    s.wait(1.);
}

/// What would be saved, if the dialog is there and has everything it needs.
fn chosen(s: &mut Screen) -> Option<SaveOptions> {
    s.how(|d, cx| d.chosen(cx)).flatten()
}

fn is_asking(s: &mut Screen) -> bool {
    s.how(|_, _| ()).is_some()
}

/// The box in the dialog that switches the password on and off.
const SWITCH: Point<Pixels> = point(px(420.), px(307.));

#[test]
fn keeps_or_drops_original_password() {
    let secret = secret();
    let (kept, open) = (beside(&secret, "kept.pdf"), beside(&secret, "open.pdf"));
    let mut s = Screen::new(from_ref(&secret));
    unlock(&mut s);
    // The app asks before it writes anything, and starts with what the file had.
    let suggested = s.save_to(Some(kept.clone()));
    s.keys("cmd-s");
    s.wait(1.);
    s.shot("keep-password");
    assert_eq!(chosen(&mut s), Some(with("open me")));
    assert!(suggested.borrow().is_none() && !kept.exists());
    s.keys("enter");
    s.wait(1.);
    assert!(opens_with(&kept, "open me"));
    assert_eq!(suggested.borrow().as_deref(), Some(&*secret.with_file_name("secret (edited).pdf")));
    // That's settled now.
    s.keys("cmd-r cmd-s");
    s.wait(1.);
    assert!(!is_asking(&mut s) && s.project(|p, _| p.is_saved()));
    assert!(opens_with(&kept, "open me"));
    // Another file is another question.
    s.save_to(Some(open.clone()));
    s.keys("cmd-shift-s");
    s.wait(1.);
    s.click(SWITCH);
    s.shot("drop-password");
    assert_eq!(chosen(&mut s), Some(SaveOptions::default()));
    s.keys("enter");
    s.wait(1.);
    assert!(opens(&open) && opens_with(&kept, "open me"));
    s.keys("cmd-r cmd-s");
    s.wait(1.);
    assert!(!is_asking(&mut s) && s.project(|p, _| p.is_saved()));
    assert!(opens(&open));
    // The next time it starts with your last choice, but the password isn't forgotten.
    s.keys("cmd-shift-s");
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(SaveOptions::default()));
    // A click beside the dialog isn't an answer.
    s.click(point(px(300.), px(700.)));
    s.wait(1.);
    assert!(is_asking(&mut s));
    s.keys("escape");
    s.wait(1.);
    s.act(SaveSmaller);
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(SaveOptions { shrink: Shrink::Medium, password: None }));
    s.click(SWITCH + point(px(0.), px(27.)));
    assert_eq!(chosen(&mut s), Some(SaveOptions { shrink: Shrink::Medium, password: Some("open me".into()) }));
}

/// Somebody who empties the window and starts with something else doesn't expect the last document's password.
#[test]
fn a_new_document_does_not_get_the_last_ones_password() {
    let secret = secret();
    let (kept, next) = (beside(&secret, "kept.pdf"), file("next.pdf", &simple("Next", 1)));
    let open = beside(&secret, "open.pdf");
    let mut s = Screen::new(from_ref(&secret));
    unlock(&mut s);
    s.save_to(Some(kept.clone()));
    s.keys("cmd-s");
    s.wait(1.);
    s.keys("enter");
    s.wait(1.);
    assert!(opens_with(&kept, "open me"));
    let at = s.thumbnail(0).center();
    s.click(at);
    s.keys("cmd-a backspace");
    let place = s.pages().center();
    s.drop_files(from_ref(&next), place);
    s.save_to(Some(open.clone()));
    s.keys("cmd-s");
    s.wait(1.);
    assert!(!is_asking(&mut s) && opens(&open) && opens_with(&kept, "open me"));
}

#[test]
fn a_new_password() {
    let ticket = file("ticket.pdf", &simple("Ticket", 1));
    let copy = beside(&ticket, "copy.pdf");
    let mut s = Screen::new(&[ticket]);
    s.save_to(Some(copy.clone()));
    // Most files don't have one, so there's no question.
    s.keys("cmd-shift-s");
    s.wait(1.);
    assert!(!is_asking(&mut s) && opens(&copy));
    s.act(SaveLocked);
    s.wait(1.);
    // You can type right away. A typo would lock you out, so it has to be there twice.
    assert_eq!(chosen(&mut s), None);
    s.type_text("Seat 14C");
    assert_eq!(chosen(&mut s), None);
    s.keys("enter");
    s.wait(1.);
    assert!(is_asking(&mut s) && opens(&copy));
    s.keys("tab");
    s.type_text("Seat 14D");
    assert_eq!(chosen(&mut s), None);
    s.shot("different-passwords");
    s.keys("backspace");
    s.type_text("C");
    assert_eq!(chosen(&mut s), Some(with("Seat 14C")));
    s.shot("new-password");
    // The sizes are those with a password, and that takes a little more.
    let document = s.project(|p, _| p.document().clone());
    let [plain, locked] = sizes(&document, Shrink::None).unwrap();
    let shown = s.how(|d, _| d.sizes()[0]).unwrap().unwrap();
    assert!(shown > plain && shown.abs_diff(locked) < 100, "{shown}, not {plain} but {locked}");
    s.keys("enter");
    s.wait(1.);
    assert!(!is_asking(&mut s) && opens_with(&copy, "Seat 14C"));
    // It's yours now, so the app asks for every further copy.
    s.keys("cmd-shift-s");
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(with("Seat 14C")));
    s.keys("escape");
    s.wait(1.);
    // A new one replaces the old one, also in the second field.
    s.act(SaveLocked);
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(with("Seat 14C")));
    for _ in 0..2 {
        s.type_text("Row 5");
        s.keys("tab");
    }
    assert_eq!(chosen(&mut s), Some(with("Row 5")));
    // PDF files can't have every password.
    s.act(SaveLocked);
    s.keys("escape");
    s.wait(1.);
    s.act(SaveLocked);
    s.wait(1.);
    for _ in 0..2 {
        s.type_text(&"o".repeat(128));
        s.keys("tab");
    }
    assert_eq!(chosen(&mut s), None);
    s.shot("impossible-password");
}

#[test]
fn nobody_can_read_along() {
    let look = |password| {
        let mut s = Screen::new(&[file("ticket.pdf", &simple("Ticket", 1))]);
        s.act(SaveLocked);
        s.wait(1.);
        s.type_text(password);
        s.keys("tab");
        s.type_text(password);
        s.shot("hidden-password")
    };
    assert!(look("WWWWW") == look("iiiii"));
}

#[test]
fn a_locked_file_that_comes_later() {
    let plain = file("plain.pdf", &simple("Plain", 1));
    let (secret, both) = (secret(), beside(&plain, "both.pdf"));
    let mut s = Screen::new(&[plain]);
    s.save_to(Some(both.clone()));
    s.keys("cmd-s");
    let suggested = s.save_to(None);
    s.drop_files(&[secret], point(px(550.), px(400.)));
    unlock(&mut s);
    assert_eq!(s.order(), "plain1 secret1 secret2");
    // What needs a password doesn't end up in an open file without a word.
    s.keys("cmd-s");
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(with("open me")));
    s.shot("locked-later");
    s.keys("escape");
    s.wait(1.);
    assert!(!s.project(|p, _| p.is_saved()));
    s.keys("cmd-s");
    s.wait(1.);
    s.keys("enter");
    s.wait(1.);
    assert!(opens_with(&both, "open me") && s.project(|p, _| p.is_saved()));
    assert!(suggested.borrow().is_none(), "the place is known");
}

#[test]
fn selected_pages_keep_it_too() {
    let secret = secret();
    let second = beside(&secret, "second.pdf");
    let mut s = Screen::new(from_ref(&secret));
    unlock(&mut s);
    let at = s.thumbnail(1).center();
    s.click(at);
    s.save_to(Some(second.clone()));
    s.act(SaveSelectedPages);
    s.wait(1.);
    assert_eq!(chosen(&mut s), Some(with("open me")));
    // Space switches the box that has the focus. Enter saves, as it does everywhere else in the dialog.
    s.keys("tab tab space");
    assert_eq!(chosen(&mut s), Some(SaveOptions::default()));
    s.keys("space shift-tab enter");
    s.wait(1.);
    assert!(opens_with(&second, "open me"));
    assert_eq!(Source::open(&second, Some("open me")).unwrap().page_ids.len(), 1);
    // That was only about this copy.
    s.keys("cmd-s");
    s.wait(1.);
    assert!(is_asking(&mut s));
}

#[test]
fn closing_waits_for_the_answer() {
    let secret = secret();
    let copy = beside(&secret, "copy.pdf");
    let mut s = Screen::new(from_ref(&secret));
    unlock(&mut s);
    s.keys("cmd-r");
    s.save_to(Some(copy.clone()));
    s.keys("cmd-w");
    s.answer("Save");
    s.wait(1.);
    assert!(is_asking(&mut s) && s.is_open());
    s.keys("escape");
    s.wait(1.);
    assert!(s.is_open() && !copy.exists());
    s.keys("cmd-w");
    s.answer("Save");
    s.wait(1.);
    s.keys("enter");
    s.wait(1.);
    assert!(opens_with(&copy, "open me") && !s.is_open());
}
