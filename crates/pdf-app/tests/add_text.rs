//! Adding text: where a new box goes, how wide it gets, and what it looks like.

mod common;

use common::{pdf::PdfBuilder, *};
use gpui::*;
use pdf_app::Tool;
use std::{path::PathBuf, prelude::v1::test};

fn picked(s: &mut Screen) -> Tool {
    s.view(|v, _| v.tool())
}

fn by(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

/// What the text boxes on the first page say.
fn texts(s: &mut Screen) -> Vec<String> {
    s.project(|p, _| p.document().pages[0].boxes().iter().map(|b| b.text.text()).collect())
}

/// Whether the outline goes from one of these corners to the right of the other one.
fn spans(s: &mut Screen, a: Point<Pixels>, b: Point<Pixels>) {
    let now = s.outline();
    let is_same = is_near(now.left(), a.x, 1.) && is_near(now.top(), a.y, 1.) && is_near(now.right(), b.x, 1.);
    assert!(is_same, "{now:?} isn't from {a:?} to {b:?}");
}

#[test]
fn click_and_type() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    assert_eq!(picked(&mut s), Tool::EditText);
    s.click(tool("add"));
    assert_eq!(picked(&mut s), Tool::AddText);
    s.shot("add-text");
    let spot = s.page(0).center();
    s.click(spot);
    let caret = s.caret().center();
    assert!(is_near(caret.x, spot.x, 1.) && is_near(caret.y, spot.y, 1.), "{caret:?} {spot:?}");
    // One box at a time: the next click is for the text that's there.
    assert_eq!(picked(&mut s), Tool::EditText);
    let before = s.outline();
    s.type_text("Gate B12, be there by 7:30");
    assert_eq!(s.lines(0), ["Boarding pass", "Gate B12, be there by 7:30"]);
    let now = s.outline();
    assert!(is_near(now.left(), before.left(), 0.1) && now.right() > before.right() + px(150.), "{before:?} {now:?}");
    assert_eq!(fonts_of(&mut s, "Gate"), ["ArialMT"]);
    s.shot("added");
    s.click(spot + by(0., 150.));
    assert!(!s.is_editing());
    s.click_after("B12");
    s.type_text("a");
    assert_eq!(s.lines(0)[1], "Gate B12a, be there by 7:30");
}

#[test]
fn drag_sets_width() {
    for backwards in [false, true] {
        let mut s = Screen::new(&[page("")]);
        s.keys("t");
        let (a, b) = (s.page(0).origin + by(100., 150.), s.page(0).origin + by(360., 230.));
        let (from, to) = if backwards { (b, a) } else { (a, b) };
        s.press(from, NONE, 1);
        s.move_to(to, Some(MouseButton::Left));
        // You see how large it gets.
        let shot = s.shot("stretching");
        let is_line =
            |x: Pixels, y: Pixels| (-2..=2).any(|n| color(&shot, point(x, y + px(n as f32 / 2.))) != [255; 3]);
        assert!(is_line(a.x + px(50.), a.y) && is_line(a.x + px(50.), b.y));
        assert!(!is_line(a.x + px(50.), a.y + px(40.)));
        s.release(to, NONE, 1);
        spans(&mut s, a, b);
        s.type_text("Please be at the gate by half past seven in the morning");
        spans(&mut s, a, b);
        let lines = s.lines(0);
        assert_eq!(lines.join(" "), "Please be at the gate by half past seven in the morning");
        assert!(lines.len() > 1, "{lines:?}");
        for line in lines {
            let line = s.find(0, &line);
            assert!(line.left() > a.x && line.right() < b.x && line.top() > a.y, "{line:?}");
        }
    }
}

#[test]
fn upright_on_rotated_page() {
    for own in [0, 90, 180, 270] {
        let turned = PdfBuilder::new().page_with(400., 300., "", |_, page| page.set("Rotate", own));
        let mut s = Screen::new(&[file("turned.pdf", &turned.build())]);
        for _ in 0..2 {
            let (a, b) = (s.page(0).origin + by(100., 150.), s.page(0).origin + by(290., 250.));
            s.keys("t");
            s.drag(a, b);
            spans(&mut s, a, b);
            s.type_text("Please be at the gate");
            let [please, be, gate] = ["Please", "be at", "gate"].map(|word| s.find(0, word));
            assert!(please.size.width > please.size.height * 2., "{own}: {please:?}");
            assert!(be.left() > please.right() && gate.top() > please.bottom(), "{own}: {please:?} {be:?} {gate:?}");
            s.keys("cmd-a backspace escape escape");
            // Also when it was turned here.
            s.keys("cmd-r");
        }
    }
}

#[test]
fn reopened_box_is_editable() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    let corner = s.page(0).origin;
    s.keys("t");
    s.drag(corner + by(80., 150.), corner + by(340., 230.));
    s.type_text("Please be at the gate by half past seven");
    s.keys("escape escape t");
    s.click(corner + by(80., 350.));
    s.type_text("Seat 7A");
    let before = s.lines(0);
    assert_eq!(before.len(), 4);
    let bytes = s.project(|p, _| pdf_core::to_bytes(p.document()).unwrap());

    let mut s = Screen::new(&[file("again.pdf", &bytes)]);
    assert_eq!(s.lines(0), before);
    s.click_after("past seven");
    let old = s.outline();
    s.type_text(" in the morning, or earlier");
    // It's one box that still wraps where it did.
    let text = "Please be at the gate by half past seven in the morning, or earlier";
    assert_eq!(s.editor(|e, _, _| e.text().text()), text);
    let now = s.outline();
    assert!(now.right() < old.right() + px(1.) && now.bottom() > old.bottom() + px(10.), "{old:?} {now:?}");
    s.click_after("Seat 7A");
    s.type_text(", at the window, right behind the wing");
    assert_eq!(s.lines(0).last().unwrap(), "Seat 7A, at the window, right behind the wing");
}

#[test]
fn empty_box_vanishes() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    let spot = s.page(0).center();
    let beside = spot + by(0., 150.);
    let start = |s: &mut Screen| {
        s.keys("t");
        s.click(spot);
    };
    let is_untouched = |s: &mut Screen| {
        let same = s.project(|p, _| p.is_saved() && p.document().pages[0].edits().is_empty());
        same && texts(s) == ["Boarding pass"]
    };
    start(&mut s);
    s.click(beside);
    assert!(!s.is_editing() && is_untouched(&mut s));
    // How it looks doesn't matter as long as there's nothing in it.
    start(&mut s);
    s.click(bar("larger"));
    assert_eq!(s.editor(|e, _, _| e.shown().size), Some(13.));
    let edge = s.outline();
    s.drag(point(edge.center().x, edge.top()), edge.origin + by(50., 50.));
    assert!(s.outline().top() > edge.top() + px(40.));
    s.keys("escape escape");
    assert!(!s.is_editing() && is_untouched(&mut s));
    // Typed, and deleted again.
    start(&mut s);
    s.type_text("Se");
    s.keys("backspace backspace");
    s.click(beside);
    assert_eq!(texts(&mut s), ["Boarding pass"]);
    s.click(spot);
    assert!(!s.is_editing(), "there's nothing to click on");
    s.keys("cmd-z");
    assert_eq!(texts(&mut s), ["Boarding pass", "Se"]);
    s.keys("cmd-z");
    assert!(is_untouched(&mut s));
    // Spaces are nothing either.
    start(&mut s);
    s.type_text("  ");
    s.keys("escape escape");
    assert_eq!(texts(&mut s), ["Boarding pass"]);
    assert!(s.project(|p, _| p.document().pages[0].delta().unwrap().is_none()), "nothing is written");
}

#[test]
fn escape_closes_an_empty_box() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    let spot = s.page(0).center();
    s.keys("t");
    s.click(spot);
    s.keys("escape");
    assert!(!s.is_editing());
    // One with something in it is selected first, like any other.
    s.keys("t");
    s.click_with(spot, NONE, 1);
    s.click_with(spot, NONE, 2);
    s.type_text("Seat");
    s.keys("escape");
    assert!(s.is_editing());
    s.keys("escape");
    assert_eq!((s.is_editing(), s.lines(0)), (false, vec!["Boarding pass".into(), "Seat".into()]));
}

#[test]
fn undo_with_an_empty_box_takes_the_last_change_back() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    s.click_after("pass");
    s.type_text("es");
    s.keys("escape escape t");
    let spot = s.page(0).center();
    s.click(spot);
    s.keys("cmd-z");
    assert_eq!((s.is_editing(), s.lines(0)), (false, vec!["Boarding pass".into()]));
    // Turning the page or deleting it doesn't leave the box behind either.
    s.keys("t");
    s.click(spot);
    s.keys("cmd-r");
    assert!(!s.is_editing());
    s.keys("cmd-z t");
    s.click(spot);
    s.type_text("Seat");
    assert_eq!(s.lines(0), ["Boarding pass", "Seat"]);
}

/// A folder for what the app remembers, with nothing in it.
/// Bringing back a box moves the later ones to other places in the list of changes.
#[test]
fn undo_leaves_the_caret_in_its_box() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    for (y, text) in [(-80., "One"), (0., "Two"), (80., "Three")] {
        s.keys("t");
        s.click(middle + by(0., y));
        s.type_text(text);
        s.keys("escape escape");
    }
    // Clicked and deleted.
    s.click(middle + by(5., -80.));
    s.keys("escape backspace");
    assert_eq!(texts(&mut s), ["Two", "Three"]);
    s.click(middle + by(5., 0.));
    s.keys("end");
    s.type_text("!");
    s.keys("cmd-z cmd-z");
    assert_eq!(texts(&mut s), ["One", "Two", "Three"]);
    s.type_text("?");
    assert_eq!(texts(&mut s), ["One", "Two?", "Three"]);
    s.keys("cmd-z cmd-shift-z cmd-z");
    // The other way round: it's gone again.
    s.keys("cmd-shift-z");
    assert_eq!(texts(&mut s), ["One", "Two?", "Three"]);
    s.type_text("?");
    assert_eq!(texts(&mut s), ["One", "Two??", "Three"]);
}

/// When the box itself goes away, nothing is edited any more, whatever is in its place then.
#[test]
fn undo_closes_a_box_that_goes_away() {
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.keys("t");
    s.click(middle);
    s.type_text("One");
    s.keys("escape escape t");
    s.click(middle + by(0., 80.));
    s.type_text("Two");
    s.keys("cmd-z");
    assert_eq!((texts(&mut s), s.is_editing()), (vec!["One".to_owned()], false));
    // The same when it's deleted again, and the next one moves up.
    s.keys("cmd-shift-z");
    s.click(middle + by(5., 0.));
    s.keys("escape backspace cmd-z");
    s.click(middle + by(5., 0.));
    s.keys("end");
    assert_eq!((texts(&mut s), s.is_editing()), (vec!["One".to_owned(), "Two".to_owned()], true));
    s.keys("cmd-shift-z");
    assert_eq!((texts(&mut s), s.is_editing()), (vec!["Two".to_owned()], false));
}

fn empty_folder() -> PathBuf {
    let folder = file("x", &[]).parent().unwrap().join("kept");
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

fn started(files: &[PathBuf], folder: &std::path::Path) -> Screen {
    let mut s = Screen::new(files);
    s.cx.update(|cx| pdf_app::keep_in(folder.into(), cx));
    s
}

#[test]
fn remembers_last_style() {
    let folder = empty_folder();
    let mut s = started(&[page(&at(50., 250., "Boarding pass"))], &folder);
    let spot = s.page(0).center();
    let shown = |s: &mut Screen| s.editor(|e, _, _| e.shown());
    s.keys("t");
    s.click(spot);
    let first = shown(&mut s);
    assert_eq!((first.family.as_deref(), first.size, first.color), (Some("Arial"), Some(12.), Some([0; 3])));
    assert!(!first.bold && !first.italic);
    s.click(bar("larger"));
    s.click(bar("bold"));
    s.editor(|e, _, cx| {
        e.set_family("Georgia", cx);
        e.set_color([200, 30, 60], cx);
    });
    s.type_text("Seat 7A");
    let chosen = shown(&mut s);
    assert_eq!((chosen.family.as_deref(), chosen.size, chosen.bold), (Some("Georgia"), Some(13.), true));
    // One letter in another colour, or a change to the text from the file, says nothing about the next box.
    s.keys("shift-left");
    s.editor(|e, _, cx| e.set_color([0, 0, 255], cx));
    s.click_after("Boarding");
    s.keys("cmd-i");
    s.keys("escape escape t");
    s.click(spot + by(0., 80.));
    assert_eq!(shown(&mut s), chosen);
    // Also after the app was closed.
    let mut s = started(&[page("")], &folder);
    s.keys("t");
    s.click(spot);
    assert_eq!(shown(&mut s), chosen);
}

#[test]
fn a_font_that_is_not_there_is_replaced() {
    let folder = empty_folder();
    std::fs::create_dir_all(&folder).unwrap();
    let start = |written: &str, file: PathBuf| {
        std::fs::write(folder.join("new-text.json"), written).unwrap();
        let mut s = started(&[file], &folder);
        s.keys("t");
        let spot = s.page(0).origin + by(200., 300.);
        s.click(spot);
        s.editor(|e, _, _| e.shown())
    };
    // Nothing useful is in it.
    let too_large = r#"{"family":"Arial","size":1e300,"color":[9,9,9],"bold":false,"italic":false}"#;
    for damaged in ["", "{", "[1]", r#"{"family":3}"#, too_large] {
        let now = start(damaged, page(""));
        assert_eq!((now.family.as_deref(), now.size, now.color), (Some("Arial"), Some(12.), Some([0; 3])), "{damaged}");
    }
    let nowhere = r#"{"family":"Nowhere","size":20,"color":[1,2,3],"bold":false,"italic":false}"#;
    let now = start(nowhere, page(""));
    assert_eq!((now.family.as_deref(), now.size, now.color), (Some("Arial"), Some(20.), Some([1, 2, 3])));
    // Unless it's in this very file.
    let mut doc = lopdf::Document::load(sample("chrome-letter.pdf")).unwrap();
    for object in doc.objects.values_mut() {
        let Ok(font) = object.as_dict_mut() else { continue };
        for key in ["BaseFont", "FontName"] {
            if font.get(key.as_bytes()).is_ok_and(|n| n.as_name().is_ok_and(|n| n.ends_with(b"+Georgia"))) {
                font.set(key, "AAAAAA+Nowhere");
            }
        }
    }
    let now = start(nowhere, file("letter.pdf", &pdf::bytes(doc)));
    assert_eq!((now.family.as_deref(), now.size), (Some("Nowhere"), Some(20.)));
}

#[test]
fn the_tool_can_be_put_away() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding pass"))]);
    for key in ["escape", "t"] {
        s.keys("t");
        assert_eq!(picked(&mut s), Tool::AddText);
        s.keys(key);
        assert_eq!(picked(&mut s), Tool::EditText, "{key}");
    }
    for button in ["add", "edit"] {
        s.click(tool("add"));
        assert_eq!(picked(&mut s), Tool::AddText);
        s.click(tool(button));
        assert_eq!(picked(&mut s), Tool::EditText, "{button}");
    }
    // It stays while you look for the right page.
    s.keys("t");
    let list = s.thumbnail(0).center();
    s.click(list);
    s.click(s.pages().origin + by(5., 300.));
    assert_eq!((picked(&mut s), s.is_editing()), (Tool::AddText, false));
    s.click(list);
    s.keys("escape");
    assert_eq!(picked(&mut s), Tool::EditText);
    // A right click is about the text that's there.
    s.keys("t");
    let word = s.find(0, "pass").center();
    s.right_click(word);
    assert_eq!((picked(&mut s), s.is_editing()), (Tool::EditText, true));
}

#[test]
fn the_tool_leaves_other_text_alone() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boarding pass"))]);
    let word = s.find(0, "pass").center();
    let beside = s.page(0).center();
    s.move_to(beside, None);
    let without = s.shot("not-pointing");
    // Picking it ends what you were doing.
    s.click(word);
    s.type_text("x");
    s.keys("cmd-z");
    assert!(s.is_editing());
    s.click(tool("add"));
    assert!(!s.is_editing());
    s.move_to(word, None);
    assert_eq!(s.view(|v, _| v.cursor()), Some(CursorStyle::Crosshair));
    let with = s.shot("pointing");
    let around = s.find(0, "Boarding pass").dilate(px(12.));
    let is_same = |x: f32, y: f32| color(&with, around.origin + by(x, y)) == color(&without, around.origin + by(x, y));
    let (w, h) = (f32::from(around.size.width) as usize, f32::from(around.size.height) as usize);
    assert!((0..w * 2).all(|x| (0..h * 2).all(|y| is_same(x as f32 / 2., y as f32 / 2.))), "no outline");
    s.move_to(s.pages().origin + by(5., 300.), None);
    assert_eq!(s.view(|v, _| v.cursor()), None, "beside the page");
    // A click on text doesn't open it, but puts something on top.
    s.click(word);
    assert_eq!(s.editor(|e, _, _| e.text().text()), "");
}

#[test]
fn the_shortcut_is_a_letter_while_you_type() {
    let mut s = Screen::new(&[page(&at(50., 200., "Boar"))]);
    s.click_after("Boar");
    s.type_text("t");
    assert_eq!(s.lines(0), ["Boart"]);
    // The box is selected, so there's no place for a letter.
    s.keys("escape t");
    assert_eq!((picked(&mut s), s.is_editing()), (Tool::EditText, true));
    s.click(bar("size"));
    s.type_text("t");
    assert_eq!((picked(&mut s), s.is_editing()), (Tool::EditText, true));
    s.keys("escape");
    s.click(bar("font"));
    s.wait(0.5);
    s.type_text("t");
    assert_eq!((picked(&mut s), s.is_editing()), (Tool::EditText, true));
}

#[test]
fn new_boxes_stay_on_the_page() {
    let mut s = Screen::new(&[page("")]);
    let area = s.page(0);
    s.keys("t");
    let a = area.bottom_right() - by(150., 100.);
    s.drag(a, area.bottom_right() + by(60., 40.));
    spans(&mut s, a, area.bottom_right());
    s.keys("escape escape t");
    let b = area.origin + by(200., 90.);
    s.drag(b, area.origin - by(60., 40.));
    spans(&mut s, area.origin, b);
    // Letting go outside of the window counts as well.
    s.keys("escape escape t");
    s.press(area.center(), NONE, 1);
    s.move_to(area.center() + by(100., 60.), Some(MouseButton::Left));
    s.move_to(area.center() + by(150., 10.), None);
    spans(&mut s, area.center(), area.center() + by(100., 60.));
    // A short drag is a click that slipped.
    s.keys("escape escape t");
    s.drag(area.center(), area.center() + by(25., 5.));
    assert_eq!(s.editor(|e, _, _| e.text().width), None);
    assert!(is_near(s.caret().center().x, area.center().x, 1.));
}

#[test]
fn a_right_click_beside_text_offers_to_add_some() {
    let mut s = Screen::new(&[page(&at(50., 250., "Boarding pass"))]);
    let spot = s.page(0).center();
    s.right_click(spot);
    s.wait(0.5);
    s.shot("menu-add");
    s.keys("down enter");
    let caret = s.caret().center();
    assert!(is_near(caret.x, spot.x, 1.) && is_near(caret.y, spot.y, 1.), "{caret:?} {spot:?}");
    s.type_text("Seat 7A");
    assert_eq!(s.lines(0), ["Boarding pass", "Seat 7A"]);
    // Not beside the page.
    s.keys("escape escape");
    let before = s.shot("beside");
    s.right_click(s.pages().origin + by(5., 300.));
    s.wait(0.5);
    assert!(s.shot("beside") == before, "there's a menu");
}

#[test]
fn a_new_box_is_not_below_the_bar() {
    let mut s = Screen::new(&[page("")]);
    s.keys("cmd-= cmd-= cmd-=");
    let view = s.pages();
    s.scroll(view.center(), 0., -300., NONE);
    s.keys("t");
    s.click(view.origin + by(300., 12.));
    assert!(s.caret().top() > view.top() + px(40.), "{:?}", s.caret());
}

#[test]
fn tools_fit_into_a_small_window() {
    let mut s = Screen::sized(&[sample("chrome-ticket.pdf")], size(px(680.), px(420.)));
    s.shot("small-tools");
    s.keys("t");
    s.act(pdf_app::EditText);
    assert_eq!(picked(&mut s), Tool::EditText);
    s.act(pdf_app::AddText);
    assert_eq!(picked(&mut s), Tool::AddText);
}
