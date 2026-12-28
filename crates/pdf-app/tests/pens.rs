//! The highlighter and the pen: marking words, drawing lines, their colours, and taking them away again.

mod common;

use common::{
    pdf::{PdfBuilder, simple},
    *,
};
use gpui::*;
use pdf_app::Tool;
use pdf_core::{Item, What, kurbo};
use std::{
    path::{Path, PathBuf},
    prelude::v1::test,
};

const WHITE: [u8; 3] = [255; 3];
const YELLOW: [u8; 3] = [255, 235, 59];
const GREEN: [u8; 3] = [170, 240, 140];
const PEN_RED: [u8; 3] = [0xD9, 0x2D, 0x20];
const PEN_BLUE: [u8; 3] = [0x16, 0x68, 0xDC];

fn by(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

/// A colour in the bar, counted from the left.
fn swatch(n: usize) -> Point<Pixels> {
    point(px(219. + 12. + 10. + 28. * n as f32), px(52. + 20.))
}

/// How thick the pen is, from thin to thick.
fn width(n: usize) -> Point<Pixels> {
    swatch(5) + by(10. + 16. + 14. + 32. * n as f32, 0.)
}

fn ink(item: &Item) -> &pdf_core::Ink {
    let What::Ink(ink) = &item.what else { panic!("it isn't a drawing") };
    ink
}

fn marker(item: &Item) -> &pdf_core::Highlight {
    let What::Highlight(marker) = &item.what else { panic!("it isn't marker") };
    marker
}

/// Where the pointer has to go to mark some words: from the first letter to the last one.
fn ends(s: &mut Screen, words: &str) -> (Point<Pixels>, Point<Pixels>) {
    let at = s.find(0, words);
    (point(at.left() + px(2.), at.center().y), point(at.right() - px(2.), at.center().y))
}

fn mark(s: &mut Screen, words: &str) {
    let (from, to) = ends(s, words);
    s.drag(from, to);
}

fn count(shot: &image::RgbaImage, area: Bounds<Pixels>, wanted: [u8; 3]) -> usize {
    let (x0, y0) = ((f32::from(area.left()) * 2.) as u32, (f32::from(area.top()) * 2.) as u32);
    let (x1, y1) = ((f32::from(area.right()) * 2.) as u32, (f32::from(area.bottom()) * 2.) as u32);
    let all = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
    all.filter(|&(x, y)| (0..3).all(|i| shot.get_pixel(x, y).0[i].abs_diff(wanted[i]) <= 3)).count()
}

const LINE: &str = "Signed on 1 December in Paris";

fn with_line() -> Screen {
    Screen::new(&[page(&at(50., 250., LINE))])
}

/// Goes through some places with the button pressed.
fn draw(s: &mut Screen, places: &[Point<Pixels>]) {
    s.press(places[0], NONE, 1);
    places[1..].iter().for_each(|at| s.move_to(*at, Some(MouseButton::Left)));
    s.release(places[places.len() - 1], NONE, 1);
}

/// A wave around a place in the window.
fn wave(middle: Point<Pixels>) -> Vec<Point<Pixels>> {
    (0..=40).map(|i| middle + by(5. * i as f32 - 100., 30. * (i as f32 / 5.).sin())).collect()
}

// The highlighter

#[test]
fn highlight_covers_dragged_words() {
    let mut s = with_line();
    s.click(tool("highlight"));
    assert_eq!(s.view(|v, _| v.tool()), Tool::Highlight);
    s.shot("highlighter");
    let words = s.find(0, "1 December");
    mark(&mut s, "1 December");
    let items = s.items(0);
    assert_eq!((items.len(), marker(&items[0]).areas.len()), (1, 1));
    assert_eq!(marker(&items[0]).color, YELLOW);
    let place = s.place(0, 0);
    assert!(
        is_near(place.left(), words.left(), 1.) && is_near(place.right(), words.right(), 1.),
        "{place:?} {words:?}"
    );
    let shot = s.shot("highlighted");
    assert_eq!(color(&shot, place.origin + by(2., 2.)), YELLOW);
    assert_eq!(color(&shot, place.origin - by(4., -4.)), WHITE);
    assert!(count(&shot, place, [0; 3]) > 100, "the letters are still black");
    // The highlighter stays, and nothing is in the way of the next words.
    assert!(!s.is_holding());
    mark(&mut s, "Paris");
    assert_eq!(s.items(0).len(), 2);
    // Each one is a step of its own.
    s.keys("cmd-z");
    assert_eq!(s.items(0), items);
    assert_eq!(s.lines(0), [LINE], "the text is as it was");
}

#[test]
fn the_marker_shows_while_dragging() {
    let mut s = with_line();
    s.click(tool("highlight"));
    let (from, to) = ends(&mut s, "1 December");
    let (first, last) = (s.find(0, "1"), s.find(0, "ber"));
    let marked = |s: &mut Screen| {
        let shot = s.shot("marking");
        [first, last].map(|area| count(&shot, area, YELLOW) > 100)
    };
    s.press(from, NONE, 1);
    assert_eq!(marked(&mut s), [false, false]);
    s.move_to(from + by(4., 0.), Some(MouseButton::Left));
    assert_eq!(marked(&mut s), [true, false]);
    s.move_to(to, Some(MouseButton::Left));
    assert_eq!(marked(&mut s), [true, true]);
    assert_eq!(s.items(0).len(), 0, "it's not done yet");
    // And back again.
    s.move_to(from + by(4., 0.), Some(MouseButton::Left));
    assert_eq!(marked(&mut s), [true, false]);
    s.move_to(to, Some(MouseButton::Left));
    let before = s.shot("marking");
    s.release(to, NONE, 1);
    // Nothing changes when it's done, not even for a moment.
    let now = s.cx.capture_screenshot(s.window).unwrap();
    let after = s.shot("marked");
    let page = s.page(0);
    for shot in [&now, &after] {
        assert_eq!(count(shot, page, YELLOW), count(&before, page, YELLOW));
    }
    assert_eq!(s.items(0).len(), 1);
}

#[test]
fn escape_stops_marking() {
    let mut s = with_line();
    s.keys("h");
    let (from, to) = ends(&mut s, "1 December");
    s.press(from, NONE, 1);
    s.move_to(to, Some(MouseButton::Left));
    s.keys("escape");
    s.move_to(to + by(20., 0.), Some(MouseButton::Left));
    s.release(to, NONE, 1);
    assert_eq!(s.items(0).len(), 0);
    assert_eq!(s.view(|v, _| v.tool()), Tool::EditText);
    let page = s.page(0);
    assert_eq!(count(&s.shot("marking-stopped"), page, YELLOW), 0);
}

#[test]
fn several_lines_and_a_word() {
    let mut s = Screen::new(&[page(&lines(50., 250., &PARAGRAPH))]);
    s.click(tool("highlight"));
    let (from, to) = (ends(&mut s, "airport").0, ends(&mut s, "flight").1);
    s.drag(from, to);
    let items = s.items(0);
    assert_eq!((items.len(), marker(&items[0]).areas.len()), (1, 3));
    s.shot("three-lines");
    s.keys("cmd-z");
    // A double click marks a word.
    let word = s.find(0, "hours");
    s.click_with(word.center(), NONE, 2);
    let place = s.place(0, 0);
    assert!(is_near(place.left(), word.left(), 1.) && is_near(place.right(), word.right(), 1.), "{place:?} {word:?}");
    assert_eq!(s.items(0).len(), 1);
}

#[test]
fn a_scan_can_be_marked() {
    let scan = PdfBuilder::new().page(400., 300., "q 400 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID z EI Q");
    let mut s = Screen::new(&[file("scan.pdf", &scan.build())]);
    s.click(tool("highlight"));
    let middle = s.page(0).center();
    // Along a line of text, nobody drags straight. It's marked as if it had the usual size.
    s.drag(middle - by(100., 0.), middle + by(100., 2.));
    let place = s.place(0, 0);
    assert!(is_near(place.size.width, px(200.), 1.) && is_near(place.size.height, px(12. * 1.6), 1.), "{place:?}");
    assert!(is_near(place.center().y, middle.y + px(1.), 1.), "{place:?}");
    // Across several lines, it's as large as the drag.
    s.drag(middle + by(-50., 40.), middle + by(60., 100.));
    let place = s.place(0, 1);
    assert!(is_near(place.size.width, px(110.), 1.) && is_near(place.size.height, px(60.), 1.), "{place:?}");
    s.shot("marked-scan");
    // It ends where the page does.
    s.drag(middle, middle + by(3000., 20.));
    assert!(is_near(s.place(0, 2).right(), s.page(0).right(), 1.));
    // A click alone marks nothing.
    s.click(middle - by(0., 80.));
    assert_eq!(s.items(0).len(), 3);
    assert!(s.told().is_empty(), "{:?}", s.told());
}

/// That click only brings the window to the front.
#[test]
fn the_first_click_on_a_window_leaves_no_mark() {
    for (key, tool) in [("d", Tool::Draw), ("h", Tool::Highlight), ("t", Tool::AddText)] {
        let mut s = with_line();
        s.keys(key);
        let (from, to) = ends(&mut s, "1 December");
        let button = MouseButton::Left;
        s.send(MouseDownEvent { button, position: from, modifiers: NONE, click_count: 1, first_mouse: true });
        s.move_to(to, Some(button));
        s.release(to, NONE, 1);
        assert_eq!((s.items(0).len(), s.is_editing()), (0, false), "{key}");
        // The next one counts.
        assert_eq!(s.view(|v, _| v.tool()), tool);
        s.drag(from, to);
        assert!(s.items(0).len() == 1 || s.is_editing(), "{key}");
    }
    // Text can be clicked right away, as in other programs.
    let mut s = with_line();
    let (position, _) = ends(&mut s, "December");
    s.send(MouseDownEvent { button: MouseButton::Left, position, modifiers: NONE, click_count: 1, first_mouse: true });
    assert!(s.is_editing());
}

#[test]
fn text_on_a_turned_page_can_be_marked() {
    let mut s = with_line();
    s.act(pdf_app::RotateRight);
    s.keys("h");
    let words = s.find(0, "1 December");
    assert!(words.size.height > words.size.width);
    s.drag(point(words.center().x, words.top() + px(2.)), point(words.center().x, words.bottom() - px(2.)));
    let place = s.place(0, 0);
    assert!(
        is_near(place.top(), words.top(), 1.) && is_near(place.bottom(), words.bottom(), 1.),
        "{place:?} {words:?}"
    );
    assert_eq!(color(&s.shot("marked-turned"), place.origin + by(2., 2.)), YELLOW);
}

// The pen

#[test]
fn stroke_matches_pointer() {
    let mut s = with_line();
    s.click(tool("draw"));
    assert_eq!(s.view(|v, _| v.tool()), Tool::Draw);
    let places = wave(s.page(0).center());
    draw(&mut s, &places);
    let shot = s.shot("drawn");
    for at in &places {
        assert!(count(&shot, Bounds::centered_at(*at, size(px(3.), px(3.))), PEN_RED) > 9, "nothing at {at:?}");
    }
    assert_eq!(color(&shot, s.page(0).center() + by(0., 60.)), WHITE);
    let items = s.items(0);
    assert_eq!((items.len(), ink(&items[0]).strokes.len()), (1, 1));
    assert!(!s.is_holding());
    // The saved file has the same line.
    let saved = s.saved_picture(0, 1.6);
    let origin = s.page(0).origin;
    for at in &places {
        let on_page = *at - origin;
        let found = saved.get_pixel(f32::from(on_page.x) as u32, f32::from(on_page.y) as u32).0;
        assert!((0..3).all(|i| found[i].abs_diff(PEN_RED[i]) < 60), "{at:?}: {found:?}");
    }
    // Once the page is drawn with it, it's not painted a second time.
    s.keys("cmd-z cmd-shift-z");
    let again = s.shot("drawn-again");
    assert!(places.iter().all(|at| {
        (-9..9).all(|y| color(&shot, *at + by(0., y as f32 / 2.)) == color(&again, *at + by(0., y as f32 / 2.)))
    }));
    // A click makes a dot.
    let dot = s.page(0).center() + by(0., 100.);
    s.click(dot);
    assert_eq!(s.items(0).len(), 2);
    assert_eq!(color(&s.shot("dot"), dot), PEN_RED);
    // However slowly the mouse moves, there are no tiny steps.
    let slow: Vec<_> = (0..=40).map(|x| dot + by(20. + x as f32, 0.)).collect();
    draw(&mut s, &slow);
    let places = ink(&s.items(0)[2]).strokes[0].len();
    assert!((15..=25).contains(&places), "{places} places");
}

#[test]
fn erase_one_stroke() {
    let mut s = with_line();
    s.keys("d");
    let middle = s.page(0).center();
    let (upper, lower) = (wave(middle), wave(middle + by(0., 80.)));
    draw(&mut s, &upper);
    draw(&mut s, &lower);
    let both = s.items(0);
    // On the line, a right click offers that. The pen stays for the next line.
    s.right_click(upper[20]);
    assert!(s.is_holding());
    s.wait(0.5);
    s.shot("erase");
    s.keys("down enter");
    s.wait(0.5);
    assert_eq!(s.items(0), both[1..]);
    assert_eq!(s.view(|v, _| v.tool()), Tool::Draw);
    let shot = s.shot("erased");
    assert_eq!((color(&shot, upper[20]), color(&shot, lower[20])), (WHITE, PEN_RED));
    s.keys("cmd-z");
    assert_eq!(s.items(0), both);
    // Without the pen, a click picks a line up.
    s.keys("escape");
    s.click(lower[20]);
    s.keys("backspace");
    assert_eq!(s.items(0), both[..1]);
}

#[test]
fn a_new_line_never_vanishes() {
    let mut s = with_line();
    s.keys("d");
    let middle = s.page(0).center();
    let places = wave(middle);
    let page = s.page(0);
    let send = |s: &mut Screen, event: PlatformInput| {
        s.cx.update_window(s.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    };
    let (button, modifiers) = (MouseButton::Left, NONE);
    let mut before = 0;
    // The second one starts before the page was drawn with the first.
    for round in 0..2 {
        let places: Vec<_> = places.iter().map(|at| *at + by(0., 90. * round as f32)).collect();
        s.move_to(places[0], None);
        let press = MouseDownEvent { button, position: places[0], modifiers, click_count: 1, first_mouse: false };
        send(&mut s, press.to_platform_input());
        for at in &places {
            let step = MouseMoveEvent { position: *at, pressed_button: Some(button), modifiers };
            send(&mut s, step.to_platform_input());
            let now = count(&s.cx.capture_screenshot(s.window).unwrap(), page, PEN_RED);
            // Edges are a bit different each time.
            assert!(now + now / 10 + 60 > before, "{now} after {before}");
            before = now;
        }
        let release = MouseUpEvent { button, position: places[40], modifiers, click_count: 1 };
        send(&mut s, release.to_platform_input());
        for shot in [s.cx.capture_screenshot(s.window).unwrap(), s.cx.capture_screenshot(s.window).unwrap()] {
            let now = count(&shot, page, PEN_RED);
            assert!(now + now / 10 + 60 > before, "{now} after {before}, when it was done");
        }
    }
    let now = count(&s.shot("two-lines"), page, PEN_RED);
    assert!(now.abs_diff(before) < before / 20, "{now} after {before}, when the page was drawn");
    // What was undone doesn't stay on screen, not even if the page was never drawn with it.
    s.keys("cmd-z cmd-z");
    assert_eq!(count(&s.shot("no-lines"), page, PEN_RED), 0);
    let press = MouseDownEvent { button, position: middle, modifiers, click_count: 1, first_mouse: false };
    send(&mut s, press.to_platform_input());
    send(&mut s, MouseUpEvent { button, position: middle, modifiers, click_count: 1 }.to_platform_input());
    assert!(count(&s.cx.capture_screenshot(s.window).unwrap(), page, PEN_RED) > 0);
    let undo = Keystroke::parse("cmd-z").unwrap();
    s.cx.update_window(s.window, |_, window, cx| window.dispatch_keystroke(undo, cx)).unwrap();
    assert_eq!(count(&s.cx.capture_screenshot(s.window).unwrap(), page, PEN_RED), 0);
}

#[test]
fn a_line_ends_at_the_edge_of_the_page() {
    let mut s = with_line();
    s.keys("d");
    let page = s.page(0);
    let (from, beside) =
        (point(page.right() - px(40.), page.center().y), point(page.right() + px(30.), page.center().y));
    s.press(from, NONE, 1);
    s.move_to(beside, Some(MouseButton::Left));
    let shot = s.shot("beside-the-page");
    assert_eq!(color(&shot, from + by(20., 0.)), PEN_RED);
    assert_ne!(color(&shot, beside - by(10., 0.)), PEN_RED);
    // It was released outside of the window, where nobody saw it.
    s.move_to(beside + by(0., 50.), None);
    assert_eq!(s.items(0).len(), 1);
    s.move_to(from + by(0., 50.), None);
    assert_eq!(ink(&s.items(0)[0]).strokes[0].len(), 2);
    // Beside the page, there's nothing to draw on.
    s.drag(beside, beside + by(0., 40.));
    assert_eq!(s.items(0).len(), 1);
}

// Both

#[test]
fn the_tools_stay_until_theyre_put_away() {
    let mut s = with_line();
    let tool_now = |s: &mut Screen| s.view(|v, _| v.tool());
    for (key, name, wanted) in [("h", "highlight", Tool::Highlight), ("d", "draw", Tool::Draw)] {
        s.keys(key);
        assert_eq!(tool_now(&mut s), wanted);
        s.keys("escape");
        assert_eq!(tool_now(&mut s), Tool::EditText);
        s.click(tool(name));
        assert_eq!(tool_now(&mut s), wanted);
        s.click(tool(name));
        assert_eq!(tool_now(&mut s), Tool::EditText);
    }
    s.keys("h");
    s.click(tool("draw"));
    assert_eq!(tool_now(&mut s), Tool::Draw);
    s.click(tool("edit"));
    assert_eq!(tool_now(&mut s), Tool::EditText);
    // While you type, these are letters.
    s.click_after(LINE);
    s.type_text("hd");
    assert_eq!(tool_now(&mut s), Tool::EditText);
    assert_eq!(s.lines(0), [format!("{LINE}hd")]);
    s.keys("escape escape");
    // The menu has them, too.
    s.act(pdf_app::Highlight);
    assert_eq!(tool_now(&mut s), Tool::Highlight);
    s.act(pdf_app::Draw);
    assert_eq!(tool_now(&mut s), Tool::Draw);
}

fn started(folder: &Path) -> Screen {
    let mut s = with_line();
    s.cx.update(|cx| pdf_app::keep_in(folder.to_owned(), cx));
    s
}

fn empty_folder() -> PathBuf {
    let folder = file("x", b"").parent().unwrap().join("kept");
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

#[test]
fn colours_and_thickness_are_remembered() {
    let folder = empty_folder();
    let mut s = started(&folder);
    s.keys("d");
    s.shot("pen");
    let middle = s.page(0).center();
    draw(&mut s, &wave(middle));
    s.click(swatch(1));
    s.click(width(3));
    let shot = s.shot("pen-chosen");
    // The chosen colour has a ring around it, with a gap.
    let gap = |n| color(&shot, swatch(n) - by(7., 0.));
    assert_eq!((gap(0), gap(1)), (PEN_RED, color(&shot, swatch(1) + by(0., 16.))));
    draw(&mut s, &wave(middle + by(0., 80.)));
    let look = |s: &mut Screen, n: usize| {
        let item = &s.items(0)[n];
        (ink(item).color, item.line_width().unwrap().round())
    };
    assert_eq!((look(&mut s, 0), look(&mut s, 1)), ((PEN_RED, 2.), (PEN_BLUE, 8.)));
    s.keys("h");
    s.click(swatch(1));
    mark(&mut s, "Paris");
    assert_eq!(marker(&s.items(0)[2]).color, GREEN);

    let mut s = started(&folder);
    s.keys("d");
    draw(&mut s, &wave(middle));
    assert_eq!(look(&mut s, 0), (PEN_BLUE, 8.));
    s.keys("h");
    mark(&mut s, "Paris");
    assert_eq!(marker(&s.items(0)[1]).color, GREEN);
    // A damaged file doesn't matter, and neither does one that makes no sense.
    for file in
        ["{", r#"{"marker":[1,2,3],"ink":[1,2,3],"width":0}"#, r#"{"marker":[1,2,3],"ink":[1,2,3],"width":1e9}"#]
    {
        std::fs::write(folder.join("pens.json"), file).unwrap();
        let mut s = started(&folder);
        s.keys("d");
        draw(&mut s, &wave(middle));
        assert_eq!(look(&mut s, 0), (PEN_RED, 2.), "{file}");
    }
}

#[test]
fn what_is_picked_up_can_be_changed() {
    let mut s = with_line();
    s.keys("d");
    let middle = s.page(0).center();
    let line = wave(middle);
    draw(&mut s, &line);
    s.keys("h");
    mark(&mut s, "1 December");
    s.keys("escape");
    s.click(line[20]);
    s.shot("line-picked-up");
    // The colour it already has changes nothing.
    s.click(swatch(0));
    assert_eq!(s.project(|p, _| p.document().pages[0].edits().len()), 2);
    s.keys("cmd-z");
    assert_eq!(s.items(0).len(), 1, "the last step was the marker");
    s.keys("cmd-shift-z");
    s.click(line[20]);
    s.click(swatch(1));
    assert!(s.is_holding());
    s.click(width(3));
    let has_focus = s.view(|v, _| v.focus.clone());
    s.cx.update_window(s.window, |_, window, _| assert!(has_focus.is_focused(window), "the keyboard is on a button"))
        .unwrap();
    let item = s.items(0)[0].clone();
    assert_eq!((ink(&item).color, item.line_width().unwrap().round()), (PEN_BLUE, 8.));
    assert_eq!(color(&s.shot("line-changed"), line[20]), PEN_BLUE);
    // It's where it was.
    let points: Vec<kurbo::Point> = ink(&item).strokes[0].iter().map(|p| item.frame * *p).collect();
    let id = s.page_id(0);
    let first = s.view(|v, cx| v.position_of(id, points[0], cx)).unwrap();
    assert!(is_near(first.x, line[0].x, 0.5) && is_near(first.y, line[0].y, 0.5));
    s.keys("cmd-z cmd-z");
    assert_eq!(ink(&s.items(0)[0]).color, PEN_RED);
    // The pen itself is still red.
    s.keys("escape d");
    draw(&mut s, &wave(middle + by(0., 80.)));
    assert_eq!(ink(&s.items(0)[2]).color, PEN_RED);
    // With the highlighter, a click picks up what's there.
    s.keys("h");
    let place = s.place(0, 1);
    s.click(place.center());
    assert!(s.is_holding());
    s.click(place.center());
    assert!(s.is_holding() && !s.is_editing(), "the text below is for the other tool");
    s.click(swatch(1));
    assert_eq!(marker(&s.items(0)[1]).color, GREEN);
    assert_eq!(color(&s.shot("marker-changed"), place.origin + by(3., 3.)), GREEN);
    s.keys("backspace");
    assert_eq!(s.items(0).len(), 2);
    assert_eq!(s.view(|v, _| v.tool()), Tool::Highlight);
}

#[test]
fn pictures_have_no_colour() {
    let mut s = with_line();
    let middle = s.page(0).center();
    s.drop_files(&[picture("red.png", 120, 80, RED)], middle);
    assert!(s.is_holding());
    let shot = s.shot("no-bar");
    assert_eq!(color(&shot, swatch(0)), color(&shot, swatch(0) + by(400., 0.)));
    // With the pen, the bar is about the pen, even if a picture is picked up.
    s.keys("escape d");
    s.right_click(middle);
    s.wait(0.5);
    s.keys("escape");
    s.wait(0.5);
    assert!(s.is_holding());
    let before = s.items(0);
    s.click(swatch(1));
    assert_eq!(s.items(0), before);
    assert_eq!(s.view(|v, _| v.tool()), Tool::Draw);
    draw(&mut s, &wave(middle + by(0., 150.)));
    assert_eq!(ink(&s.items(0)[1]).color, PEN_BLUE);
}

#[test]
fn a_line_can_be_moved_with_the_pen_in_hand() {
    let mut s = with_line();
    s.keys("d");
    let line = wave(s.page(0).center());
    draw(&mut s, &line);
    s.right_click(line[20]);
    s.wait(0.5);
    s.keys("escape");
    s.wait(0.5);
    let before = s.place(0, 0);
    s.drag(line[20], line[20] + by(30., 60.));
    let now = s.place(0, 0);
    assert_eq!(s.items(0).len(), 1, "it was moved, and nothing was drawn");
    assert!(is_near(now.left(), before.left() + px(30.), 1.) && is_near(now.top(), before.top() + px(60.), 1.));
}

#[test]
fn marked_text_can_still_be_edited() {
    let mut s = with_line();
    s.keys("h");
    mark(&mut s, "1 December");
    s.keys("escape");
    let at = s.find(0, "December").center();
    s.click(at);
    assert!(s.is_holding() && !s.is_editing(), "the first click picks up the marker");
    s.click(at);
    assert!(s.is_editing() && !s.is_holding(), "the second one is for the text below");
    assert!(!s.editor(|e, _, _| e.is_dragging()), "the mouse was released");
    let (before, after) = s.around_caret();
    assert!(before.starts_with("Signed on 1 Dec") && after.ends_with("ber in Paris"), "{before:?} {after:?}");
    s.type_text("X");
    assert!(s.lines(0)[0].contains('X'));
    s.keys("escape escape");
    // A double click selects a word, as always.
    s.click_with(at, NONE, 2);
    assert_eq!(s.selected_text().chars().filter(|c| *c != 'X').collect::<String>(), "December");
    s.keys("escape escape");
    // A picture hides the text, so that stays as it is.
    s.drop_files(&[picture("red.png", 120, 80, RED)], at);
    for _ in 0..3 {
        s.click(at);
        assert!(s.is_holding() && !s.is_editing());
    }
    s.keys("escape");
    // Beside the letters, there's nothing below it.
    s.keys("h");
    let empty = s.page(0).center();
    s.drag(empty, empty + by(80., 30.));
    s.keys("escape");
    for _ in 0..2 {
        s.click(empty + by(40., 15.));
        assert!(s.is_holding() && !s.is_editing());
    }
}

#[test]
fn marker_can_be_moved_and_resized() {
    let mut s = with_line();
    s.keys("h");
    mark(&mut s, "1 December");
    s.keys("escape");
    let before = s.place(0, 0);
    let page = s.page(0);
    let yellow = |s: &mut Screen| {
        let shot = s.cx.capture_screenshot(s.window).unwrap();
        count(&shot, page, YELLOW)
    };
    let all = yellow(&mut s);
    // Below the text there's nothing, so all of it is yellow there.
    let (from, way) = (before.center(), by(0., 60.));
    s.press(from, NONE, 1);
    for step in 1..=6 {
        s.move_to(from + way * (step as f32 / 6.), Some(MouseButton::Left));
        let now = yellow(&mut s);
        assert!(now + 300 > all, "{now} instead of {all}");
    }
    let shot = s.shot("marker-moving");
    assert_eq!(color(&shot, before.origin + by(12., 12.) + way), YELLOW);
    assert_eq!(color(&shot, before.origin + by(12., 2.)), WHITE);
    s.release(from + way, NONE, 1);
    let now = s.place(0, 0);
    assert!(is_near(now.top(), before.top() + px(60.), 1.) && is_near(now.left(), before.left(), 1.), "{now:?}");
    // Each side can be pulled on its own.
    let corner = now.bottom_right();
    s.drag(corner + by(4., 4.), corner + by(54., 4.));
    let wider = s.place(0, 0);
    assert!(is_near(wider.right(), now.right() + px(50.), 2.), "{wider:?}");
    assert!(is_near(wider.bottom(), now.bottom(), 1.) && is_near(wider.top(), now.top(), 1.), "{wider:?}");
    s.keys("cmd-z cmd-z");
    let back = s.place(0, 0);
    assert!(is_near(back.top(), before.top(), 0.5) && is_near(back.right(), before.right(), 0.5));
    // What happens to the page afterwards shows as well.
    s.drag(before.center(), before.center() + way);
    s.act(pdf_app::RotateRight);
    let place = s.place(0, 0);
    assert!(place.size.height > place.size.width);
    assert_eq!(color(&s.shot("marker-turned"), place.center()), YELLOW);
}

#[test]
fn the_top_of_the_page_can_be_reached() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    let top = s.page(0).top();
    s.keys("d");
    s.scroll(s.pages().center(), 0., 500., NONE);
    let now = s.page(0).top();
    assert!(now >= top + px(39.), "the bar doesn't cover it: {now:?} {top:?}");
    s.keys("escape");
    assert_eq!(s.page(0).top(), top);
}

#[test]
fn the_pointer_shows_what_the_tools_do() {
    let mut s = with_line();
    let text = s.find(0, "December").center();
    let empty = s.page(0).center();
    let beside = point(s.page(0).right() + px(30.), empty.y);
    let cursor = |s: &mut Screen, at| {
        s.move_to(at, None);
        s.view(|v, _| v.cursor())
    };
    s.keys("h");
    assert_eq!(cursor(&mut s, text), Some(CursorStyle::IBeam));
    assert_eq!(cursor(&mut s, empty), Some(CursorStyle::Crosshair));
    assert_eq!(cursor(&mut s, beside), None);
    s.keys("d");
    assert_eq!(cursor(&mut s, text), Some(CursorStyle::Crosshair));
    assert_eq!(cursor(&mut s, beside), None);
    let line = wave(empty);
    draw(&mut s, &line);
    assert_eq!(cursor(&mut s, line[20]), Some(CursorStyle::Crosshair), "it goes on drawing");
    s.keys("escape");
    assert_eq!(cursor(&mut s, line[20]), Some(CursorStyle::OpenHand));
}

#[test]
fn dark_and_small() {
    let folder = empty_folder();
    let mut s = Screen::sized(&[page(&at(50., 250., LINE))], size(px(680.), px(480.)));
    s.cx.update(|cx| pdf_app::keep_in(folder, cx));
    s.dark();
    s.keys("d");
    s.click(swatch(1));
    s.shot("pen-dark");
    // There's only room for the icons, and all of them are there.
    let right = s.page(0).right();
    s.click(point(px(231. + 5. * 32. + 14.), px(26.)));
    assert_eq!(s.view(|v, _| v.tool()), Tool::EditText, "the last one puts the pen away");
    assert!(right < px(680.));
}

#[test]
fn without_a_page_theres_nothing_to_mark() {
    let mut s = Screen::new(&[]);
    s.act(pdf_app::Highlight);
    assert_eq!(s.view(|v, _| v.tool()), Tool::EditText);
}

/// How long it takes from moving the mouse until the marker, or the line, is on screen, on a page of every real file.
/// This is slower than the app, because everything runs one after the other here.
#[test]
#[ignore = "only prints times: cargo test -p pdf-app --release --test pens -- --ignored --nocapture"]
fn marking_time() {
    let mut times: [Vec<(f64, String)>; 2] = Default::default();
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
        let (id, b) = (s.page_id(0), dice.pick(&boxes));
        let place = |s: &mut Screen, x: f64| {
            let at = b.text.frame * kurbo::Point::new(b.bounds.x0 + b.bounds.width() * x, b.bounds.center().y);
            s.view(|v, cx| v.position_of(id, at, cx)).unwrap()
        };
        let (seen, middle) = (s.pages().center(), place(&mut s, 0.5));
        s.scroll(seen, 0., f32::from(seen.y - middle.y), NONE);
        for (n, key) in ["h", "d"].into_iter().enumerate() {
            s.keys(key);
            let at = place(&mut s, 0.02);
            s.press(at, NONE, 1);
            let mut own: Vec<f64> = vec![];
            for step in 1..=9 {
                let (position, pressed_button) = (place(&mut s, 0.02 + 0.1 * step as f64), Some(MouseButton::Left));
                let step = MouseMoveEvent { position, pressed_button, modifiers: NONE }.to_platform_input();
                let start = std::time::Instant::now();
                s.cx.update_window(s.window, |_, window, cx| window.dispatch_event(step, cx)).unwrap();
                s.cx.run_until_parked();
                own.push(start.elapsed().as_secs_f64() * 1000.);
            }
            s.keys("escape");
            own.sort_by(f64::total_cmp);
            times[n].push((own[4], name.clone()));
        }
    }
    for (what, mut times) in ["marker", "pen"].into_iter().zip(times) {
        times.sort_by(|a, b| a.0.total_cmp(&b.0));
        let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].0;
        println!("{what}, {} pages: half within {:.1} ms, 9 of 10 within {:.1} ms", times.len(), at(0.5), at(0.9));
        times.iter().rev().take(4).for_each(|(ms, name)| println!("{ms:6.1} ms  {name}"));
    }
}
