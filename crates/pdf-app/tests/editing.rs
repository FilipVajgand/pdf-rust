//! Editing text in the window. What counts is what the saved file would say.
#![allow(clippy::cloned_ref_to_slice_refs)]

mod common;

use common::{pdf::PdfBuilder, *};
use gpui::*;
use std::prelude::v1::test;

/// The outline of a box that's in the way: #D98A00.
const AMBER: [u8; 3] = [0xD9, 0x8A, 0x00];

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
    s.type_text("𝄞");
    let (text, selected) = s.editor(|e, window, cx| {
        let selected = e.selected_text_range(true, window, cx).unwrap().range;
        (e.text_for_range(4..6, &mut None, window, cx), selected)
    });
    assert_eq!((text.as_deref(), selected), (Some("𝄞"), 6..6));
    s.keys("cmd-z cmd-z");
    assert_eq!(s.lines(0), ["Cafe 14"]);
}

#[test]
fn unfinished_accents() {
    let mut s = Screen::new(&[page(&at(50., 200., "Cafe 14"))]);
    s.click_after("Cafe");
    let mark = |s: &mut Screen, text: &str, selected: std::ops::Range<usize>| {
        s.editor(|e, window, cx| e.replace_and_mark_text_in_range(None, text, Some(selected), window, cx));
        s.settle();
    };
    // Part of it can be selected, and what comes next replaces all of it.
    mark(&mut s, "abc", 1..2);
    assert_eq!(s.selected_text(), "b");
    mark(&mut s, "xy", 2..2);
    assert_eq!(s.lines(0), ["Cafexy 14"]);
    // Deleting ends it.
    s.keys("backspace");
    assert_eq!(s.editor(|e, window, cx| e.marked_text_range(window, cx)), None);
    s.type_text("s");
    assert_eq!(s.lines(0), ["Cafexs 14"]);
}

#[test]
fn what_replaces_deleted_words_looks_like_them() {
    let content = "BT /F1 12 Tf 50 200 Td (Boarding ) Tj /F2 12 Tf (starts) Tj /F1 12 Tf ( at nine) Tj ET";
    let mut s = Screen::new(&[page(content)]);
    let word = s.find(0, "starts").center();
    s.click_with(word, NONE, 2);
    s.keys("backspace");
    s.type_text("ends");
    assert_eq!(s.lines(0), ["Boarding ends at nine"]);
    assert_eq!(fonts_of(&mut s, "ends"), ["Helvetica-Bold"]);
}

#[test]
fn tab_does_nothing() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    s.keys("tab shift-tab");
    s.type_text("5");
    assert_eq!(s.lines(0), ["Gate 145"]);
}

#[test]
fn caret_blinks_while_the_window_is_in_front() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    let first = s.window;
    let to_front = |s: &mut Screen, window: AnyWindowHandle| {
        s.cx.update_window(window, |_, window, _| window.activate_window()).unwrap();
        s.settle();
    };
    to_front(&mut s, first);
    s.click_after("Gate 14");
    let has_caret = |s: &mut Screen| {
        let caret = s.caret().center();
        color(&s.shot("caret"), caret) != [255; 3]
    };
    assert!(has_caret(&mut s));
    s.wait(0.55);
    assert!(!has_caret(&mut s));
    // What you type shows it again right away.
    s.type_text("5");
    assert!(has_caret(&mut s));
    let other = s.cx.open_window(size(px(100.), px(100.)), |_, cx| cx.new(|_| Empty)).unwrap();
    to_front(&mut s, other.into());
    assert!(!has_caret(&mut s));
    s.wait(0.55);
    assert!(!has_caret(&mut s));
    to_front(&mut s, first);
    assert!(has_caret(&mut s));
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
fn undo_puts_the_caret_where_it_changed_something() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14 opens at nine"))]);
    s.click_after("Gate 1");
    s.type_text("9");
    s.keys("cmd-down cmd-z");
    assert_eq!(s.around_caret(), ("Gate 1".into(), "4 opens at nine".into()));
    s.keys("cmd-down cmd-shift-z");
    assert_eq!(s.around_caret(), ("Gate 19".into(), "4 opens at nine".into()));
}

fn two_pages() -> std::path::PathBuf {
    let b = PdfBuilder::new().font("F1", "Helvetica").page(400., 300., &at(50., 250., "Gate 14"));
    file("two.pdf", &b.page(400., 300., &at(50., 250., "Seat 7A")).build())
}

#[test]
fn undo_shows_what_it_changed() {
    let mut s = Screen::new(&[two_pages()]);
    s.click_after("Gate");
    s.type_text("s");
    s.keys("escape escape");
    let view = s.pages();
    s.scroll(view.center(), 0., -600., NONE);
    assert!(s.find(0, "Gates").bottom() < view.top());
    s.keys("cmd-z");
    let gate = s.find(0, "Gate");
    assert!(gate.top() > view.top() && gate.bottom() < view.bottom(), "{gate:?} in {view:?}");
    assert_eq!(s.selected(), [1]);
    // If it's in sight, nothing moves, not even if the page starts further up.
    s.scroll(view.center(), 0., 1000., NONE);
    s.scroll(view.center(), 0., -50., NONE);
    let before = s.page(0);
    assert!(before.top() < view.top());
    s.keys("cmd-shift-z");
    assert_eq!((s.page(0), s.lines(0)), (before, vec!["Gates 14".to_owned()]));
}

#[test]
fn undo_of_a_turn_shows_the_page() {
    let mut s = Screen::new(&[two_pages()]);
    let (first, second) = (s.thumbnail(0).center(), s.thumbnail(1).center());
    s.click(second);
    s.keys("cmd-r");
    s.click(first);
    let view = s.pages();
    assert!(s.page(1).top() > view.center().y);
    s.keys("cmd-z");
    assert!(s.page(1).top() < view.center().y);
    assert_eq!(s.selected(), [2]);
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

/// Nobody would find it again anywhere else, not even in the saved file.
#[test]
fn text_can_not_be_dragged_off_its_page() {
    let mut s = Screen::new(&[two_pages()]);

    for turned in [false, true] {
        if turned {
            s.keys("escape escape");
            let first = s.thumbnail(0).center();
            s.click(first);
            s.keys("cmd-r");
        }
        // The next page is below this one.
        for (x, y) in [(0., 700.), (0., -700.), (-900., 0.), (900., 0.), (900., 900.)] {
            let words = s.find(0, "Gate");
            s.click(words.center());
            // The handles for the sides are where the text starts and ends.
            let (area, middle) = (s.outline(), s.outline().center());
            let edge = if turned { point(area.right(), middle.y) } else { point(middle.x, area.top()) };
            s.drag(edge, edge + point(px(x), px(y)));
            // Not only its middle: letters beyond the edge would be gone when the file is opened again.
            let (paper, text) = (s.page(0).dilate(px(1.)), s.find(0, "Gate 14"));
            assert!(text.is_contained_within(&paper), "{x} {y}: {text:?} isn't on {paper:?}");
            let gaps = [text.left() - paper.left(), paper.right() - text.right(), text.top() - paper.top()];
            assert!(gaps.into_iter().chain([paper.bottom() - text.bottom()]).any(|gap| gap < px(12.)), "{x} {y}");
            assert_eq!(s.lines(1), ["Seat 7A"]);
            // It's one step to undo, as always.
            s.keys("cmd-z");
            assert_eq!(s.find(0, "Gate"), words);
        }
    }
}

/// A box can be much wider than its text, and any line can be the longest.
#[test]
fn the_text_counts_and_not_its_box() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate");
    let right = s.handle(true);
    s.drag(right, right + point(px(400.), px(0.)));
    s.click_after("14");
    s.keys("enter");
    s.type_text("opens at noon");
    let grab = |s: &mut Screen| point(s.outline().center().x, s.outline().top());
    let (edge, before) = (grab(&mut s), s.find(0, "Gate"));
    s.drag(edge, edge + point(px(200.), px(0.)));
    assert!(is_near(s.find(0, "Gate").left(), before.left() + px(200.), 1.));
    let edge = grab(&mut s);
    s.drag(edge, edge + point(px(900.), px(0.)));
    let (paper, longest) = (s.page(0), s.find(0, "opens at noon"));
    assert!(is_near(longest.right(), paper.right(), 2.), "{longest:?} {paper:?}");
}

/// Text can be partly beyond the edge, because it got longer there. It doesn't jump when it's picked up.
#[test]
fn text_beyond_the_edge_moves_smoothly() {
    let mut s = Screen::new(&[page(&at(330., 200., "Gate 14"))]);
    s.click_after("14");
    s.type_text(" and much more");
    let (right, words, paper) = (s.handle(true), s.find(0, "Gate"), s.page(0));
    assert!(right.x > paper.right() + px(50.));
    s.drag(right, right - point(px(10.), px(0.)));
    assert!(is_near(s.handle(true).x, right.x - px(10.), 1.), "{right:?} {:?}", s.handle(true));
    s.keys("cmd-z");
    let edge = point(s.outline().left() + px(30.), s.outline().top());
    // There and back again.
    s.press(edge, NONE, 1);
    s.move_to(edge - point(px(300.), px(0.)), Some(MouseButton::Left));
    assert!(s.handle(true).x < paper.right());
    s.move_to(edge, Some(MouseButton::Left));
    s.release(edge, NONE, 1);
    assert_eq!((s.find(0, "Gate"), s.handle(true)), (words, right));
    s.drag(edge, edge + point(px(-20.), px(60.)));
    let now = s.find(0, "Gate");
    assert!(is_near(now.left(), words.left() - px(20.), 1.) && is_near(now.top(), words.top() + px(60.), 1.));
    // It can't go further out.
    let edge = point(s.outline().left() + px(30.), s.outline().top());
    s.drag(edge, edge + point(px(200.), px(0.)));
    assert!(is_near(s.find(0, "Gate").left(), now.left(), 1.));
}

#[test]
fn a_side_stops_at_the_edge_of_the_page() {
    let mut s = Screen::new(&[page(&at(150., 200., "Gate 14"))]);
    let paper = s.page(0).dilate(px(1.));
    for align in ["left", "center", "right"] {
        for right in [true, false] {
            s.click_after("Gate");
            s.click(bar(align));
            let side = s.handle(right);
            s.drag(side, side + point(px(if right { 900. } else { -900. }), px(0.)));
            let (text, side) = (s.find(0, "Gate 14"), s.handle(right).x);
            assert!(paper.left() < text.left() && text.right() < paper.right(), "{align} {right}: {text:?} {paper:?}");
            assert!(is_near(side, if right { paper.right() } else { paper.left() }, 8.), "{align} {right}: {side:?}");
            s.keys("cmd-z cmd-z");
        }
    }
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
    s.type_text("2");
    assert!(!s.editor(|e, _, _| e.is_in_the_way()));
    s.type_text(" or 13");
    assert!(s.editor(|e, _, _| e.is_in_the_way()));
    assert_eq!(edge(&mut s), AMBER);
    s.keys("cmd-z");
    assert!(!s.editor(|e, _, _| e.is_in_the_way()));
}

#[test]
fn a_box_is_at_least_one_letter_wide() {
    let mut s = Screen::new(&[page(&at(150., 200., "Gate 14"))]);
    s.click_after("Gate");
    let (left, right) = (s.handle(false), s.handle(true));
    s.drag(right, left - point(px(60.), px(0.)));
    assert!(s.handle(true).x > left.x + px(12.));
    assert_eq!(s.lines(0).concat(), "Gate14");
    assert!(s.lines(0).len() > 3, "{:?}", s.lines(0));
    assert!(is_near(s.handle(false).x, left.x, 1.));
    // The same from the other side: the box doesn't get pushed away.
    s.keys("cmd-z");
    let (left, right) = (s.handle(false), s.handle(true));
    s.drag(left, right + point(px(60.), px(0.)));
    assert!(s.handle(false).x < right.x && is_near(s.handle(true).x, right.x, 8.), "{:?} {right:?}", s.handle(true));
}

#[test]
fn a_centered_box_keeps_its_other_side() {
    let mut s = Screen::new(&[page(&at(150., 200., "Gate 14"))]);
    s.click_after("Gate");
    s.click(bar("center"));
    let (left, right) = (s.handle(false), s.handle(true));
    s.drag(right, right + point(px(60.), px(0.)));
    assert!(is_near(s.handle(false).x, left.x, 1.) && is_near(s.handle(true).x, right.x + px(60.), 1.));
    let text = s.find(0, "Gate 14");
    assert!(is_near(text.center().x, (left.x + right.x) / 2. + px(30.), 1.5), "{text:?}");
}

#[test]
fn a_drag_ends_when_the_button_was_released_elsewhere() {
    let mut s = Screen::new(&[page(&at(150., 200., "Gate 14"))]);
    s.click_after("Gate");
    let right = s.handle(true);
    let to = |by: f32| right + point(px(by), px(0.));
    s.press(right, NONE, 1);
    s.move_to(to(40.), Some(MouseButton::Left));
    s.move_to(to(80.), None);
    s.move_to(to(120.), None);
    assert!(!s.editor(|e, _, _| e.is_dragging()));
    assert!(is_near(s.handle(true).x, right.x + px(40.), 1.));
}

#[test]
fn a_shaky_click_on_the_outline_moves_nothing() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate");
    let b = s.outline();
    let edge = point(b.center().x, b.top());
    s.press(edge, NONE, 1);
    s.move_to(edge + point(px(2.), px(1.)), Some(MouseButton::Left));
    s.release(edge, NONE, 1);
    assert!(s.editor(|e, _, _| e.is_box_selected()));
    assert!(s.project(|p, _| p.is_saved()));
}

#[test]
fn a_moved_box_is_above_what_it_covers() {
    let content = [at(50., 200., "Gate 14 opens at nine"), at(60., 100., "Seat 7A")].concat();
    let mut s = Screen::new(&[page(&content)]);
    let (gate, seat) = (s.find(0, "Gate"), s.find(0, "Seat 7A"));
    s.click_after("Gate");
    let b = s.outline();
    let edge = point(b.center().x, b.top());
    s.drag(edge, edge + point(px(0.), seat.top() - gate.top()));
    // What's below it can't be clicked, so it isn't outlined either.
    s.move_to(s.pages().bottom_right() - point(px(30.), px(30.)), None);
    let without = s.shot("moved");
    s.move_to(seat.center(), None);
    assert!(s.shot("moved") == without);
    s.keys("escape escape");
    s.click(seat.center());
    let (before, after) = s.around_caret();
    assert_eq!(before + &after, "Gate 14 opens at nine");
}

#[test]
fn the_smaller_of_two_boxes_is_meant() {
    let content = format!("BT 0.8 g /F1 200 Tf 40 80 Td (OO) Tj ET 0 g {}", at(100., 145., "Paid"));
    let mut s = Screen::new(&[page(&content)]);
    let word = s.find(0, "Paid").center();
    s.click(word);
    let (before, after) = s.around_caret();
    assert_eq!(before + &after, "Paid");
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
    assert!(s.editor(|e, _, _| e.is_box_selected()));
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
    // It can also go back from there.
    s.press(to.center(), NONE, 1);
    s.release(to.center(), NONE, 1);
    s.press(to.center(), NONE, 2);
    s.move_to(from, Some(MouseButton::Left));
    s.release(from, NONE, 2);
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
    assert_eq!(s.copied().as_deref(), Some("14"));
    s.keys("cmd-x cmd-left cmd-v");
    assert_eq!(s.lines(0), ["14Gate"]);
    // Text from other programs often comes with a line break at its end.
    s.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("1\t2\r\n".into())));
    s.keys("cmd-v");
    assert_eq!(s.lines(0), ["141 2Gate"]);
    s.keys("cmd-z");
    assert_eq!(s.lines(0), ["14Gate"]);
    // Nothing is selected, so nothing is cut.
    s.keys("cmd-x");
    assert_eq!((s.lines(0), s.copied().as_deref()), (vec!["14Gate".to_owned()], Some("1\t2\r\n")));
    // With the whole box selected, it's about all of its text.
    s.keys("escape cmd-c cmd-v");
    assert_eq!((s.lines(0), s.copied().as_deref()), (vec!["14Gate".to_owned()], Some("14Gate ")));
    s.keys("cmd-x");
    assert_eq!(s.lines(0), [""; 0]);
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
fn an_unfinished_accent_needs_no_notice() {
    let mut s = Screen::new(&[sample("chrome-letter.pdf")]);
    s.click_after("Signed on 1");
    s.editor(|e, window, cx| e.replace_and_mark_text_in_range(None, "´", None, window, cx));
    s.settle();
    assert_eq!(s.told(), [""; 0]);
    s.editor(|e, window, cx| e.replace_text_in_range(None, "é", window, cx));
    s.settle();
    assert_eq!(s.told(), ["“é” isn't in this PDF's Georgia, so that word uses the Georgia on this Mac."]);
}

#[test]
fn letters_that_no_font_has() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate");
    // Whoever types it again wants to know why again.
    for n in 1..3 {
        s.type_text("\u{378}");
        assert_eq!(s.told(), vec!["No font on this Mac can write “\u{378}” in a PDF."; n]);
    }
    assert_eq!(s.lines(0), ["Gate 14"]);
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
fn added_text_is_upright_on_a_turned_page() {
    let mut s = Screen::new(&[page("")]);
    s.keys("cmd-r");
    let at = s.page(0).center();
    s.add_text(0, at);
    s.type_text("Seat 7A");
    let text = s.find(0, "Seat 7A");
    assert!(text.size.width > text.size.height * 2., "{text:?}");
    assert!(is_near(text.left(), at.x, 2.) && is_near(text.center().y, at.y, 4.), "{text:?} {at:?}");
}

#[test]
fn undo_takes_added_text_away() {
    let mut s = Screen::new(&[page("")]);
    let at = s.page(0).center();
    s.add_text(0, at);
    s.type_text("Seat");
    s.keys("cmd-z");
    assert!(!s.is_editing());
    assert_eq!(s.lines(0), [""; 0]);
    s.keys("cmd-shift-z");
    assert_eq!(s.lines(0), ["Seat"]);
}

#[test]
fn a_scan_with_added_text_needs_no_explanation() {
    let mut s = Screen::new(&[page("q 300 0 0 200 50 50 cm 0.8 g 0 0 1 1 re f Q")]);
    let at = s.page(0).center();
    s.add_text(0, at);
    s.type_text("Seat");
    s.keys("escape escape");
    s.click(at + point(px(0.), px(100.)));
    assert_eq!(s.told(), [""; 0]);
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
fn the_view_stays_put_while_the_mouse_is_down() {
    let mut s = Screen::new(&[page(&at(50., 150., "Boarding starts at gate 14 and ends at nine sharp"))]);
    s.keys("cmd-= cmd-= cmd-= cmd-=");
    let view = s.pages();
    // A click close to the edge scrolls once it's over.
    s.scroll_to("starts", point(view.center().x, view.bottom() - px(12.)));
    let (word, before) = (s.find(0, "starts").center(), s.page(0));
    s.press(word, NONE, 1);
    assert_eq!(s.page(0), before);
    s.release(word, NONE, 1);
    assert!(s.caret().bottom() < view.bottom() - px(12.));
    // Dragging a side doesn't bring back a caret that's out of sight.
    s.click_after("Board");
    s.scroll(view.center(), -800., 0., NONE);
    let (right, before) = (s.handle(true), s.page(0));
    assert!(s.caret().right() < view.left() && right.x < view.right(), "{right:?}");
    s.press(right, NONE, 1);
    s.move_to(right - point(px(50.), px(0.)), Some(MouseButton::Left));
    assert_eq!(s.page(0), before);
}

#[test]
fn the_bar_does_not_cover_the_caret() {
    // Two pages, so that they don't have room to spare above them.
    let b = PdfBuilder::new().font("F1", "Helvetica");
    let b = b.page(400., 300., &(at(50., 288., "Gate 14") + &at(50., 150., "Seat 7A"))).page(400., 300., "");
    let mut s = Screen::new(&[file("two.pdf", &b.build())]);
    let below = s.pages().top() + px(40.);
    assert!(s.find(0, "Gate").top() < below);
    s.click_after("Gate");
    assert!(s.caret().top() > below, "{:?}", s.caret());
    // Also further down the page.
    s.keys("escape escape cmd-= cmd-= cmd-= cmd-=");
    let place = point(s.pages().center().x, below - px(10.));
    s.scroll_to("Seat", place);
    s.click_after("Seat");
    assert!(s.caret().top() > below, "{:?}", s.caret());
}

#[test]
fn a_click_finds_text_that_was_typed_a_moment_ago() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    s.click_after("Gate 14");
    let position = s.caret().center() + point(px(60.), px(0.));
    // All of this happens before the app had time to look for the boxes again.
    let key = |key: &'static str| Keystroke::parse(key).unwrap();
    let letters = " or gate 15".chars().map(|c| Keystroke { key_char: Some(c.to_string()), ..key("a") });
    let (button, modifiers) = (MouseButton::Left, NONE);
    let press = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
    let mut keys: Vec<Keystroke> = letters.collect();
    keys.extend([key("escape"), key("escape")]);
    for key in keys {
        s.cx.update_window(s.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
    }
    let press = press.to_platform_input();
    s.cx.update_window(s.window, |_, window, cx| window.dispatch_event(press, cx)).unwrap();
    s.release(position, NONE, 1);
    assert_eq!(s.around_caret().0, "Gate 14 or gate");
}

#[test]
fn clicking_text_selects_its_page() {
    let b = PdfBuilder::new().font("F1", "Helvetica").page(400., 120., &at(50., 60., "Gate 14"));
    let mut s = Screen::new(&[file("two.pdf", &b.page(400., 120., &at(50., 60., "Seat 7A")).build())]);
    assert_eq!(s.selected(), [1]);
    let seat = s.find(1, "Seat").center();
    s.click(seat);
    assert_eq!((s.selected(), s.is_editing()), (vec![2], true));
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
