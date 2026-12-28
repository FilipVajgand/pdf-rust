//! Pages that take forever to read or to draw. Some damaged files have one, and the window has to keep going.

mod common;

use common::*;
use gpui::*;
use pdf_app::{Project, Tool};
use pdf_core::Source;
use std::{prelude::v1::test, time::Instant};

const CANT_CHANGE: &str = "This page can't be drawn, so nothing on it can be changed. It's saved the way it is.";
const STILL_READING: &str = "This page is still being read. Try again in a moment.";

/// A page that's fine, and one below it that nobody has read yet.
fn with_unread(content: &str) -> Screen {
    with_second_page(content, |_| {})
}

fn with_second_page(content: &str, before_it_is_shown: impl FnOnce(&mut Project)) -> Screen {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    let other = Source::open(&page(content), None).ok().unwrap();
    s.change(|p, cx| {
        p.insert(None, &[other], cx);
        before_it_is_shown(p);
    });
    assert!(!is_read(&mut s));
    s
}

/// The time that drawing the second page may take is up, and it hasn't been read either.
fn with_given_up() -> Screen {
    let mut s = with_second_page(&at(50., 200., "Seat 7A"), |p| p.rasters.give_up(p.document().pages[1].id));
    s.settle();
    s
}

fn is_read(s: &mut Screen) -> bool {
    s.project(|p, _| p.document().pages[1].is_read())
}

fn edits(s: &mut Screen) -> Vec<usize> {
    s.project(|p, _| p.document().pages.iter().map(|page| page.edits().len()).collect())
}

fn left(position: Point<Pixels>, click_count: usize, modifiers: Modifiers) -> [PlatformInput; 2] {
    let button = MouseButton::Left;
    [
        MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }.to_platform_input(),
        MouseUpEvent { button, position, modifiers, click_count }.to_platform_input(),
    ]
}

#[test]
fn a_page_that_takes_too_long_says_so() {
    let mut s = with_given_up();
    let (shot, page) = (s.shot("cannot-draw"), s.page(1));
    let around = (-60..60).flat_map(|x| (40..60).map(move |y| (x, y)));
    let dark = around.filter(|(x, y)| {
        let at = point(page.center().x + px(*x as f32), page.top() + px(*y as f32));
        color(&shot, at)[0] < 100
    });
    assert!(dark.count() > 20, "there is text on the page");
}

/// Reading it in the window's own thread would freeze everything, maybe for good.
#[test]
fn a_click_does_not_wait_for_a_page_that_takes_long() {
    for (count, modifiers) in [(1, NONE), (2, NONE), (1, SHIFT)] {
        let mut s = with_unread(&at(50., 200., "Seat 7A"));
        let words = s.find(1, "Seat 7A").center();
        let start = Instant::now();
        for event in left(words, count, modifiers) {
            s.send_now(event);
            assert!(!is_read(&mut s), "{count} {modifiers:?}");
        }
        assert!(start.elapsed().as_secs() < 5, "it waited for {:?}", start.elapsed());
        assert_eq!((s.told(), s.is_editing()), (vec![STILL_READING.to_owned()], false));
        s.settle();
        // It's there now.
        s.click(words);
        s.keys("end");
        s.type_text("B");
        assert_eq!(s.lines(1), ["Seat 7AB"]);
        assert_eq!(s.told().len(), 1);
    }
}

/// Nearly all pages are read in the blink of an eye, so even a quick click works.
#[test]
fn a_click_waits_a_moment() {
    let content: String =
        (0..40).map(|n| at(50., 20. + 7. * n as f64, "Many words in one line of this page")).collect();
    let mut s = with_unread(&content);
    let (words, page) = (s.find(1, "Many").center(), s.project(|p, _| p.document().pages[1].clone()));
    std::thread::scope(|scope| {
        scope.spawn(|| page.boxes());
        for event in left(words, 1, NONE) {
            s.send_now(event);
        }
    });
    assert!(s.is_editing() && s.told().is_empty());
}

#[test]
fn a_page_that_was_given_up_is_left_alone() {
    let mut s = with_given_up();
    let words = s.find(1, "Seat 7A").center();
    let is_untouched = |s: &mut Screen, what: &str, told: usize| {
        assert_eq!((is_read(s), edits(s), s.is_editing()), (false, vec![0, 0], false), "{what}");
        assert_eq!(s.told(), vec![CANT_CHANGE; told], "{what}");
    };
    is_untouched(&mut s, "at first", 0);
    s.click(words);
    // It's selected, so it can be deleted or turned.
    assert_eq!(s.selected(), [2]);
    is_untouched(&mut s, "click", 1);
    s.click_with(words, SHIFT, 1);
    is_untouched(&mut s, "with Shift", 2);
    s.right_click(words);
    is_untouched(&mut s, "right click", 3);
    s.keys("escape");
    for (n, (key, tool)) in [("t", Tool::AddText), ("h", Tool::Highlight), ("d", Tool::Draw)].into_iter().enumerate() {
        s.keys(key);
        assert_eq!(s.view(|v, _| v.tool()), tool);
        s.drag(words - point(px(40.), px(0.)), words + point(px(40.), px(20.)));
        is_untouched(&mut s, &format!("{tool:?}"), 4 + n);
        s.keys("escape");
    }
    s.drop_files(&[picture("red.png", 40, 40, RED)], words);
    is_untouched(&mut s, "picture", 7);
    // Everything else works as always.
    s.keys("cmd-r");
    assert_eq!((s.project(|p, _| p.document().pages[1].turns), is_read(&mut s)), (1, false));
    let middle = s.pages().center();
    s.scroll(middle, 0., 900., NONE);
    s.click_after("14");
    s.type_text("B");
    assert_eq!((s.lines(0), s.lines(1)), (vec!["Gate 14B".to_owned()], vec!["Seat 7A".to_owned()]));
}

/// A click there still means that page, and nothing that was going on before.
#[test]
fn a_click_on_a_page_that_was_given_up() {
    let mut s = with_given_up();
    let middle = s.pages().center();
    s.scroll(middle, 0., 900., NONE);
    // Some of it is in sight below the first page.
    let there = s.page(1).origin + point(px(320.), px(50.));
    let edit_the_first = |s: &mut Screen| {
        s.click_after("14");
        assert_eq!((s.is_editing(), s.selected()), (true, vec![1]));
    };
    edit_the_first(&mut s);
    s.click(there);
    assert_eq!((s.is_editing(), s.selected()), (false, vec![2]));
    edit_the_first(&mut s);
    s.right_click(there);
    assert!(!s.is_editing());
    // The menu doesn't offer to add text, also not where it did before.
    let beside = point(there.x, s.page(0).bottom() - px(20.));
    s.right_click(beside);
    s.wait(0.5);
    s.keys("escape");
    s.wait(0.5);
    let before = s.shot("no-menu-before");
    s.right_click(there);
    s.wait(0.5);
    assert!(s.shot("no-menu") == before, "there's a menu");
    // Backspace only deletes pages while the list has the keyboard.
    let small = s.thumbnail(1).center();
    s.click(small);
    s.click(there);
    s.keys("backspace");
    assert_eq!(s.project(|p, _| p.document().pages.len()), 2);
}

/// Even when you've been editing its text before.
#[test]
fn a_page_can_be_given_up_later() {
    let mut s = with_unread(&at(50., 200., "Seat 7A"));
    s.settle();
    let (words, id) = (s.find(1, "Seat 7A").center(), s.page_id(1));
    s.click(words);
    assert!(is_read(&mut s) && s.is_editing());
    s.change(|p, cx| {
        p.rasters.give_up(id);
        cx.notify();
    });
    s.click(words - point(px(0.), px(100.)));
    s.click(words);
    assert_eq!((s.is_editing(), edits(&mut s)), (false, vec![0, 0]));
    assert_eq!(s.told(), [CANT_CHANGE, CANT_CHANGE]);
}

#[test]
fn a_picture_can_not_be_dragged_there() {
    let mut s = with_given_up();
    let here = point(s.page(0).center().x, s.page(0).bottom() - px(100.));
    s.drop_files(&[picture("red.png", 40, 40, RED)], here);
    let there = s.page(1).center();
    s.drag(here, there);
    assert_eq!((edits(&mut s), s.told()), (vec![1, 0], vec![CANT_CHANGE.to_owned()]));
    // It's at the edge of its own page.
    let (place, page) = (s.place(0, 0), s.page(0));
    assert!(is_near(place.center().y, page.bottom(), 1.), "{place:?} {page:?}");
}

/// The same thing twice in a row is there once.
#[test]
fn notices_do_not_pile_up() {
    let mut s = with_given_up();
    let at = s.page(1).center();
    for _ in 0..4 {
        s.click(at);
    }
    assert_eq!((s.told().len(), s.notices()), (4, 1));
}

/// Only drawing has a limit. How long a page waits for a free processor core doesn't count.
#[test]
fn a_page_can_wait_to_be_drawn() {
    for round in 0..40 {
        let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
        let dice = s.cx.background_executor().rng();
        // Every round has its own order for what goes on at the same time.
        (0..round).for_each(|_| _ = dice.random_bool(0.5));
        let steps = dice.random_range(0..12);
        s.turn();
        for _ in 0..steps {
            s.step();
        }
        s.let_time_pass_meanwhile(11.);
        s.settle();
        let id = s.page_id(0);
        assert!(!s.project(|p, _| p.rasters.has_given_up(id)), "round {round}, {steps} steps");
    }
}
