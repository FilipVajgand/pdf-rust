mod common;

use common::{CMD, Screen, color, file, pdf};
use gpui::*;
use pdf::{PdfBuilder, simple};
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
fn a_page_that_takes_too_long_says_so() {
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 1))]);
    let (page, workspace) = (s.page_id(0), s.workspace.clone());
    // This is what the app does when the time is up.
    s.cx.update(|cx| {
        workspace.read(cx).project.clone().update(cx, |p, cx| {
            p.rasters.give_up(page);
            cx.notify();
        })
    });
    let (shot, page) = (s.shot("cannot-draw"), s.page(0));
    let around = (-60..60).flat_map(|x| (40..60).map(move |y| (x, y)));
    let dark = around.filter(|(x, y)| {
        let at = point(page.center().x + px(*x as f32), page.top() + px(*y as f32));
        color(&shot, at)[0] < 100
    });
    assert!(dark.count() > 20, "there is text on the page");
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
