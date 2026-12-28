//! Pictures on pages: putting them there, moving them, changing their size and deleting them.

mod common;

use common::{
    pdf::{PdfBuilder, simple},
    *,
};
use gpui::*;
use pdf_app::Tool;
use pdf_core::What;
use std::prelude::v1::test;

const WHITE: [u8; 3] = [255; 3];

/// Puts a picture of two pixels for each point on the page, and lets go of it.
fn with_picture(width: u32, height: u32) -> (Screen, Bounds<Pixels>) {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.drop_files(&[picture("red.png", width, height, RED)], middle);
    s.keys("escape");
    let place = s.place(0, 0);
    (s, place)
}

fn by(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn is_same(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    is_near(a.left(), b.left(), 0.6)
        && is_near(a.top(), b.top(), 0.6)
        && is_near(a.right(), b.right(), 0.6)
        && is_near(a.bottom(), b.bottom(), 0.6)
}

/// How many screen pixels are red.
fn red_pixels(shot: &image::RgbaImage) -> usize {
    shot.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60).count()
}

// Putting them there

#[test]
fn image_lands_where_dropped() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    let spot = s.page(0).center() + by(80., -40.);
    s.drop_files(&[picture("red.png", 120, 80, RED)], spot);
    let place = s.place(0, 0);
    assert!(is_near(place.center().x, spot.x, 1.) && is_near(place.center().y, spot.y, 1.), "{place:?} {spot:?}");
    // Two pixels for each point, like a screenshot. The page is shown at 1.6 times its size.
    assert!(is_near(place.size.width, px(96.), 0.6) && is_near(place.size.height, px(64.), 0.6), "{place:?}");
    let shot = s.shot("picture");
    assert_eq!(color(&shot, spot), RED);
    assert_eq!(color(&shot, place.origin - by(6., 6.)), WHITE);
    assert_eq!(s.order(), "page1", "it's not a page of its own");
    // It can be moved right away.
    assert!(s.is_holding());
    // The file that's saved looks the same.
    let saved = s.saved_picture(0, 1.6);
    let on_page = spot - s.page(0).origin;
    assert_eq!(saved.get_pixel(f32::from(on_page.x) as u32, f32::from(on_page.y) as u32).0[..3], RED);
    assert_eq!(s.lines(0), ["Boarding pass"]);
}

#[test]
fn a_photo_takes_at_most_half_the_page() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.drop_files(&[picture("tall.jpg", 1200, 1600, RED)], middle);
    let (place, page) = (s.place(0, 0), s.page(0));
    assert!(is_near(place.size.height, page.size.height * 0.5, 1.), "{place:?}");
    assert!(is_near(place.size.width, page.size.height * 0.375, 1.), "{place:?}");
    s.drop_files(&[picture("wide.jpg", 1600, 400, RED)], middle);
    let place = s.place(0, 1);
    assert!(is_near(place.size.width, page.size.width * 0.5, 1.), "{place:?}");
    assert!(is_near(place.size.height, page.size.width * 0.125, 1.), "{place:?}");
}

#[test]
fn several_pictures_do_not_hide_each_other() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    let files = [picture("a.png", 120, 80, RED), picture("b.png", 120, 80, BLUE)];
    s.drop_files(&files, middle);
    let (a, b) = (s.place(0, 0), s.place(0, 1));
    assert!(b.left() - a.left() >= px(10.) && b.top() - a.top() >= px(10.), "{a:?} {b:?}");
    // One step takes both away.
    s.keys("cmd-z");
    assert_eq!(s.items(0).len(), 0);
}

#[test]
fn the_image_button_puts_it_where_you_look() {
    let b = PdfBuilder::new().page(400., 500., "").page(400., 500., "").page(400., 500., "");
    let mut s = Screen::new(&[file("three.pdf", &b.build())]);
    s.choose_files(vec![picture("red.png", 120, 80, RED)]);
    let to = s.page(1).center() - s.pages().center();
    s.scroll(s.pages().center(), 0., -f32::from(to.y) - 30., NONE);
    s.click(tool("image"));
    let (place, middle) = (s.place(1, 0), s.pages().center());
    assert!(is_near(place.center().x, middle.x, 1.) && is_near(place.center().y, middle.y, 1.), "{place:?}");
    assert!(s.is_holding());
}

#[test]
fn a_picture_fits_what_you_see_when_zoomed_in() {
    let mut s = Screen::new(&[page("")]);
    (0..8).for_each(|_| s.keys("cmd-="));
    s.choose_files(vec![picture("large.png", 1600, 1200, RED)]);
    s.click(tool("image"));
    let (place, pages) = (s.place(0, 0), s.pages());
    assert!(place.left() > pages.left() && place.right() < pages.right(), "{place:?}");
    assert!(place.top() > pages.top() && place.bottom() < pages.bottom(), "{place:?}");
}

#[test]
fn a_drop_beside_the_page_goes_to_its_edge() {
    let mut s = Screen::new(&[page("")]);
    let beside = point(s.page(0).right() + px(30.), s.page(0).center().y);
    s.drop_files(&[picture("red.png", 120, 80, RED)], beside);
    let (place, page) = (s.place(0, 0), s.page(0));
    assert!(is_near(place.center().x, page.right(), 1.), "{place:?}");
}

#[test]
fn a_drop_on_the_tools_goes_to_the_middle() {
    let mut s = Screen::new(&[page("")]);
    let tools = point(s.page(0).left() + px(20.), px(22.));
    s.drop_files(&[picture("red.png", 120, 80, RED)], tools);
    let (place, page) = (s.place(0, 0), s.page(0));
    assert!(is_near(place.center().x, page.center().x, 1.), "{place:?}");
    assert!(is_near(place.center().y, page.center().y, 1.), "{place:?}");
}

#[test]
fn pdfs_and_pictures_together() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.drop_files(&[picture("red.png", 120, 80, RED), file("b.pdf", &simple("B", 1))], middle);
    assert_eq!(s.order(), "page1 b1");
    assert_eq!((s.items(0).len(), s.items(1).len()), (1, 0));
}

#[test]
fn a_picture_needs_a_page() {
    let mut s = Screen::new(&[]);
    s.drop_files(&[picture("red.png", 120, 80, RED)], point(px(600.), px(400.)));
    assert_eq!(s.order(), "");
    let said = s.question().unwrap();
    assert!(said.contains("“red.png”") && said.contains("picture"), "{said}");
    s.answer("OK");
    // The page list takes pages only.
    let mut s = Screen::new(&[page("")]);
    let list = s.thumbnail(0).center();
    s.drop_files(&[picture("red.png", 120, 80, RED)], list);
    assert_eq!((s.order(), s.items(0).len()), ("page1".into(), 0));
    assert!(s.question().unwrap().contains("drop it on a page"));
}

#[test]
fn other_files_are_refused_by_name() {
    let mut s = Screen::new(&[page("")]);
    s.choose_files(vec![file("notes.txt", b"hello"), picture("red.png", 120, 80, RED)]);
    s.click(tool("image"));
    assert_eq!(s.items(0).len(), 1, "the good one is there");
    let said = s.question().unwrap();
    assert!(said.contains("“notes.txt”") && said.contains("PNG or JPEG"), "{said}");
    s.answer("OK");
    let middle = s.page(0).center();
    s.drop_files(&[file("broken.png", b"\x89PNG\r\n\x1a\nhello")], middle);
    let said = s.question().unwrap();
    assert!(said.contains("“broken.png”") && said.contains("damaged"), "{said}");
}

/// Such as photos from a phone.
#[test]
fn other_kinds_of_pictures_say_what_to_do() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.drop_files(&[file("photo.heic", b"\0\0\0\x24ftypheic\0\0\0\0mif1")], middle);
    let said = s.question().unwrap();
    assert!(said.contains("“photo.heic”") && said.contains("PNG or JPEG") && said.contains("Preview"), "{said}");
    s.answer("OK");
    // The same from the toolbar.
    s.choose_files(vec![file("photo.heic", b"\0\0\0\x24ftypheic\0\0\0\0mif1")]);
    s.click(tool("image"));
    assert_eq!(s.question().unwrap(), said);
}

#[test]
fn transparent_png() {
    let mut s = Screen::new(&[page("0 0 1 rg 0 0 400 300 re f")]);
    let clear = image::RgbaImage::from_fn(120, 80, |x, _| [255, 0, 0, if x < 60 { 0 } else { 128 }].into());
    let middle = s.page(0).center();
    s.drop_files(&[png("clear.png", clear)], middle);
    let shot = s.shot("transparent");
    assert_eq!(color(&shot, middle - by(20., 0.)), BLUE);
    let [r, _, b] = color(&shot, middle + by(20., 0.));
    assert!(r.abs_diff(128) < 4 && b.abs_diff(127) < 4, "{r} {b}");
    // It looks the same while it moves.
    s.press(middle, NONE, 1);
    s.move_to(middle + by(100., 0.), Some(MouseButton::Left));
    let shot = s.shot("transparent-moving");
    assert_eq!(color(&shot, middle + by(80., 0.)), BLUE);
    let [r, _, b] = color(&shot, middle + by(120., 0.));
    assert!(r.abs_diff(128) < 4 && b.abs_diff(127) < 4, "{r} {b}");
    assert_eq!(color(&shot, middle + by(20., 0.)), BLUE, "the old place is empty");
}

// Moving

#[test]
fn drag_moves_it() {
    let (mut s, before) = with_picture(120, 80);
    let from = before.center() + by(20., 10.);
    s.drag(from, from + by(-120., 70.));
    let now = s.place(0, 0);
    assert!(is_same(now, before + by(-120., 70.)), "{before:?} {now:?}");
    let shot = s.shot("moved");
    assert_eq!((color(&shot, now.center()), color(&shot, from)), (RED, WHITE));
    // The whole drag is one step.
    s.keys("cmd-z");
    assert!(is_same(s.place(0, 0), before));
    assert_eq!(color(&s.shot("moved"), before.center()), RED);
    s.keys("cmd-shift-z");
    assert!(is_same(s.place(0, 0), now));
}

#[test]
fn a_click_moves_nothing() {
    let (mut s, before) = with_picture(120, 80);
    let is_new = |s: &mut Screen| s.project(|p, _| p.document().pages[0].edits()[0].clone());
    let was = is_new(&mut s);
    s.press(before.center(), NONE, 1);
    // A hand is never quite still.
    s.move_to(before.center() + by(1., 1.), Some(MouseButton::Left));
    s.release(before.center() + by(1., 1.), NONE, 1);
    assert!(std::sync::Arc::ptr_eq(&was, &is_new(&mut s)));
    assert!(s.is_holding());
}

#[test]
fn it_never_vanishes_while_it_moves() {
    let (mut s, before) = with_picture(120, 80);
    let area = red_pixels(&s.shot("still"));
    assert!(area > 20_000, "{area}");
    // What's on screen before anything was drawn again, and after that.
    let check = |s: &mut Screen, what: &str| {
        for shot in [s.cx.capture_screenshot(s.window).unwrap(), s.shot("moving")] {
            // The outline covers some of it.
            let now = red_pixels(&shot);
            assert!(now > area * 9 / 10 && now <= area + 400, "{what}: {now} instead of {area}");
        }
    };
    let mut at = before.center();
    let send = |s: &mut Screen, event: PlatformInput| {
        s.cx.update_window(s.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    };
    for round in 0..3 {
        s.move_to(at, None);
        let (button, modifiers) = (MouseButton::Left, NONE);
        let press = MouseDownEvent { button, position: at, modifiers, click_count: 1, first_mouse: false };
        send(&mut s, press.to_platform_input());
        check(&mut s, "press");
        for _ in 0..3 {
            at += by(-30., 20.);
            let step = MouseMoveEvent { position: at, pressed_button: Some(button), modifiers };
            send(&mut s, step.to_platform_input());
            check(&mut s, &format!("step {round}"));
        }
        let release = MouseUpEvent { button, position: at, modifiers, click_count: 1 };
        send(&mut s, release.to_platform_input());
        // The next round starts before the page was drawn again.
        if round != 1 {
            check(&mut s, "release");
        }
    }
    assert!(is_same(s.place(0, 0), before + by(-270., 180.)));
}

#[test]
fn it_can_go_to_another_page() {
    let b = PdfBuilder::new().page(400., 300., "").page(400., 300., "");
    let mut s = Screen::new(&[file("two.pdf", &b.build())]);
    (0..3).for_each(|_| s.keys("cmd--"));
    let (first, second) = (s.page(0), s.page(1));
    s.drop_files(&[picture("red.png", 120, 80, RED)], first.center());

    let size = s.place(0, 0).size;
    let to = second.center() + by(20., 10.);
    s.drag(first.center(), to);
    assert_eq!((s.items(0).len(), s.items(1).len()), (0, 1));
    let now = s.place(1, 0);
    assert!(is_same(now, Bounds::centered_at(to, size)), "{now:?}");
    let shot = s.shot("second-page");
    assert_eq!((color(&shot, to), color(&shot, first.center())), (RED, WHITE));
    // It's still held, and can go back.
    s.drag(to, first.center());
    assert_eq!((s.items(0).len(), s.items(1).len()), (1, 0));
    s.keys("cmd-z");
    assert_eq!((s.items(0).len(), s.items(1).len()), (0, 1), "one step for each drag");
}

#[test]
fn a_corner_stays_on_its_page() {
    let b = PdfBuilder::new().page(400., 300., "").page(400., 300., "");
    let mut s = Screen::new(&[file("two.pdf", &b.build())]);
    (0..3).for_each(|_| s.keys("cmd--"));
    let (first, second) = (s.page(0), s.page(1));
    s.drop_files(&[picture("red.png", 120, 80, RED)], first.center());
    let before = s.place(0, 0);
    s.drag(before.bottom_right(), second.center());
    assert_eq!((s.items(0).len(), s.items(1).len()), (1, 0));
    let now = s.place(0, 0);
    assert!(is_near(now.left(), before.left(), 0.5) && now.size.width > before.size.width * 1.5, "{now:?}");
}

#[test]
fn released_outside_of_the_window() {
    let (mut s, before) = with_picture(120, 80);
    s.press(before.center(), NONE, 1);
    s.move_to(before.center() + by(40., 0.), Some(MouseButton::Left));
    assert!(is_same(s.place(0, 0), before), "it's not there yet");
    // Nobody saw the release, but no button is pressed any more.
    s.move_to(before.center() + by(90., 0.), None);
    assert!(is_same(s.place(0, 0), before + by(40., 0.)), "{:?}", s.place(0, 0));
    s.move_to(before.center() + by(140., 0.), None);
    assert!(is_same(s.place(0, 0), before + by(40., 0.)));
}

#[test]
fn something_small_can_be_moved() {
    let (mut s, before) = with_picture(16, 12);
    s.click(before.center());
    s.drag(before.center(), before.center() + by(60., 40.));
    let now = s.place(0, 0);
    assert!(is_same(now, before + by(60., 40.)), "{before:?} {now:?}");
    s.drag(now.bottom_right(), now.bottom_right() + by(40., 30.));
    assert!(s.place(0, 0).size.width > before.size.width + px(35.), "its corners can be dragged, too");
}

#[test]
fn it_stays_within_reach() {
    let (mut s, before) = with_picture(120, 80);
    s.drag(before.center(), before.center() + by(-420., -300.));
    let (now, page) = (s.place(0, 0), s.page(0));
    assert!(is_near(now.center().x, page.left(), 1.) && is_near(now.center().y, page.top(), 1.), "{now:?} {page:?}");
    s.keys("escape");
    s.click(now.center() + by(10., 10.));
    assert!(s.is_holding(), "it can be picked up again");
}

// Its size

#[test]
fn resize_keeps_shape() {
    let (mut s, before) = with_picture(120, 80);
    s.click(before.center());
    s.shot("held");
    let corner = before.bottom_right();
    s.drag(corner, corner + by(96., 20.));
    let now = s.place(0, 0);
    let ratio = f32::from(now.size.width) / f32::from(now.size.height);
    assert!((ratio - 1.5).abs() < 0.01, "{ratio}");
    assert!(is_near(now.left(), before.left(), 0.1) && is_near(now.top(), before.top(), 0.1), "{now:?}");
    assert!(now.size.width > before.size.width + px(50.), "{now:?}");
    let shot = s.shot("resized");
    assert_eq!(color(&shot, now.bottom_right() - by(12., 12.)), RED);
    s.keys("cmd-z");
    assert!(is_same(s.place(0, 0), before));
}

#[test]
fn every_corner_can_be_dragged() {
    for turned in [false, true] {
        let (mut s, _) = with_picture(120, 80);
        if turned {
            // The page is turned with the picture on it.
            s.act(pdf_app::RotateRight);
        }
        for (right, bottom) in [(true, true), (false, true), (true, false), (false, false)] {
            let before = s.place(0, 0);
            s.click(before.center());
            let corner = |b: Bounds<Pixels>, right: bool, bottom: bool| {
                point(if right { b.right() } else { b.left() }, if bottom { b.bottom() } else { b.top() })
            };
            let side = if turned { by(20., 30.) } else { by(30., 20.) };
            let way = point(if right { side.x } else { -side.x }, if bottom { side.y } else { -side.y });
            let from = corner(before, right, bottom);
            s.drag(from, from + way);
            let now = s.place(0, 0);
            let (held, moved) = (corner(now, !right, !bottom), corner(now, right, bottom));
            let fixed = corner(before, !right, !bottom);
            assert!(is_near(held.x, fixed.x, 0.5) && is_near(held.y, fixed.y, 0.5), "{right} {bottom}: {now:?}");
            assert!(is_near(moved.x, (from + way).x, 1.) && is_near(moved.y, (from + way).y, 1.), "{now:?}");
        }
    }
}

// Picking it up, letting go, deleting

#[test]
fn delete_and_undo() {
    for key in ["backspace", "delete"] {
        let (mut s, place) = with_picture(120, 80);
        s.click(place.center());
        s.keys(key);
        assert_eq!(s.items(0).len(), 0);
        assert!(!s.is_holding());
        assert_eq!(color(&s.shot("deleted"), place.center()), WHITE);
        s.keys("cmd-z");
        assert!(is_same(s.place(0, 0), place));
        assert_eq!(color(&s.shot("deleted"), place.center()), RED);
        assert_eq!(s.order(), "page1", "the page itself stays");
    }
}

#[test]
fn letting_go() {
    let (mut s, place) = with_picture(120, 80);
    assert!(!s.is_holding(), "Escape");
    s.click(place.center());
    assert!(s.is_holding());
    s.click(place.origin - by(40., 40.));
    assert!(!s.is_holding(), "a click beside it");
    s.keys("backspace");
    assert_eq!(s.items(0).len(), 1, "nothing is picked up, so nothing is deleted");
    // Another tool, or another page in the list.
    s.click(place.center());
    s.keys("t");
    assert!(!s.is_holding());
    assert_eq!(s.view(|v, _| v.tool()), Tool::AddText);
    // A new picture can be moved right away, so that tool is put away.
    s.drop_files(&[picture("blue.png", 120, 80, BLUE)], place.center());
    assert!(s.is_holding());
    assert_eq!(s.view(|v, _| v.tool()), Tool::EditText);
}

#[test]
fn undo_moves_what_is_held() {
    let (mut s, before) = with_picture(120, 80);
    s.drag(before.center(), before.center() + by(60., 0.));
    s.keys("cmd-z");
    let outline = s.view(|v, _| v.held().cloned());
    assert_eq!(outline.as_ref(), s.items(0).first(), "the outline is where the picture is");
    // It wasn't there before.
    s.keys("cmd-z");
    assert_eq!(s.items(0).len(), 0);
    assert!(!s.is_holding());
    s.keys("cmd-shift-z cmd-shift-z");
    assert!(is_same(s.place(0, 0), before + by(60., 0.)));
}

#[test]
fn deleting_the_page_lets_go() {
    let (mut s, place) = with_picture(120, 80);
    s.click(place.center());
    s.act(pdf_app::DeletePages);
    assert_eq!(s.order(), "");
    s.keys("cmd-z");
    assert!(is_same(s.place(0, 0), place));
}

#[test]
fn the_topmost_one_is_picked_up() {
    let (mut s, place) = with_picture(120, 80);
    s.drop_files(&[picture("blue.png", 120, 80, BLUE)], place.center() + by(40., 0.));

    s.keys("escape");
    s.click(place.center() + by(20., 0.));
    s.keys("backspace");
    assert_eq!(color(&s.shot("topmost"), place.center() + by(20., 0.)), RED);
    s.click(place.center() + by(20., 0.));
    s.keys("backspace");
    assert_eq!(s.items(0).len(), 0);
}

#[test]
fn right_click_offers_delete() {
    let (mut s, place) = with_picture(120, 80);
    s.right_click(place.center());
    assert!(s.is_holding());
    s.wait(0.5);
    s.shot("picture-menu");
    s.keys("down enter");
    assert_eq!(s.items(0).len(), 0);
}

#[test]
fn the_pointer_shows_what_can_be_done() {
    let (mut s, place) = with_picture(120, 80);
    let cursor = |s: &mut Screen, at| {
        s.move_to(at, None);
        s.view(|v, _| v.cursor())
    };
    assert_eq!(cursor(&mut s, place.center()), Some(CursorStyle::OpenHand));
    assert_eq!(cursor(&mut s, place.bottom_right()), Some(CursorStyle::OpenHand), "no handles yet");
    assert_eq!(cursor(&mut s, place.origin - by(30., 30.)), None);
    s.click(place.center());
    assert_eq!(cursor(&mut s, place.bottom_right()), Some(CursorStyle::ResizeUpLeftDownRight));
    assert_eq!(cursor(&mut s, place.origin), Some(CursorStyle::ResizeUpLeftDownRight));
    assert_eq!(cursor(&mut s, place.top_right()), Some(CursorStyle::ResizeUpRightDownLeft));
    s.press(place.center(), NONE, 1);
    s.move_to(place.center() + by(20., 0.), Some(MouseButton::Left));
    assert_eq!(s.view(|v, _| v.cursor()), Some(CursorStyle::ClosedHand));
}

// Together with text

#[test]
fn text_on_a_picture() {
    let mut s = Screen::new(&[page(&at(50., 150., "Below and partly behind the picture"))]);
    let (below, covered) = (s.find(0, "Below"), s.find(0, "the picture").center());
    let middle = s.page(0).center();
    s.drop_files(&[picture("red.png", 300, 200, RED)], middle);
    s.keys("escape");
    // The picture is on top of what was there.

    s.click(covered);
    assert!(s.is_holding() && !s.is_editing());
    s.click(below.center());
    assert!(s.is_editing() && !s.is_holding());
    s.keys("escape escape");
    // Text that's added later is on top of the picture.
    let place = s.place(0, 0);
    s.add_text(0, place.center());
    s.type_text("Paid");
    s.keys("escape escape");
    let paid = s.find(0, "Paid").center();
    s.click(paid);
    assert!(s.is_editing() && !s.is_holding());
    s.click(place.center() + by(0., 40.));
    assert!(s.is_holding() && !s.is_editing());
}

#[test]
fn a_page_with_only_a_picture_still_explains_itself() {
    let scan = PdfBuilder::new().page(400., 300., "q 400 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID z EI Q");
    let mut s = Screen::new(&[file("scan.pdf", &scan.build())]);
    let middle = s.page(0).center();
    s.drop_files(&[picture("red.png", 120, 80, RED)], middle);
    s.click(middle + by(150., 100.));
    assert_eq!(s.told().len(), 1, "{:?}", s.told());
    assert!(s.told()[0].contains("is a picture"));
}

#[test]
fn a_picture_on_a_turned_page() {
    let mut s = Screen::new(&[page("")]);
    s.act(pdf_app::RotateRight);
    let spot = s.page(0).center() + by(40., 30.);
    let half = image::RgbaImage::from_fn(120, 80, |x, _| {
        let [r, g, b] = if x < 60 { RED } else { BLUE };
        [r, g, b, 255].into()
    });
    s.drop_files(&[png("half.png", half)], spot);
    let place = s.place(0, 0);
    assert!(place.size.width > place.size.height, "{place:?}");
    let shot = s.shot("turned");
    assert_eq!((color(&shot, spot - by(20., 0.)), color(&shot, spot + by(20., 0.))), (RED, BLUE));
    s.drag(spot, spot + by(-50., 60.));
    assert!(is_same(s.place(0, 0), place + by(-50., 60.)), "{:?}", s.place(0, 0));
    let shot = s.shot("turned");
    assert_eq!((color(&shot, spot + by(-70., 60.)), color(&shot, spot + by(-30., 60.))), (RED, BLUE));
}

#[test]
fn what_is_put_on_a_page_is_a_picture() {
    let (mut s, _) = with_picture(120, 80);
    assert!(matches!(&s.items(0)[0].what, What::Picture(p) if (p.width, p.height) == (120, 80)));
}
