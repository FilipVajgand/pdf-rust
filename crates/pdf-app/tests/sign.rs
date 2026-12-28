//! Signatures: drawn or imported once, and then kept for the next time.

mod common;

use common::{pdf::simple, *};
use gpui::*;
use pdf_core::What;
use std::{
    path::{Path, PathBuf},
    prelude::v1::test,
};

/// Where things are in the dialog for a new signature.
fn dialog(name: &str) -> Point<Pixels> {
    let (x, y) = match name {
        "paper" => (550., 207.),
        "import" => (367., 327.),
        "clear" => (655., 327.),
        "cancel" => (716., 327.),
        "use" => (772., 327.),
        _ => panic!("no {name:?}"),
    };
    point(px(x), px(y))
}

/// The middle of a signature in the list below the button, or of the button that deletes it.
fn kept(n: usize) -> Point<Pixels> {
    tool("sign") + point(px(81.), px(61. + 78. * n as f32))
}

fn trash(n: usize) -> Point<Pixels> {
    kept(n) + point(px(112.), px(0.))
}

/// "New signature…" below this many others.
fn another(count: usize) -> Point<Pixels> {
    kept(count) - point(px(0.), px(26.))
}

fn empty_folder() -> PathBuf {
    let folder = file("x", b"").parent().unwrap().join("kept");
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// A window of an app that has just been started, and keeps its things in this folder.
fn started(content: &str, folder: &Path) -> Screen {
    let mut s = Screen::new(&[page(content)]);
    s.cx.update(|cx| pdf_app::keep_in(folder.to_owned(), cx));
    s
}

fn sign(s: &mut Screen) {
    s.click(tool("sign"));
    s.wait(1.);
}

/// Draws two lines, like a signature.
fn draw(s: &mut Screen) {
    let middle = dialog("paper");
    let by = |x: f32, y: f32| middle + point(px(x), px(y));
    s.press(by(-120., 20.), NONE, 1);
    for i in 0..=48 {
        let angle = i as f32 / 4.;
        s.move_to(by(-120. + 4. * i as f32, 20. - 30. * angle.sin()), Some(MouseButton::Left));
    }
    s.release(by(72., 35.), NONE, 1);
    s.drag(by(90., -20.), by(120., 30.));
}

fn files(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder.join("signatures")).into_iter().flatten();
    let mut names: Vec<String> = entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn signature_is_reused_after_restart() {
    let folder = empty_folder();
    let mut s = started("0 0 1 rg 0 0 400 300 re f", &folder);
    sign(&mut s);
    s.shot("new-signature");
    draw(&mut s);
    s.shot("signature-drawn");
    s.click(dialog("use"));
    s.wait(1.);
    let first = s.items(0)[0].clone();
    let What::Ink(ink) = &first.what else { panic!("it isn't a drawing") };
    assert_eq!(ink.strokes.len(), 2);
    let place = s.place(0, 0);
    let middle = s.page(0).center();
    assert!(is_near(place.center().x, middle.x, 1.) && is_near(place.center().y, middle.y, 1.), "{place:?}");
    // About as large as a signature. The page is shown at 1.6 times its size.
    let (width, height) = (f32::from(place.size.width) / 1.6, f32::from(place.size.height) / 1.6);
    assert!(width < 161. && height < 61. && (width > 159. || height > 59.), "{width} {height}");
    let shot = s.shot("signed");
    assert_eq!(color(&shot, middle + point(px(0.), px(-60.))), BLUE);
    assert!(shot.pixels().filter(|p| p.0[..3] == [0, 0, 0]).count() > 500, "the ink is there");
    // It can be moved or deleted right away.
    assert!(s.is_holding());
    s.keys("backspace");
    assert_eq!(s.items(0).len(), 0);
    assert_eq!(files(&folder), ["1.json"]);

    let mut s = started("", &folder);
    sign(&mut s);
    s.shot("signatures");
    s.click(kept(0));
    s.wait(1.);
    assert_eq!(s.items(0), [first]);
    s.shot("signed-again");
    assert!(s.is_holding());
    s.keys("backspace");
    assert_eq!(s.items(0).len(), 0);
    assert_eq!(files(&folder), ["1.json"], "it's kept once");
}

#[test]
fn clear_and_cancel() {
    let folder = empty_folder();
    let mut s = started("", &folder);
    sign(&mut s);
    // There's nothing to use yet, so the paper stays.
    s.click(dialog("use"));
    s.keys("enter");
    s.wait(1.);
    draw(&mut s);
    let on_line = dialog("paper") + point(px(105.), px(5.));
    assert_eq!(color(&s.shot("signature-drawn"), on_line), [0; 3]);
    s.click(dialog("clear"));
    assert_eq!(color(&s.shot("signature-cleared"), on_line), [255; 3]);
    s.click(dialog("use"));
    assert_eq!(s.items(0).len(), 0);
    draw(&mut s);
    // A click beside the dialog doesn't throw the drawing away.
    s.click(dialog("paper") + point(px(0.), px(300.)));
    s.wait(1.);
    assert_eq!(color(&s.shot("signature-stays"), on_line), [0; 3]);
    s.click(dialog("cancel"));
    s.wait(1.);
    assert_eq!((s.items(0).len(), files(&folder).len()), (0, 0));
    // The next one starts on empty paper.
    sign(&mut s);
    s.click(dialog("use"));
    assert_eq!(s.items(0).len(), 0);
    draw(&mut s);
    s.keys("escape");
    s.wait(1.);
    assert_eq!((s.items(0).len(), files(&folder).len()), (0, 0));
    sign(&mut s);
    draw(&mut s);
    s.keys("enter");
    s.wait(1.);
    assert_eq!((s.items(0).len(), files(&folder).len()), (1, 1));
}

#[test]
fn a_line_ends_at_the_edge_of_the_paper() {
    let mut s = started("", &empty_folder());
    sign(&mut s);
    let middle = dialog("paper");
    s.press(middle, NONE, 1);
    s.move_to(middle + point(px(700.), px(0.)), Some(MouseButton::Left));
    s.move_to(middle + point(px(20.), px(40.)), Some(MouseButton::Left));
    // It was released outside of the window, where nobody saw it.
    s.move_to(middle + point(px(20.), px(60.)), None);
    s.move_to(middle + point(px(90.), px(60.)), None);
    // A press beside the paper doesn't go on with the line.
    s.press(middle - point(px(0.), px(120.)), NONE, 1);
    s.move_to(middle, Some(MouseButton::Left));
    s.release(middle, NONE, 1);
    s.shot("signature-edge");
    s.click(dialog("use"));
    s.wait(1.);
    let What::Ink(ink) = s.items(0)[0].what.clone() else { panic!("it isn't a drawing") };
    assert_eq!(ink.strokes.iter().map(Vec::len).collect::<Vec<_>>(), [3]);
    let width = ink.strokes[0][1].x - ink.strokes[0][0].x;
    assert!((200. ..250.).contains(&width), "{width}");
}

/// Dark blue lines on grey paper.
fn photo(name: &str) -> PathBuf {
    let ink = |x: u32, y: u32| (100..300).contains(&x) && (90..100).contains(&y) || (190..200).contains(&x) && y > 60;
    let color = |x, y| if ink(x, y) && y < 140 { [20, 30, 110, 255] } else { [205, 204, 200, 255] };
    png(name, image::RgbaImage::from_fn(400, 200, |x, y| color(x, y).into()))
}

#[test]
fn an_imported_signature_loses_its_paper() {
    let folder = empty_folder();
    let mut s = started("0 0 1 rg 0 0 400 300 re f", &folder);
    s.choose_files(vec![photo("photo.png")]);
    sign(&mut s);
    s.click(dialog("import"));
    s.wait(1.);
    let place = s.place(0, 0);
    let shot = s.shot("imported");
    let corner = place.origin + point(px(8.), px(8.));
    assert_eq!(color(&shot, corner), BLUE, "the page is seen through it");
    // Where the two lines cross.
    let [r, g, b] = color(&shot, place.origin + point(place.size.width * 0.475, place.size.height * 0.44));
    assert!(r < 60 && g < 60 && b < 190, "{r} {g} {b}");
    assert_eq!(files(&folder), ["1.png"]);
    // Next time, it's in the list.
    let mut s = started("", &folder);
    sign(&mut s);
    s.click(kept(0));
    s.wait(1.);
    assert!(matches!(s.items(0)[0].what, What::Picture(_)));
    assert!(is_near(s.place(0, 0).size.width, place.size.width, 1.));
}

#[test]
fn only_pictures_can_be_imported() {
    let folder = empty_folder();
    let mut s = started("", &folder);
    s.choose_files(vec![file("ticket.pdf", &simple("A", 1))]);
    sign(&mut s);
    s.click(dialog("import"));
    s.wait(1.);
    let said = s.question().unwrap();
    assert!(said.contains("“ticket.pdf”") && said.contains("PNG or JPEG"), "{said}");
    s.answer("OK");
    // Phones take photos like this.
    s.choose_files(vec![file("photo.heic", b"\0\0\0\x24ftypheic\0\0\0\0mif1")]);
    s.click(dialog("import"));
    s.wait(1.);
    assert!(s.question().unwrap().contains("Preview"));
    s.answer("OK");
    // The dialog is still there.
    draw(&mut s);
    s.click(dialog("use"));
    s.wait(1.);
    assert_eq!(s.items(0).len(), 1);
}

#[test]
fn several_signatures() {
    let folder = empty_folder();
    let mut s = started("", &folder);
    sign(&mut s);
    draw(&mut s);
    s.click(dialog("use"));
    s.wait(1.);
    // Another one, below the first.
    s.choose_files(vec![photo("photo.png")]);
    sign(&mut s);
    s.shot("one-signature");
    s.click(another(1));
    s.wait(1.);
    s.click(dialog("import"));
    s.wait(1.);
    assert_eq!(files(&folder), ["1.json", "2.png"]);
    assert_eq!(s.items(0).len(), 2);
    sign(&mut s);
    s.shot("two-signatures");
    // Deleting asks first.
    s.click(trash(0));
    assert!(s.question().unwrap().contains("Delete this signature?"));
    s.answer("Cancel");
    assert_eq!(files(&folder), ["1.json", "2.png"]);
    s.click(trash(0));
    s.answer("Delete");
    assert_eq!(files(&folder), ["2.png"]);
    assert_eq!(s.items(0).len(), 2, "the ones on pages stay");
    // The other one is the first now, and a new one doesn't take its name.
    s.click(kept(0));
    s.wait(1.);
    assert!(matches!(s.items(0)[2].what, What::Picture(_)));
    sign(&mut s);
    s.click(another(1));
    s.wait(1.);
    draw(&mut s);
    s.click(dialog("use"));
    assert_eq!(files(&folder), ["2.png", "3.json"]);
}

/// Deleting can't be undone, so it has to be the one that the question was about.
#[test]
fn a_signature_is_deleted_only_once() {
    let folder = empty_folder();
    std::fs::create_dir_all(folder.join("signatures")).unwrap();
    for (name, color) in [("1.png", RED), ("2.png", BLUE), ("3.png", RED)] {
        std::fs::copy(picture(name, 40, 20, color), folder.join("signatures").join(name)).unwrap();
    }
    let mut s = started("", &folder);
    let first = s.here();
    sign(&mut s);
    s.click(trash(0));
    let question = s.set_aside();
    // Meanwhile in another window.
    s.open_window(page(""));
    sign(&mut s);
    s.click(trash(0));
    s.answer("Delete");
    assert_eq!(files(&folder), ["2.png", "3.png"]);
    s.go_to(&first);
    s.come_back_to(question);
    s.answer("Delete");
    assert_eq!(files(&folder), ["2.png", "3.png"]);
}

#[test]
fn damaged_files_are_skipped() {
    let folder = empty_folder();
    let signatures = folder.join("signatures");
    std::fs::create_dir_all(&signatures).unwrap();
    let line = |a: &str, b: &str| format!(r#"{{"strokes":[[[{a},1],[{b},50]]],"width":2,"color":[0,0,0]}}"#);
    for (name, content) in [
        ("1.json", "{".into()),
        ("2.json", r#"{"strokes":[],"width":2,"color":[0,0,0]}"#.into()),
        ("3.json", line("1e38", "0")),
        ("4.png", "hello".into()),
        ("5.json", line("0", "120")),
        ("notes.txt", "hello".into()),
        (".DS_Store", "".into()),
    ] {
        std::fs::write(signatures.join(name), content).unwrap();
    }
    let mut s = started("", &folder);
    sign(&mut s);
    s.click(kept(0));
    s.wait(1.);
    let What::Ink(ink) = s.items(0)[0].what.clone() else { panic!("it isn't a drawing") };
    assert!(is_near(px(ink.strokes[0][1].x as f32), px(121.), 1.), "{:?}", ink.strokes);
}

#[test]
fn a_signature_goes_to_the_page_you_look_at() {
    let folder = empty_folder();
    let mut s = Screen::new(&[file("a.pdf", &simple("A", 3))]);
    s.cx.update(|cx| pdf_app::keep_in(folder, cx));
    let way = s.page(2).center() - s.pages().center();
    s.scroll(s.pages().center(), 0., -f32::from(way.y), NONE);
    sign(&mut s);
    draw(&mut s);
    s.click(dialog("use"));
    s.wait(1.);
    assert_eq!((0..3).map(|n| s.items(n).len()).collect::<Vec<_>>(), [0, 0, 1]);
    let (place, pages) = (s.place(2, 0), s.pages());
    assert!(place.top() > pages.top() && place.bottom() < pages.bottom());
}

#[test]
fn the_menu_signs_too() {
    let mut s = started("", &empty_folder());
    s.act(pdf_app::Sign);
    s.wait(1.);
    draw(&mut s);
    s.click(dialog("use"));
    s.wait(1.);
    assert_eq!(s.items(0).len(), 1);
    s.act(pdf_app::Sign);
    s.wait(1.);
    s.click(kept(0));
    s.wait(1.);
    assert_eq!(s.items(0).len(), 2);
    // Without a page, there's nothing to sign.
    let mut s = Screen::new(&[]);
    s.act(pdf_app::Sign);
    s.wait(1.);
    s.shot("nothing-to-sign");
}

#[test]
fn a_long_list_can_be_scrolled() {
    let folder = empty_folder();
    let signatures = folder.join("signatures");
    std::fs::create_dir_all(&signatures).unwrap();
    for n in 1..=12 {
        let line = format!(r#"{{"strokes":[[[0,0],[{},20]]],"width":2,"color":[0,0,0]}}"#, 20 * n);
        std::fs::write(signatures.join(format!("{n}.json")), line).unwrap();
    }
    let mut s = started("", &folder);
    sign(&mut s);
    s.shot("many-signatures");
    s.scroll(kept(2), 0., -2000., NONE);
    s.shot("many-signatures-scrolled");
    // "New signature…" is at the end, and the last one is above it.
    s.click(point(kept(0).x, px(760. - 44. - 26. - 52.)));
    s.wait(1.);
    let width = s.items(0)[0].size.width;
    assert!(is_near(px(width as f32), px(242.), 1.), "{width}");
}
