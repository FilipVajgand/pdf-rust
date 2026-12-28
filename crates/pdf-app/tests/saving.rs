//! What's saved where, and what happens to it when something else goes on at the same time.

mod common;

use common::{Screen, file, pdf::simple};
use pdf_app::{CloseWindow, Quit, Save, SaveLocked, SaveSelectedPages, SaveSmaller};
use pdf_core::Source;
use std::{
    path::{Path, PathBuf},
    prelude::v1::test,
    time::{Duration, SystemTime},
};

/// A window with a two-page document that was saved as "result.pdf".
fn saved() -> (Screen, PathBuf) {
    let original = file("a.pdf", &simple("Mine", 2));
    let target = original.with_file_name("result.pdf");
    let _ = std::fs::remove_file(&target);
    let mut s = Screen::new(&[original]);
    s.save_to(Some(target.clone()));
    s.keys("cmd-s");
    assert!(target.exists());
    (s, target)
}

/// The same, but every round has its own order for what goes on at the same time.
fn saved_in_round(round: usize) -> (Screen, PathBuf) {
    let (s, target) = saved();
    let dice = s.cx.background_executor().rng();
    (0..round).for_each(|_| _ = dice.random_bool(0.5));
    (s, target)
}

/// What the first page of a file says, and how far it's turned.
fn first_page(path: &Path) -> (String, i64) {
    let source = Source::open(path, None).unwrap();
    let page = source.doc.get_dictionary(source.page_ids[0]).unwrap();
    (words(&source, 0), page.get(b"Rotate").map_or(0, |turn| turn.as_i64().unwrap()))
}

fn words(source: &Source, page: usize) -> String {
    source.page_text(page).letters.iter().map(|l| l.text.as_str()).collect()
}

fn turns(s: &mut Screen) -> i64 {
    s.project(|p, _| i64::from(p.document().pages[0].turns) * 90)
}

/// Another program saves the file a little later.
fn change_elsewhere(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
    let later = SystemTime::now() + Duration::from_secs(10);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(later).unwrap();
}

#[test]
fn what_others_changed_is_not_written_over_unasked() {
    let (mut s, target) = saved();
    let question = "“result.pdf” has changed since you saved it here.\nIf you replace it, those changes are lost.";
    let mut twin = std::fs::read(&target).unwrap();
    let middle = twin.len() / 2;
    twin[middle] ^= 1;
    for (other, what) in [(simple("Theirs", 1), "another size"), (twin, "the same size")] {
        s.keys("cmd-r cmd-s");
        assert_eq!(s.question(), None, "{what}");
        change_elsewhere(&target, &other);
        let (focus, count) = (s.focused(), s.questions());
        s.keys("cmd-r cmd-s");
        assert_eq!(s.question().as_deref(), Some(question), "{what}");
        // The menu still works while the Mac's own questions are on screen. One is enough.
        s.focus(&focus);
        s.act(Save);
        assert_eq!(s.questions(), count + 1);
        s.answer("Cancel");
        assert_eq!(s.question(), None);
        assert_eq!(std::fs::read(&target).unwrap(), other);
        assert!(!s.project(|p, _| p.is_saved()));
        s.keys("cmd-s");
        s.answer("Replace");
        assert_eq!(first_page(&target), ("Mine 1".into(), turns(&mut s)));
        assert!(s.project(|p, _| p.is_saved()));
    }
    // Some drives only change the date, a little after the file was written.
    let mine = std::fs::read(&target).unwrap();
    change_elsewhere(&target, &mine);
    s.keys("cmd-r cmd-s");
    assert_eq!((s.question(), first_page(&target).1), (None, turns(&mut s)));
}

#[test]
fn a_file_that_others_changed_can_stay_as_it_is() {
    let (mut s, target) = saved();
    let second = target.with_file_name("second.pdf");
    let _ = std::fs::remove_file(&second);
    let suggested = s.save_to(Some(second.clone()));
    change_elsewhere(&target, &simple("Theirs", 1));
    s.keys("cmd-r cmd-s");
    s.answer("Save as…");
    assert_eq!(suggested.take(), Some(target.with_file_name("result (edited).pdf")));
    assert_eq!((first_page(&target).0.as_str(), first_page(&second).0.as_str()), ("Theirs 1", "Mine 1"));
    // From now on, this is the document's file.
    s.keys("cmd-r cmd-s");
    assert_eq!((first_page(&second).1, suggested.take(), s.question()), (turns(&mut s), None, None));
}

#[test]
fn saving_without_changes_leaves_the_file_alone() {
    let (mut s, target) = saved();
    let theirs = simple("Theirs", 1);
    change_elsewhere(&target, &theirs);
    s.keys("cmd-s");
    assert_eq!(s.question(), None);
    assert_eq!(std::fs::read(&target).unwrap(), theirs);
    // Unless it's gone.
    std::fs::remove_file(&target).unwrap();
    s.keys("cmd-s");
    assert_eq!((s.question(), first_page(&target).0.as_str()), (None, "Mine 1"));
}

#[test]
fn a_new_document_in_a_cleared_window_gets_a_file_of_its_own() {
    let (mut s, target) = saved();
    let at = s.thumbnail(0).center();
    s.click(at);
    s.keys("cmd-a backspace");
    assert!(s.project(|p, _| p.document().pages.is_empty()));
    let (next, place) = (file("b.pdf", &simple("Next", 1)), s.pages().center());
    s.drop_files(std::slice::from_ref(&next), place);
    assert_eq!(s.project(|p, _| p.name()), "b.pdf");
    let named = target.with_file_name("c.pdf");
    let suggested = s.save_to(Some(named.clone()));
    s.keys("cmd-s");
    assert_eq!(suggested.take(), Some(next.with_file_name("b (edited).pdf")));
    assert_eq!((first_page(&target).0.as_str(), first_page(&named).0.as_str()), ("Mine 1", "Next 1"));
}

#[test]
fn a_cleared_window_that_gets_its_pages_back_keeps_its_file() {
    let (mut s, target) = saved();
    let (at, place) = (s.thumbnail(0).center(), s.pages().center());
    s.click(at);
    s.keys("cmd-a backspace");
    s.drop_files(&[file("notes.txt", b"not a PDF")], place);
    s.answer("OK");
    let suggested = s.save_to(None);
    s.keys("cmd-z cmd-r cmd-s");
    assert_eq!((suggested.take(), first_page(&target)), (None, ("Mine 1".into(), 90)));
}

#[test]
fn the_last_change_ends_up_in_the_file() {
    let original = file("long.pdf", &simple("Mine", 30));
    let target = original.with_file_name("result.pdf");
    let mut s = Screen::new(&[original]);
    s.save_to(Some(target.clone()));
    s.keys("cmd-s");
    // Swaps two pages far out of sight, so there's nothing to draw. Only files are written in the background.
    let change = |s: &mut Screen| {
        let last = s.page_id(29);
        s.change(|p, cx| p.move_to(&[last], 28, cx));
    };
    for round in 0..60 {
        change(&mut s);
        s.start(Save);
        while s.in_background() == 0 {
            assert!(s.step());
        }
        // The first file is about to be written.
        change(&mut s);
        s.start(Save);
        s.settle();
        let last = s.project(|p, _| p.document().pages[29].index + 1);
        assert_eq!(words(&Source::open(&target, None).unwrap(), 29), format!("Mine {last}"), "{round}");
        assert!(s.project(|p, _| p.is_saved()), "{round}");
        assert_eq!(s.question(), None);
    }
}

#[test]
fn closing_waits_for_selected_pages_too() {
    for round in 0..10 {
        let (mut s, target) = saved_in_round(round);
        let part = target.with_file_name("part.pdf");
        let _ = std::fs::remove_file(&part);
        let suggested = s.save_to(Some(part.clone()));
        s.start(SaveSelectedPages);
        while suggested.borrow().is_none() {
            assert!(s.step());
        }
        s.start(CloseWindow);
        while s.step() {
            assert!(s.is_open() || part.exists(), "{round}");
        }
        assert!(!s.is_open());
    }
}

#[test]
fn closing_never_loses_what_you_changed_in_the_meantime() {
    let mut asked_again = 0;
    for round in 0.. {
        let (mut s, target) = saved_in_round(round);
        s.turn();
        s.act(CloseWindow);
        s.reply("Save");
        (0..round * 3).for_each(|_| _ = s.step());
        if !s.is_open() {
            assert_eq!(first_page(&target).1, 90);
            break;
        }
        s.turn();
        s.settle();
        if s.is_open() {
            assert_eq!(s.question().as_deref(), Some("Save your changes to “result.pdf”?"), "{round}");
            s.answer("Save");
            asked_again += 1;
        }
        assert!(!s.is_open());
        assert_eq!(first_page(&target).1, 180, "{round}");
    }
    assert!(asked_again > 0);
}

#[test]
fn quitting_looks_at_every_window_until_all_are_done() {
    let (mut s, target) = saved();
    let first = s.here();
    let second = s.open_window(file("b.pdf", &simple("B", 1)));
    s.turn();
    let third = s.open_window(file("c.pdf", &simple("C", 1)));
    s.go_to(&first);
    s.turn();
    s.go_to(&third);
    s.act(Quit);
    s.go_to(&first);
    assert_eq!(s.question().as_deref(), Some("Save your changes to “result.pdf”?"));
    assert_eq!(s.cx.update(|cx| cx.active_window()), Some(first.0), "you see what it's about");
    s.answer("Don't save");
    assert_eq!(first_page(&target).1, 0);
    // This one can't change any more. Another one could, while you're asked about the next.
    assert!(!s.is_open());
    assert_eq!(s.question().as_deref(), Some("Save your changes to “b.pdf”?"));
    s.go_to(&third);
    s.turn();
    s.answer("Don't save");
    assert_eq!(s.question().as_deref(), Some("Save your changes to “c.pdf”?"));
    s.answer("Cancel");
    assert!(s.is_open());
    s.go_to(&second);
    assert!(!s.is_open());
}

#[test]
fn one_question_at_a_time() {
    let (mut s, target) = saved();
    s.turn();
    let open = s.save_later();
    let target = |name: &str| target.with_file_name(name);
    let is_there = |name: &str| target(name).exists();
    ["one.pdf", "two.pdf"].iter().for_each(|name| _ = std::fs::remove_file(target(name)));
    // The Mac's own window doesn't keep the shortcuts from working.
    s.keys("cmd-shift-s");
    let one = open.borrow_mut().pop().unwrap();
    s.keys("cmd-shift-s cmd-s");
    s.act(SaveSelectedPages);
    s.act(SaveLocked);
    s.act(SaveSmaller);
    s.wait(1.);
    assert!(open.borrow().is_empty() && !s.has_dialog());
    one.send(Ok(Some(target("one.pdf")))).unwrap();
    s.settle();
    assert!(is_there("one.pdf") && s.project(|p, _| p.is_saved()));
    // The next question can come, however the last one ended.
    s.act(SaveSelectedPages);
    let two = open.borrow_mut().pop().unwrap();
    s.keys("cmd-shift-s");
    assert!(open.borrow().is_empty());
    two.send(Ok(Some(target("two.pdf")))).unwrap();
    s.settle();
    assert!(is_there("two.pdf"));
    for _ in 0..2 {
        s.keys("cmd-shift-s");
        open.borrow_mut().pop().unwrap().send(Ok(None)).unwrap();
        s.settle();
        s.act(SaveSelectedPages);
        open.borrow_mut().pop().unwrap().send(Ok(None)).unwrap();
        s.settle();
    }
    s.act(SaveLocked);
    s.wait(1.);
    assert!(s.has_dialog());
}

#[test]
fn it_says_so_when_saving_takes_long() {
    let (mut s, _) = saved();
    let state = |s: &mut Screen| {
        let workspace = s.workspace.clone();
        s.cx.update(|cx| workspace.read(cx).state(cx))
    };
    assert_eq!(state(&mut s), "2 pages");
    let mut times_seen = 0;
    for is_slow in [false, true] {
        for _ in 0..20 {
            s.turn();
            assert_eq!(state(&mut s), "2 pages · Edited");
            s.start(Save);
            let mut seen = false;
            while s.step() {
                if is_slow {
                    s.let_time_pass_meanwhile(0.4);
                }
                seen |= state(&mut s) == "2 pages · Saving…";
            }
            assert_eq!(state(&mut s), "2 pages");
            times_seen += usize::from(seen);
        }
        // Fast drives don't make it flicker.
        assert_eq!(times_seen > 0, is_slow);
    }
}
