mod common;

use common::{CMD, NONE, Screen, at, color, file, is_near, page, pdf};
use gpui::*;
use pdf::{PdfBuilder, simple};
use pdf_app::Tool;
use pdf_core::kurbo;
use std::prelude::v1::test;

/// Pages filled with one colour each, so screenshots show which page is where.
fn colored(colors: &[&str]) -> Vec<u8> {
    colors.iter().fold(PdfBuilder::new(), |b, c| b.page(400., 500., &format!("{c} rg 0 0 400 500 re f"))).build()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

#[test]
fn an_empty_window_invites_a_drop() {
    let mut s = Screen::new(&[]);
    s.shot("empty");
    assert_eq!(s.order(), "");
}

#[test]
fn dropping_two_files_shows_all_their_pages() {
    let mut s = Screen::new(&[]);
    let files = [file("out.pdf", &simple("Out", 2)), file("back.pdf", &simple("Back", 2))];
    s.drop_files(&files, point(px(600.), px(400.)));
    assert_eq!(s.order(), "out1 out2 back1 back2");
    s.shot("two-files");
}

#[test]
fn pages_are_painted_where_they_are_laid_out() {
    let mut s = Screen::new(&[file("a.pdf", &colored(&["1 0 0", "0 1 0", "0 0 1"]))]);
    let shot = s.shot("colors");
    assert_eq!(color(&shot, s.page(0).center()), RED);
    for (i, expected) in [RED, GREEN, BLUE].into_iter().enumerate() {
        assert_eq!(color(&shot, s.thumbnail(i).center()), expected, "thumbnail {i}");
    }
    let second = s.page(1).origin.y - s.page(0).origin.y;
    let at = s.page(0).center();
    s.scroll(at, 0., -f32::from(second), Modifiers::default());
    let center = s.page(1).center();
    assert_eq!(color(&s.shot("scrolled"), center), GREEN);
}

#[test]
fn a_later_drop_lands_at_the_end_or_between_two_pages() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 2)), file("b.pdf", &simple("B", 2))]);
    s.drop_files(&[file("c.pdf", &simple("C", 1))], point(px(700.), px(400.)));
    assert_eq!(s.order(), "a1 a2 b1 b2 c1");
    let first = s.thumbnail(0);
    s.drop_files(&[file("d.pdf", &simple("D", 2))], first.center() + point(first.size.width / 2., px(0.)));
    assert_eq!(s.order(), "a1 d1 d2 a2 b1 b2 c1");
}

#[test]
fn zooming_keeps_the_spot_under_the_pointer() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let pointer = s.page(0).origin + point(px(140.), px(260.));
    let spot = |s: &mut Screen| s.view(|v, cx| v.page_at(pointer, cx)).unwrap();
    let (page, before) = spot(&mut s);
    for zoom in [60., 60., -90.] {
        s.scroll(pointer, 0., zoom, CMD);
        let (now, after) = spot(&mut s);
        assert_eq!(now, page);
        assert!(before.distance(after) < 0.5, "{before:?} became {after:?}");
    }
}

/// Eight pages, with the middle of the fifth in the middle of the window.
fn on_the_fifth_page() -> Screen {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 8))]);
    let (middle, fifth) = (s.pages().center(), s.page(4).center());
    s.scroll(middle, 0., f32::from(middle.y - fifth.y) + 60., NONE);
    assert_eq!((s.middle().0, s.selected()), (5, vec![5]));
    s
}

/// Otherwise you'd look at another page than the one that Delete and Rotate are about.
#[test]
fn the_page_you_look_at_stays_when_the_window_changes_its_size() {
    let mut s = on_the_fifth_page();
    let (place, at) = (s.middle().1, s.page(4));
    for (width, height) in [(700., 760.), (1500., 760.), (1500., 460.), (900., 1000.), (1100., 760.)] {
        s.resize(width, height);
        let (page, now) = s.middle();
        assert_eq!((page, s.selected()), (5, vec![5]), "{width} {height}");
        assert!(now.distance(place) < 1., "{width} {height}: {place:?} became {now:?}");
    }
    assert_eq!(s.page(4), at, "it's back where it was");
    // From somewhere else, it stays there.
    s.resize(900., 760.);
    let middle = s.pages().center();
    s.scroll(middle, 0., -150., NONE);
    let place = s.middle();
    s.resize(1200., 760.);
    assert!(s.middle().0 == place.0 && s.middle().1.distance(place.1) < 1.);
}

#[test]
fn a_turned_page_stays_in_sight() {
    let mut s = on_the_fifth_page();
    let place = s.middle().1;
    // Pages are as wide as the window, so it's only about up and down. On a page that lies on its side, that's x.
    let is_there = |s: &mut Screen, page: usize, is_on_its_side: bool| {
        let (now, at) = s.middle();
        assert_eq!(now, page);
        let off = if is_on_its_side { at.x - place.x } else { at.y - place.y };
        assert!(off.abs() < 1.5, "{place:?} became {at:?}");
    };
    // The first turn makes all the others smaller, because this is the widest page then.
    for turns in 1..=4 {
        s.keys("cmd-r");
        is_there(&mut s, 5, turns % 2 == 1);
        assert_eq!(s.selected(), [5]);
    }
    s.turn();
    s.settle();
    is_there(&mut s, 5, false);
    // The same when it moves within the document.
    let fifth = s.page_id(4);
    s.change(|p, cx| p.move_to(&[fifth], 1, cx));
    s.settle();
    is_there(&mut s, 2, false);
}

#[test]
fn the_start_of_the_document_stays_in_sight() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let top = s.page(0).top();
    for (width, height) in [(1500., 760.), (700., 760.), (1100., 500.), (1100., 760.)] {
        s.resize(width, height);
        assert_eq!(s.page(0).top(), top, "{width} {height}");
    }
    // But only if you see it. In both directions, when it's zoomed in.
    s.keys("cmd-= cmd-= cmd-=");
    let middle = s.pages().center();
    s.scroll(middle, -90., -250., NONE);
    let (page, place) = s.middle();
    for (width, height) in [(900., 760.), (1300., 600.), (1100., 760.)] {
        s.resize(width, height);
        let (now, at) = s.middle();
        assert!((now, page) == (1, 1) && at.distance(place) < 1., "{width} {height}: {place:?} became {at:?}");
    }
}

/// Slides that lie on their side, `width` by `height`.
fn slides(count: usize, width: f64, height: f64) -> std::path::PathBuf {
    let b = (0..count).fold(PdfBuilder::new(), |b, _| b.page(width, height, ""));
    file("slides.pdf", &b.build())
}

/// Two flat ones and more fit into the window, so the one in the middle isn't the first one, even at the start.
#[test]
fn flat_pages_at_the_start_stay_in_the_middle() {
    let mut s = Screen::new(&[slides(6, 800., 200.)]);
    let second = s.page(1).center();
    s.click(second);
    assert_eq!((s.middle().0, s.selected()), (2, vec![2]));
    s.resize(2000., 760.);
    assert_eq!((s.middle().0, s.selected()), (2, vec![2]));
}

#[test]
fn undoing_a_turn_puts_everything_back() {
    let mut s = Screen::new(&[slides(8, 792., 612.)]);
    let (middle, fifth) = (s.pages().center(), s.page(4).center());
    s.scroll(middle, 0., f32::from(middle.y - fifth.y), NONE);
    let place = s.page(4);
    assert!(s.pages().contains(&place.origin) && s.pages().contains(&place.bottom_right()), "all of it is in sight");
    let is_there = |s: &mut Screen| {
        let now = s.page(4);
        assert!(now.size == place.size && is_near(now.top(), place.top(), 1.), "{place:?} became {now:?}");
    };
    s.keys("cmd-r");
    assert_ne!(s.page(4).size, place.size);
    s.keys("cmd-z");
    is_there(&mut s);
    // The next one takes the place of one that's gone, and counts from then on.
    let at = s.thumbnail(4).center();
    s.click(at);
    s.keys("backspace");
    assert_eq!(s.project(|p, _| p.document().pages.len()), 7);
    is_there(&mut s);
    s.resize(800., 760.);
    assert_eq!((s.middle().0, s.selected()), (5, vec![5]));
}

#[test]
fn positions_are_right_on_a_rotated_page() {
    let rotated = PdfBuilder::new().page_with(400., 500., "0 0 1 rg 90 390 20 20 re f", |_, page| {
        page.set("CropBox", vec![50.into(), 60.into(), 350.into(), 460.into()]);
        page.set("Rotate", 90);
    });
    let mut s = Screen::new(&[file("a.pdf", &rotated.build())]);
    let (id, bounds) = (s.page_id(0), s.page(0));
    let mark = s.view(|v, cx| v.position_of(id, kurbo::Point::new(100., 400.), cx)).unwrap();
    assert!(bounds.contains(&mark));
    assert_eq!(color(&s.shot("rotated"), mark), BLUE);
    let (_, back) = s.view(|v, cx| v.page_at(mark, cx)).unwrap();
    assert!(back.distance(kurbo::Point::new(100., 400.)) < 0.5, "{back:?}");
    let outside = bounds.origin - point(px(5.), px(5.));
    assert!(s.view(|v, cx| v.page_at(outside, cx)).is_none());
}

#[test]
fn a_page_stays_visible_while_a_sharper_picture_is_drawn() {
    let mut s = Screen::new(&[file("a.pdf", &colored(&["1 0 0"]))]);
    let at = s.page(0).center();
    // One step of zooming, and a picture taken before anything had time to finish.
    let zoom = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(40.))),
        modifiers: CMD,
        ..Default::default()
    };
    s.cx.update_window(s.window, |_, window, cx| window.dispatch_event(zoom.to_platform_input(), cx)).unwrap();
    let shot = s.cx.capture_screenshot(s.window).unwrap();
    assert_eq!(color(&shot, at), RED);
}

#[test]
fn a_drop_works_right_after_a_key_was_pressed() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    s.keys("escape");
    s.drop_files(&[file("b.pdf", &simple("B", 1))], point(px(700.), px(400.)));
    assert_eq!(s.order(), "a1 b1");
    s.keys("escape");
    let first = s.thumbnail(0);
    s.drop_files(&[file("c.pdf", &simple("C", 1))], first.center() - point(first.size.width / 2., px(0.)));
    assert_eq!(s.order(), "c1 a1 b1");
}

#[test]
fn a_file_that_is_not_a_pdf_is_refused_by_name() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    s.drop_files(&[file("notes.txt", b"hello"), file("b.pdf", &simple("B", 1))], point(px(700.), px(400.)));
    assert_eq!(s.order(), "a1 b1", "the good file still opens");
    s.shot("refused");
}

#[test]
fn file_names_stay_visible_above_a_long_list() {
    let mut short = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let mut long = Screen::new(&[file("a.pdf", &simple("A", 9))]);
    assert_eq!(short.thumbnail(0).origin, long.thumbnail(0).origin);
}

#[test]
fn the_file_name_keeps_clear_of_the_window_buttons() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let shot = s.shot("title");
    let empty = color(&shot, point(px(85.), px(4.)));
    let is_empty = |x: usize| (10..42).all(|y| color(&shot, point(px(x as f32), px(y as f32))) == empty);
    // macOS draws its three buttons there, up to 79 points from the left.
    assert_eq!((0..200).find(|&x| !is_empty(x)).map(|x| x / 5 * 5), Some(90));
}

/// The title, the name of the file and the space between the buttons aren't anything to type into.
#[test]
fn a_click_on_the_title_does_not_take_the_keyboard() {
    let mut s = Screen::new(&[page(&at(50., 200., "Gate 14"))]);
    let places = [(100., 20.), (100., 38.), (500., 4.), (1000., 4.)].map(|(x, y)| point(px(x), px(y)));
    s.click_after("14");
    for place in places {
        s.click(place);
        // Without a caret, this picks a tool.
        s.type_text("t");
        s.right_click(place);
        s.type_text("d");
    }
    assert_eq!((s.lines(0), s.view(|v, _| v.tool())), (vec!["Gate 14tdtdtdtd".to_owned()], Tool::EditText));
    // It stays in the list of pages, too.
    s.keys("cmd-shift-z cmd-z");
    s.drop_files(&[file("b.pdf", &simple("B", 1))], point(px(700.), px(400.)));
    let small = s.thumbnail(1).center();
    s.click(small);
    s.click(places[0]);
    s.keys("backspace");
    assert_eq!(s.project(|p, _| p.document().pages.len()), 1);
}

/// Test windows can't be moved and say so.
#[test]
#[should_panic(expected = "not implemented")]
fn the_title_still_moves_the_window() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let title = point(px(500.), px(4.));
    s.press(title, NONE, 1);
    s.move_to(title + point(px(9.), px(5.)), Some(MouseButton::Left));
}

/// A second window would show the file without your changes.
#[test]
fn opening_a_file_again_shows_its_window() {
    let ticket = file("ticket.pdf", &simple("ticket", 2));
    let mut s = Screen::new(std::slice::from_ref(&ticket));
    let first = s.here();
    s.keys("cmd-r");
    let other = s.open_window(file("other.pdf", &simple("other", 1)));
    let link = ticket.with_file_name("link.pdf");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&ticket, &link).unwrap();
    for path in [&ticket, &link] {
        s.activate(&other);
        assert_eq!(s.windows(), (2, Some(other.0)));
        s.open_file(path.clone());
        assert_eq!(s.windows(), (2, Some(first.0)), "{path:?}");
    }
    // An empty window isn't needed for it.
    let empty = s.open_window(file("empty.pdf", b"not a PDF"));
    s.answer("OK");
    s.open_file(ticket.clone());
    assert_eq!(s.windows(), (3, Some(first.0)));
    // Saved elsewhere, it's that file, and no longer the first one.
    let saved = ticket.with_file_name("saved.pdf");
    s.go_to(&first);
    s.save_to(Some(saved.clone()));
    s.keys("cmd-s");
    s.activate(&other);
    s.open_file(saved.clone());
    assert_eq!(s.windows(), (3, Some(first.0)));
    s.open_file(ticket.clone());
    s.go_to(&empty);
    assert_eq!((s.order().as_str(), s.windows()), ("ticket1 ticket2", (3, Some(empty.0))));
}

#[test]
fn a_file_that_has_changed_is_opened_again() {
    let ticket = file("ticket.pdf", &simple("ticket", 2));
    let mut s = Screen::new(std::slice::from_ref(&ticket));
    let first = s.here();
    file("ticket.pdf", &simple("ticket", 3));
    s.open_window(ticket.clone());
    assert_eq!(s.order(), "ticket1 ticket2 ticket3");
    // The same after it was saved.
    s.go_to(&first);
    let saved = ticket.with_file_name("saved.pdf");
    s.save_to(Some(saved.clone()));
    s.keys("cmd-shift-s");
    file("saved.pdf", &simple("saved", 1));
    s.open_window(saved.clone());
    assert_eq!(s.order(), "saved1");
}

/// The document that's there then has nothing of the file any more.
#[test]
fn a_file_whose_pages_were_removed_is_opened_again() {
    let ticket = file("ticket.pdf", &simple("ticket", 1));
    let mut s = Screen::new(std::slice::from_ref(&ticket));
    s.keys("cmd-r");
    s.save_to(Some(ticket.clone()));
    s.keys("cmd-shift-s");
    let page = s.thumbnail(0).center();
    s.click(page);
    s.keys("backspace");
    assert_eq!(s.order(), "");
    s.open_window(ticket);
    assert_eq!(s.order(), "ticket1");
}

#[test]
fn the_tools_stay_where_they_are() {
    let mut s = Screen::new(&[file("Tickets from Paris to Lisbon.pdf", &simple("A", 2))]);
    // Without the zoom on the right, which changes when a page is turned.
    let tools = |shot: &image::RgbaImage| image::imageops::crop_imm(shot, 590, 0, 700, 102).to_image();
    let before = tools(&s.shot("name"));
    s.keys("cmd-r");
    assert!(!s.project(|p, _| p.is_saved()));
    assert!(tools(&s.shot("name-edited")) == before, "saying that it's edited moves them");
}

#[test]
fn you_can_see_which_tool_is_picked() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    for dark in [false, true] {
        if dark {
            s.dark();
        }
        let shot = s.shot(if dark { "dark" } else { "light" });
        let grey = |x: f32| color(&shot, point(px(x), px(26.))).into_iter().map(i32::from).sum::<i32>() / 3;
        let (bar, picked) = (grey(225.), grey(236.));
        assert!((bar - picked).abs() >= 20, "dark: {dark}, {bar} and {picked}");
    }
}

#[test]
fn the_main_button_has_the_accent_color() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let [r, g, b] = color(&s.shot("accent"), point(px(1024.), px(17.)));
    assert!(b > 180 && r < 90 && g < 160, "{:?}", [r, g, b]);
}
