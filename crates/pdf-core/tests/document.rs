mod common;

use common::simple;
use pdf_core::{Color, Document, Edit, FontUse, History, PageId, Source, Style, TextBox};

/// Every page as "<file><page number>", so the order is easy to read.
fn order(d: &Document) -> String {
    d.pages.iter().map(|p| format!("{}{}", p.source.name, p.index + 1)).collect::<Vec<_>>().join(" ")
}

fn ids(d: &Document, at: &[usize]) -> Vec<PageId> {
    at.iter().map(|&i| d.pages[i].id).collect()
}

fn file(name: &str, pages: usize) -> Document {
    let mut d = Document::default();
    d.insert(0, &Source::from_bytes(name, simple(name, pages), None).unwrap());
    d
}

#[test]
fn two_plus_two_plus_two() {
    let open = |name: &str| Source::from_bytes(name, simple(name, 2), None).unwrap();
    let mut d = Document::default();
    d.insert(0, &open("a"));
    d.insert(2, &open("b"));
    let new = d.insert(1, &open("c"));
    assert_eq!(order(&d), "a1 c1 c2 a2 b1 b2");
    assert_eq!(new, ids(&d, &[1, 2]));
}

#[test]
fn inserting_past_the_end_appends() {
    let mut d = file("a", 1);
    d.insert(99, &Source::from_bytes("b", simple("b", 1), None).unwrap());
    assert_eq!(order(&d), "a1 b1");
}

#[test]
fn same_file_twice_gets_separate_ids() {
    let a = Source::from_bytes("a", simple("a", 1), None).unwrap();
    let mut d = Document::default();
    d.insert(0, &a);
    d.insert(1, &a);
    assert_ne!(d.pages[0].id, d.pages[1].id);
}

#[test]
fn moving_keeps_page_order() {
    let mut d = file("a", 5);
    let picked = ids(&d, &[3, 1]);
    d.move_to(&picked, 0);
    assert_eq!(order(&d), "a2 a4 a1 a3 a5");
    let mut d = file("a", 5);
    let picked = ids(&d, &[0, 2]);
    d.move_to(&picked, 5);
    assert_eq!(order(&d), "a2 a4 a5 a1 a3");
}

#[test]
fn moving_to_own_place_changes_nothing() {
    for before in [1, 2, 3] {
        let mut d = file("a", 4);
        let picked = ids(&d, &[1, 2]);
        d.move_to(&picked, before);
        assert_eq!(order(&d), "a1 a2 a3 a4", "before {before}");
    }
}

#[test]
fn rotating_wraps_at_four() {
    let mut d = file("a", 2);
    let first = ids(&d, &[0]);
    d.rotate(&first, -1);
    assert_eq!((d.pages[0].turns, d.pages[1].turns), (3, 0));
    d.rotate(&first, 2);
    assert_eq!(d.pages[0].turns, 1);
}

#[test]
fn removes_and_extracts() {
    let mut d = file("a", 4);
    let picked = ids(&d, &[2, 0]);
    assert_eq!(order(&d.only(&picked)), "a1 a3");
    d.remove(&picked);
    assert_eq!(order(&d), "a2 a4");
}

#[test]
fn some_changes_of_a_page_replace_others() {
    let mut d = file("a", 2);
    let page = d.pages[1].id;
    let text = |size: f64| {
        let style = Style {
            font: FontUse::Pdf(0),
            size,
            stretch: 1.0,
            slant: 0.0,
            rise: 0.0,
            spacing: 0.0,
            color: Color::Rgb([0; 3]),
            copies: vec![],
            marks: vec![],
        };
        Edit::Text(TextBox::new(Default::default(), style, None))
    };
    let sizes = |d: &Document| -> Vec<f64> {
        d.pages[1]
            .edits()
            .iter()
            .map(|edit| match &**edit {
                Edit::Text(b) => b.usual_size,
                Edit::Item(_) => panic!("there are only text boxes"),
            })
            .collect()
    };
    assert_eq!(d.replace(page, &[], vec![text(1.0), text(2.0), text(3.0), text(4.0)]), 0);
    let before = d.clone();
    assert_eq!(d.replace(page, &[1, 0], vec![text(5.0)]), 2);
    assert_eq!((sizes(&d), sizes(&before)), (vec![3.0, 4.0, 5.0], vec![1.0, 2.0, 3.0, 4.0]));
    assert!(d.pages[0].edits().is_empty());
}

#[test]
fn undo_and_redo() {
    let mut h = History::new(file("a", 3));
    let first = ids(h.now(), &[0]);
    h.change(None, |d| d.remove(&first));
    h.change(None, |d| d.rotate(&[d.pages[0].id], 1));
    assert!(h.undo());
    assert_eq!(h.now().pages[0].turns, 0);
    assert!(h.undo());
    assert_eq!(order(h.now()), "a1 a2 a3");
    assert!(!h.undo());
    assert!(h.redo());
    assert_eq!(order(h.now()), "a2 a3");
    // A new change drops what could have been redone.
    h.change(None, |d| d.remove(&[d.pages[0].id]));
    assert!(!h.redo());
    assert_eq!(order(h.now()), "a3");
}

#[test]
fn joined_changes_undo_as_one() {
    let mut h = History::new(file("a", 1));
    let page = ids(h.now(), &[0]);
    for join in [Some(7), Some(7), Some(7), Some(8)] {
        h.change(join, |d| d.rotate(&page, 1));
    }
    assert_eq!(h.now().pages[0].turns, 0);
    h.undo();
    assert_eq!(h.now().pages[0].turns, 3);
    h.undo();
    assert_eq!(h.now().pages[0].turns, 0);
    assert!(!h.undo());
}

#[test]
fn undo_ends_a_burst() {
    let mut h = History::new(file("a", 1));
    let page = ids(h.now(), &[0]);
    h.change(Some(1), |d| d.rotate(&page, 1));
    h.undo();
    h.redo();
    h.change(Some(1), |d| d.rotate(&page, 1));
    h.undo();
    assert_eq!(h.now().pages[0].turns, 1);
}

#[test]
fn saved_marker_follows_undo() {
    let mut h = History::new(file("a", 1));
    let page = ids(h.now(), &[0]);
    assert!(h.is_saved());
    h.change(Some(1), |d| d.rotate(&page, 1));
    assert!(!h.is_saved());
    let written = h.checkpoint();
    h.mark_saved(written);
    // Typing on after a save must count as unsaved, even within one burst.
    h.change(Some(1), |d| d.rotate(&page, 1));
    assert!(!h.is_saved());
    h.undo();
    assert!(h.is_saved());
    h.undo();
    assert!(!h.is_saved());
    h.redo();
    assert!(h.is_saved());
}

#[test]
fn a_change_made_while_saving_counts_as_unsaved() {
    let mut h = History::new(file("a", 1));
    let page = ids(h.now(), &[0]);
    h.change(Some(1), |d| d.rotate(&page, 1));
    let written = h.checkpoint();
    h.change(Some(1), |d| d.rotate(&page, 1));
    h.mark_saved(written);
    assert!(!h.is_saved());
    h.undo();
    assert!(h.is_saved(), "undo comes back to exactly what was saved");
}

#[test]
fn a_different_change_after_undo_counts_as_unsaved() {
    let mut h = History::new(file("a", 1));
    let page = ids(h.now(), &[0]);
    h.change(None, |d| d.rotate(&page, 1));
    let written = h.checkpoint();
    h.undo();
    h.change(None, |d| d.rotate(&page, 2));
    h.mark_saved(written);
    assert!(!h.is_saved());
}
