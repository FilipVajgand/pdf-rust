//! What macOS hears when it wants to end the app, for example because you log out. This has a file of its own, because
//! it's about the whole app.

mod common;

use common::{Screen, file, pdf::simple};
use pdf_app::{SaveSelectedPages, may_end};
use std::prelude::v1::test;

#[test]
fn macos_waits_while_something_would_be_lost() {
    let original = file("a.pdf", &simple("A", 2));
    let [target, part] = ["result.pdf", "part.pdf"].map(|name| original.with_file_name(name));
    for path in [&target, &part] {
        let _ = std::fs::remove_file(path);
    }
    let mut s = Screen::new(&[original]);
    assert!(may_end());
    s.keys("cmd-r");
    assert!(!may_end());
    s.save_to(Some(target));
    s.keys("cmd-s");
    assert!(may_end());
    // The document is saved, but these pages aren't yet.
    let suggested = s.save_to(Some(part.clone()));
    s.start(SaveSelectedPages);
    while suggested.borrow().is_none() {
        assert!(s.step());
    }
    while !part.exists() {
        assert!(!may_end());
        s.change(|p, cx| p.select(vec![], cx));
        assert!(!may_end());
        assert!(s.step());
    }
    s.settle();
    assert!(may_end());
    // You don't want to keep what's in this window.
    let first = s.here();
    s.open_window(file("b.pdf", &simple("B", 1)));
    assert!(may_end());
    s.keys("cmd-r cmd-w");
    assert!(!may_end());
    s.answer("Don't save");
    s.go_to(&first);
    s.settle();
    assert!(may_end());
}
