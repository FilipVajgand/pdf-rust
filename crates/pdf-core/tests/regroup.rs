//! Splits and joins boxes where the app has guessed wrong which letters belong together.

mod common;

use common::{PdfBuilder, bytes, editing::*, for_each_real_file};
use lopdf::dictionary;
use pdf_core::{
    Align, Color, Document, Edit, PageFonts, Source, TextBox, draw,
    kurbo::{Affine, Point, Vec2},
    layout,
};

fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET\n")
}

fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 12.0 * i as f64, text)).collect()
}

fn document(content: &str) -> Open {
    open(PdfBuilder::new().font("F1", "Helvetica").page(500.0, 400.0, content).build())
}

/// The page with other boxes in the place of some. All of them have to be from the file.
fn put(o: &Open, new: &[TextBox]) -> Document {
    let mut d = o.d.clone();
    d.replace(o.ids[0], &[], new.iter().cloned().map(Edit::Text).collect());
    d
}

/// What the lines of a box say, and where they are.
fn arranged(o: &Open, b: &TextBox) -> Vec<(String, Point)> {
    let line = |l: &pdf_core::Line| {
        let start = b.frame * Point::new(l.at.first().map_or(0.0, |at| at.x), l.baseline);
        (b.text_of(l.chars.clone()).trim_end().to_owned(), Point::new(start.x.round(), start.y.round()))
    };
    layout(b, &o.f).lines.iter().map(line).collect()
}

const PARAGRAPH: [&str; 4] = [
    "Please arrive at the airport at least two hours before",
    "your flight. The gate closes twenty minutes before the",
    "plane leaves, and Latecomers will not be let on board",
    "under any circumstances.",
];

#[test]
fn split_then_edit_one_line() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let b = o.boxed("Please");
    let parts = o.d.pages[0].split(&b);
    assert_eq!(parts.iter().map(TextBox::text).collect::<Vec<_>>(), PARAGRAPH);
    assert!(parts.iter().all(|p| p.width.is_none() && p.align == Align::Left));
    // By itself that changes nothing.
    let d = put(&o, &parts);
    assert_eq!(d.pages[0].delta(), Ok(None));
    assert_eq!(d.pages[0].boxes().len(), 4);

    let mut second = parts[1].clone();
    change(&o.f, &mut second, "twenty", "a hundred and twenty");
    assert_eq!(arranged(&o, &second).len(), 1, "it doesn't wrap");
    let new = [parts[0].clone(), second.clone(), parts[2].clone(), parts[3].clone()];
    let d = put(&o, &new);
    let picture = |d: &Document| draw(&d.pages[0], SCALE as f32, None).unwrap();
    same_outside(&picture(&o.d), &picture(&d), &d.pages[0], &[area(&parts[1], &o.f), area(&second, &o.f)]).unwrap();
    for (part, line) in new.iter().zip(&PARAGRAPH) {
        check(&o, &b, part).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
}

#[test]
fn split_keeps_what_was_typed() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let mut b = o.boxed("Please");
    change(&o.f, &mut b, "two hours", "two and a half hours");
    assert_ne!(arranged(&o, &b)[1].0, PARAGRAPH[1], "the text wraps in another way now");
    change(&o.f, &mut b, "under any circumstances.", "at all.");
    let parts = o.d.pages[0].split(&b);
    let all: Vec<_> = parts.iter().flat_map(|p| arranged(&o, p)).collect();
    let texts =
        ["Please arrive at the airport at least two and a half hours before", PARAGRAPH[1], PARAGRAPH[2], "at all."];
    let wanted =
        texts.iter().enumerate().map(|(i, text)| (text.to_string(), Point::new(72.0, 300.0 - 12.0 * i as f64)));
    assert_eq!(all, wanted.collect::<Vec<_>>());
    parts.iter().for_each(|p| assert!(check(&o, &b, p).is_ok()));
}

#[test]
fn split_after_deleting_a_line() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let mut b = o.boxed("Please");
    change(&o.f, &mut b, PARAGRAPH[1], "");
    let parts = o.d.pages[0].split(&b);
    assert_eq!(parts.iter().map(TextBox::text).collect::<Vec<_>>(), [PARAGRAPH[0], "", PARAGRAPH[2], PARAGRAPH[3]]);
    // Nothing of the deleted line comes back.
    let d = put(&o, &parts);
    assert_eq!(d.pages[0].boxes().len(), 3);
    let saved = Source::from_bytes("saved.pdf", pdf_core::to_bytes(&d).unwrap(), None).unwrap();
    assert!(!text_of(&saved, 0).contains("flight"));
}

#[test]
fn split_a_box_that_was_moved_and_styled() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let before = o.boxed("Please");
    let mut b = before.clone();
    b.frame = Affine::translate((20.0, -50.0)) * b.frame;
    b.restyle(7..13, |s| s.set_size(14.0));
    let parts = o.d.pages[0].split(&b);
    let starts: Vec<Point> = parts.iter().map(|p| arranged(&o, p)[0].1).collect();
    assert_eq!(starts, [250.0, 238.0, 226.0, 214.0].map(|y| Point::new(92.0, y)));
    let first = &parts[0];
    assert_eq!((first.styles[first.chars[8].style].size, first.styles[first.chars[0].style].size), (14.0, 10.0));
    parts.iter().for_each(|p| assert!(check(&o, &before, p).is_ok()));
    // The lines of a box with large text are boxes with large text.
    let mut large = before.clone();
    large.restyle(0..before.chars.len(), |s| s.set_size(20.0));
    let parts = o.d.pages[0].split(&large);
    assert!(parts.iter().all(|p| p.usual_size == 20.0), "{:?}", parts.iter().map(|p| p.usual_size).collect::<Vec<_>>());
}

/// Letters that the font doesn't have are drawn with another one, and still are when their line is on its own.
#[test]
fn split_text_with_a_replaced_font() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let mut b = o.boxed("Please");
    change(&o.f, &mut b, "airport", "中 airport");
    let instead = |b: &TextBox| b.chars.iter().find(|c| c.text == "中").unwrap().instead;
    assert!(instead(&b).is_some());
    let parts = o.d.pages[0].split(&b);
    assert_eq!(instead(&parts[0]), instead(&b));
    let joined = o.d.pages[0].join(&parts.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!((instead(&joined), joined.text()), (instead(&b), b.text()));
}

/// Words can be further apart than the font says.
#[test]
fn a_line_without_spaces_knows_how_wide_they_are() {
    let content = "BT /F1 10 Tf 5 Tw 72 300 Td (Gate 14 in hall B) Tj 0 -12 Td (Boarding) Tj ET";
    let o = document(content);
    let joined = o.d.pages[0].join(&[&o.boxed("Gate"), &o.boxed("Boarding")]).unwrap();
    let parts = o.d.pages[0].split(&joined);
    assert!(joined.space.is_some_and(|space| (space - 0.778).abs() < 1e-6), "{:?}", joined.space);
    assert_eq!((parts[1].text().as_str(), parts[1].space), ("Boarding", joined.space));
}

#[test]
fn split_shares_out_underlines_and_links() {
    let width = |text: &str| -> f64 {
        let o = document(&at(0.0, 100.0, text));
        o.f.text().letters.iter().map(|l| l.advance * 10.0).sum()
    };
    let (from, to) = (width("your "), width("your flight."));
    let underline = format!("{} 286.5 {} 0.6 re f\n", 72.0 + from, to - from);
    let content = lines(72.0, 300.0, &PARAGRAPH) + &underline;
    let link = |doc: &mut lopdf::Document, page: &mut lopdf::Dictionary| {
        let at = |line: f64, from: f64, to: f64| [72.0 + from, 297.0 - 12.0 * line, 72.0 + to, 308.0 - 12.0 * line];
        // One link over the ends of two lines.
        let (one, two) =
            (at(1.0, width("your flight. The gate closes "), width(PARAGRAPH[1])), at(2.0, 0.0, width("plane")));
        let corners = |[x0, y0, x1, y1]: [f64; 4]| [x0, y1, x1, y1, x0, y0, x1, y0];
        let quads: Vec<lopdf::Object> = [corners(one), corners(two)].concat().into_iter().map(Into::into).collect();
        let note = dictionary! {
            "Type" => "Annot", "Subtype" => "Link", "QuadPoints" => quads,
            "Rect" => [two[0], two[1], one[2], one[3]].map(lopdf::Object::from).to_vec(),
            "A" => dictionary! { "S" => "URI", "URI" => lopdf::Object::string_literal("https://example.com") },
        };
        let id = doc.add_object(note);
        page.set("Annots", vec![id.into()]);
    };
    let (doc, _) = PdfBuilder::new().font("F1", "Helvetica").page_with(500.0, 400.0, &content, link).finish();
    let o = open(bytes(doc));
    let b = o.boxed("Please");
    assert_eq!(b.from.as_ref().unwrap().marks.len(), 2, "{:?}", b.from.as_ref().unwrap().marks);
    let mut parts = o.d.pages[0].split(&b);
    assert_eq!(put(&o, &parts).pages[0].delta(), Ok(None));
    let marks = |p: &TextBox| p.from.as_ref().unwrap().marks.len();
    assert_eq!(parts.iter().map(marks).collect::<Vec<_>>(), [0, 2, 1, 0]);
    change(&o.f, &mut parts[1], "your", "your own");
    check(&o, &b, &parts[1]).unwrap();
    change(&o.f, &mut parts[2], "plane", "aeroplane");
    check(&o, &b, &parts[2]).unwrap();
    // Words with a new look keep their underline.
    let mut red = b.clone();
    let flight = PARAGRAPH[0].len() + 1 + "your ".len();
    red.restyle(flight..flight + "flight.".len(), |s| s.color = Color::Rgb([200, 0, 0]));
    let mut second = o.d.pages[0].split(&red).swap_remove(1);
    let style = |b: &TextBox, word: &str| b.styles[b.chars[b.text().find(word).unwrap()].style].clone();
    assert_eq!((style(&second, "flight").color, style(&second, "flight").marks.len()), (Color::Rgb([200, 0, 0]), 1));
    change(&o.f, &mut second, "your", "your own");
    check(&o, &b, &second).unwrap();
    // Together they still are one link.
    let d = put(&o, &parts);
    let saved = Source::from_bytes("saved.pdf", pdf_core::to_bytes(&d).unwrap(), None).unwrap();
    let links: usize = saved.page_text(0).notes.iter().filter(|n| n.is_link).map(|n| n.areas.len()).sum();
    assert_eq!(links, 2);
}

/// The space at the end of the first line becomes a line break. The link above it doesn't mind.
#[test]
fn a_link_with_a_space_at_its_end() {
    let content = lines(72.0, 300.0, &["www.example.com/licenses ", "This is a longer line than the one before it"]);
    let end = document(&content).f.text().letters.iter().find(|l| l.text == " ").unwrap().origin().x;
    let link = |doc: &mut lopdf::Document, page: &mut lopdf::Dictionary| {
        let area = [72.0, 297.0, end + 2.78, 308.0].map(lopdf::Object::from).to_vec();
        let id = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => area });
        page.set("Annots", vec![id.into()]);
    };
    let (doc, _) = PdfBuilder::new().font("F1", "Helvetica").page_with(500.0, 400.0, &content, link).finish();
    let o = open(bytes(doc));
    let boxes = [o.boxed("www"), o.boxed("This")];
    let joined = o.d.pages[0].join(&boxes.each_ref()).unwrap();
    assert_eq!(joined.text(), "www.example.com/licenses\nThis is a longer line than the one before it");
    assert_eq!(joined.from.as_ref().unwrap().marks.len(), 1);
    assert_eq!(put(&o, &[joined]).pages[0].delta(), Ok(None));
}

#[test]
fn join_two_boxes() {
    // The second line starts with a capital, so the app takes them for separate lines.
    let texts = ["Mind that every bag and suitcase you bring along to the", "Gate has to fit below the seat."];
    let o = document(&lines(72.0, 300.0, &texts));
    let boxes = [o.boxed("Mind"), o.boxed("Gate")];
    let mut joined = o.d.pages[0].join(&[&boxes[1], &boxes[0]]).unwrap();
    assert_eq!(joined.text(), texts.join(" "));
    let d = put(&o, &[joined.clone()]);
    assert_eq!((d.pages[0].delta(), d.pages[0].boxes().len()), (Ok(None), 1));
    change(&o.f, &mut joined, "suitcase", "heavy suitcase");
    assert_eq!(arranged(&o, &joined).len(), 2);
    assert!(
        arranged(&o, &joined)[1].0.ends_with("to the Gate has to fit below the seat."),
        "{:?}",
        arranged(&o, &joined)
    );
    check(&o, &o.d.pages[0].join(&[&boxes[0], &boxes[1]]).unwrap(), &joined).unwrap();
    // And back.
    let parts = o.d.pages[0].split(&o.d.pages[0].join(&[&boxes[0], &boxes[1]]).unwrap());
    assert_eq!(parts.iter().map(TextBox::text).collect::<Vec<_>>(), texts);
}

#[test]
fn join_pieces_of_one_line() {
    let o = document(&(at(72.0, 300.0, "Seat") + &at(150.0, 300.4, "12A") + &at(220.0, 300.0, "Window")));
    let boxes = [o.boxed("Seat"), o.boxed("12A"), o.boxed("Window")];
    let mut joined = o.d.pages[0].join(&boxes.each_ref()).unwrap();
    assert_eq!((joined.text().as_str(), joined.width), ("Seat 12A Window", None));
    assert_eq!(put(&o, &[joined.clone()]).pages[0].delta(), Ok(None));
    let before = joined.clone();
    change(&o.f, &mut joined, "Seat", "Your seat");
    check(&o, &before, &joined).unwrap();
    // The other gaps keep their size, and what's typed gets normal spaces.
    let place = |b: &TextBox, word: &str| layout(b, &o.f).lines[0].at[b.text().find(word).unwrap()];
    assert!((place(&joined, "Window").x - place(&joined, "12A").x - 70.0).abs() < 1e-6);
    assert!((place(&joined, " seat").width - 2.78).abs() < 1e-6, "{:?}", place(&joined, " seat"));
}

/// Text can be drawn twice to look bold, and the space between two words can be nothing but a gap.
#[test]
fn copies_and_gaps_come_along() {
    let twice = |x: f64, y: f64, text: &str| at(x, y, text) + &at(x + 0.3, y, text);
    let o = document(&(twice(72.0, 300.0, "Seat") + &twice(110.0, 300.0, "12A") + &at(72.0, 270.0, "Gate 14")));
    let (seat, number, gate) = (o.boxed("Seat"), o.boxed("12A"), o.boxed("Gate"));
    let before = o.d.pages[0].join(&[&seat, &number, &gate]).unwrap();
    assert_eq!(before.from.as_ref().unwrap().copies.len(), 7);
    let mut line = o.d.pages[0].join(&[&seat, &number]).unwrap();
    change(&o.f, &mut line, "12A", "12C");
    let joined = o.d.pages[0].join(&[&line, &gate]).unwrap();
    assert_eq!(joined.text(), "Seat 12C\nGate 14");
    check(&o, &before, &joined).unwrap();
    let number = |b: &TextBox| layout(b, &o.f).lines[0].at[5].x;
    assert_eq!(number(&joined), number(&before));
}

#[test]
fn text_over_other_text_stays_a_line_of_its_own() {
    let o = document(&(at(72.0, 300.0, "Boarding") + &at(80.0, 300.0, "Gate 14")));
    let joined = o.d.pages[0].join(&[&o.boxed("Boarding"), &o.boxed("Gate")]).unwrap();
    assert_eq!(joined.text(), "Boarding\nGate 14");
    assert_eq!(put(&o, &[joined]).pages[0].delta(), Ok(None));
    // None of its letters is right on top of the same one, which would count as one that's drawn twice.
    let o = document(&(at(72.0, 300.0, PARAGRAPH[0]) + &at(73.0, 300.0, "my gym")));
    let joined = o.d.pages[0].join(&[&o.boxed("Please"), &o.boxed("my gym")]).unwrap();
    assert_eq!(joined.text(), format!("{}\nmy gym", PARAGRAPH[0]));
}

/// Lines far apart aren't a paragraph, whatever they say.
#[test]
fn lines_far_apart_stay_lines() {
    let o = document(&(at(72.0, 300.0, PARAGRAPH[0]) + &at(72.0, 270.0, PARAGRAPH[1])));
    let joined = o.d.pages[0].join(&[&o.boxed("Please"), &o.boxed("your")]).unwrap();
    assert_eq!(joined.text(), PARAGRAPH[..2].join("\n"));
}

/// One line that ends early doesn't make a list of all the others.
#[test]
fn join_two_paragraphs() {
    let texts = [
        "Please arrive at the airport at least two hours before",
        "your flight.",
        "Mind that every bag and suitcase you bring along to the",
        "Gate has to fit below the seat of the passenger who sits",
        "in front of you.",
    ];
    let o = document(&lines(72.0, 300.0, &texts));
    let boxes: Vec<TextBox> = o.d.pages[0].boxes().iter().map(|b| (*b.text).clone()).collect();
    let joined = o.d.pages[0].join(&boxes.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(joined.text(), format!("{}\n{}", texts[..2].join(" "), texts[2..].join(" ")));
}

#[test]
fn join_a_line_between_two_others() {
    let o = document(&(at(72.0, 300.0, "One") + &at(72.0, 250.0, "Two of them") + &at(72.0, 200.0, "Three")));
    let around = o.d.pages[0].join(&[&o.boxed("One"), &o.boxed("Three")]).unwrap();
    assert_eq!(around.text(), "One\nThree");
    for boxes in [[&around, &o.boxed("Two")], [&o.boxed("Two"), &around]] {
        let joined = o.d.pages[0].join(&boxes).unwrap();
        assert_eq!(joined.text(), "One\nTwo of them\nThree");
    }
}

/// Lines that aren't a paragraph get wider when you type, like a line on its own.
#[test]
fn joined_lines_do_not_wrap() {
    let o = document(&lines(72.0, 300.0, &["Seat 12A", "Gate 14"]));
    let mut joined = o.d.pages[0].join(&[&o.boxed("Seat"), &o.boxed("Gate")]).unwrap();
    assert_eq!((joined.text().as_str(), joined.width), ("Seat 12A\nGate 14", None));
    assert_eq!(joined.from.as_ref().unwrap().width, None);
    let before = joined.clone();
    change(&o.f, &mut joined, "12A", "12A at the window");
    check(&o, &before, &joined).unwrap();
    assert_eq!(layout(&joined, &o.f).lines.len(), 2);
    // Text that goes on below does.
    let o = document(&lines(72.0, 300.0, &["We meet Mr. John", "Smith at gate 14"]));
    let joined = o.d.pages[0].join(&[&o.boxed("We"), &o.boxed("Smith")]).unwrap();
    assert_eq!(joined.text(), "We meet Mr. John Smith at gate 14");
    assert!(joined.width.is_some());
}

/// There's a line break between two lines, whatever was typed at the end of the first.
#[test]
fn join_after_a_typed_space_or_line_break() {
    let o = document(&lines(72.0, 300.0, &["Gate 14 in hall B", "Boarding starts at 9:40 and ends at 10:05"]));
    let boarding = o.boxed("Boarding");
    for typed in ["C", "C ", "C\n"] {
        let mut gate = o.boxed("Gate");
        change(&o.f, &mut gate, "B", typed);
        let joined = o.d.pages[0].join(&[&gate, &boarding]).unwrap();
        let said: Vec<String> = joined.text().lines().map(|line| line.trim_end().to_owned()).collect();
        assert_eq!(said, ["Gate 14 in hall C", "Boarding starts at 9:40 and ends at 10:05"], "{typed:?}");
    }
}

#[test]
fn join_keeps_what_was_typed() {
    let texts = ["Mind that every bag and suitcase you bring along to the", "Gate has to fit below the seat."];
    let o = document(&lines(72.0, 300.0, &texts));
    let (mut a, mut b) = (o.boxed("Mind"), o.boxed("Gate"));
    change(&o.f, &mut a, "bag and suitcase", "bag");
    change(&o.f, &mut b, "Gate", "Train");
    b.restyle(0..5, |s| s.set_size(12.0));
    let joined = o.d.pages[0].join(&[&a, &b]).unwrap();
    assert_eq!(joined.text(), "Mind that every bag you bring along to the Train has to fit below the seat.");
    let train = joined.text().find("Train").unwrap();
    assert_eq!(joined.styles[joined.chars[train].style].size, 12.0);
    // A space at the end of a line that goes on is the one between the two words.
    let mut other = o.boxed("Mind");
    change(&o.f, &mut other, "to the", "to our ");
    let text = o.d.pages[0].join(&[&other, &b]).unwrap().text();
    assert!(text.contains("along to our Train has"), "{text}");
    check(&o, &o.d.pages[0].join(&[&o.boxed("Mind"), &o.boxed("Gate")]).unwrap(), &joined).unwrap();
}

#[test]
fn short_lines_stay_lines() {
    let o = document(&lines(72.0, 300.0, &["John Smith", "12 Long Street in the Old Town", "Paris"]));
    let boxes = [o.boxed("John"), o.boxed("12"), o.boxed("Paris")];
    let mut joined = o.d.pages[0].join(&boxes.each_ref()).unwrap();
    assert_eq!(joined.text(), "John Smith\n12 Long Street in the Old Town\nParis");
    assert_eq!(put(&o, &[joined.clone()]).pages[0].delta(), Ok(None));
    change(&o.f, &mut joined, "John", "J.");
    let all: Vec<String> = arranged(&o, &joined).into_iter().map(|l| l.0).collect();
    assert_eq!(all, ["J. Smith", "12 Long Street in the Old Town", "Paris"]);
}

#[test]
fn join_where_the_first_one_is() {
    let o = document(&lines(72.0, 300.0, &["John Smith", "12 Long Street in the Old Town"]));
    let (mut a, b) = (o.boxed("John"), o.boxed("12"));
    a.frame = Affine::translate(Vec2::new(30.0, 40.0)) * a.frame;
    let joined = o.d.pages[0].join(&[&a, &b]).unwrap();
    assert_eq!(
        arranged(&o, &joined).iter().map(|l| l.1).collect::<Vec<_>>(),
        [Point::new(102.0, 340.0), Point::new(102.0, 328.0)]
    );
}

/// A box that was added on the page, in the style of another one.
fn added(o: &Open, like: &TextBox, x: f64, y: f64, text: &str) -> TextBox {
    let style = pdf_core::Style { copies: vec![], ..like.styles[0].clone() };
    let mut b = TextBox::new(Affine::translate((x, y)) * Affine::FLIP_Y, style, None);
    o.f.type_in(&mut b, 0..0, text, None);
    b
}

#[test]
fn join_added_text() {
    let o = document(&at(72.0, 300.0, "Boarding at"));
    let old = o.boxed("Boarding");
    let (beside, below) = (added(&o, &old, 130.0, 300.0, "gate 14"), added(&o, &old, 72.0, 280.0, "Be on time"));
    let joined = o.d.pages[0].join(&[&below, &old, &beside]).unwrap();
    assert_eq!(joined.text(), "Boarding at gate 14\nBe on time");
    // Above it, with a look of its own. The text from the file stays where it is.
    let mut above = added(&o, &old, 72.0, 330.0, "Notice 中");
    above.restyle(0..8, |s| s.color = Color::Rgb([200, 0, 0]));
    let joined = o.d.pages[0].join(&[&beside, &old, &above]).unwrap();
    let place = |x: f64, y: f64| Point::new(x, y);
    assert_eq!(
        arranged(&o, &joined),
        [("Notice 中".to_owned(), place(72.0, 288.0 + 24.0)), ("Boarding at gate 14".to_owned(), place(72.0, 300.0))]
    );
    let looks = |b: &TextBox, i: usize| (b.styles[b.chars[i].style].color, b.chars[i].instead);
    assert!((0..8).all(|i| looks(&joined, i) == looks(&above, i)) && looks(&joined, 7).1.is_some());
    assert_eq!(looks(&joined, joined.chars.len() - 1), looks(&old, 0));
    // One line starts where its first text did.
    let before = added(&o, &old, 40.0, 300.5, "Now:");
    let joined = o.d.pages[0].join(&[&old, &beside, &before]).unwrap();
    assert_eq!(arranged(&o, &joined), [("Now: Boarding at gate 14".to_owned(), place(40.0, 300.0))]);
    // The first line stays where it is, also below another one that's now in front of it.
    let two = added(&o, &old, 40.0, 300.0, "Now:\n9:40");
    let joined = o.d.pages[0].join(&[&old, &two]).unwrap();
    let lines = arranged(&o, &joined);
    assert_eq!(lines, [("Now:".to_owned(), place(40.0, 312.0)), ("9:40 Boarding at".to_owned(), place(40.0, 300.0))]);
    // A space at the end is no line of its own.
    let mut spaced = old.clone();
    change(&o.f, &mut spaced, "at", "at ");
    let joined = o.d.pages[0].join(&[&spaced, &below]).unwrap();
    let said: Vec<String> = arranged(&o, &joined).into_iter().map(|line| line.0).collect();
    assert_eq!(said, ["Boarding at", "Be on time"]);
}

/// The lines below stay where they are when something gets in front of the first one.
#[test]
fn join_text_in_front_of_a_paragraph() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let old = o.boxed("Please");
    let joined = o.d.pages[0].join(&[&old, &added(&o, &old, 40.0, 300.0, "Note:")]).unwrap();
    let lines = arranged(&o, &joined);
    assert!(lines[0].0.starts_with("Note: Please arrive"), "{lines:?}");
    assert!(lines.iter().all(|line| line.1.x == 72.0), "{lines:?}");
}

#[test]
fn join_only_added_text() {
    let o = document(&at(72.0, 300.0, "Boarding at"));
    let old = o.boxed("Boarding");
    let (name, value) = (added(&o, &old, 50.0, 200.0, "Name:"), added(&o, &old, 100.0, 200.1, "Jane"));
    let below = added(&o, &old, 50.0, 180.0, "Seat 12A");
    let place = |y: f64| Point::new(50.0, y);
    for boxes in [[&name, &value, &below], [&below, &value, &name]] {
        let joined = o.d.pages[0].join(&boxes).unwrap();
        assert_eq!(joined.from, None);
        let lines = arranged(&o, &joined);
        assert_eq!(lines, [("Name: Jane".to_owned(), place(200.0)), ("Seat 12A".to_owned(), place(188.0))]);
    }
}

/// Added text between two lines of a box gets a line of its own.
#[test]
fn join_added_text_between_lines() {
    let o = document(&lines(72.0, 300.0, &PARAGRAPH));
    let old = o.boxed("Please");
    let (one, two) = (added(&o, &old, 72.0, 294.0, "Or call"), added(&o, &old, 150.0, 294.0, "us."));
    let last = added(&o, &old, 72.0, 291.0 + 1.0, "Any time");
    let joined = o.d.pages[0].join(&[&two, &old, &one]).unwrap();
    let rest = PARAGRAPH[1..].join(" ");
    assert_eq!(joined.text(), format!("{}\nOr call us.\n{rest}", PARAGRAPH[0]));
    let joined = o.d.pages[0].join(&[&last, &old]).unwrap();
    assert_eq!(joined.text(), format!("{}\nAny time\n{rest}", PARAGRAPH[0]));
    // Where there's a line break already, it's still only one.
    let o = document(&(at(72.0, 300.0, "Seat 12A") + &at(72.0, 260.0, "Gate 14")));
    let both = o.d.pages[0].join(&[&o.boxed("Seat"), &o.boxed("Gate")]).unwrap();
    let texts = [added(&o, &both, 72.0, 270.0, "at nine"), added(&o, &both, 72.0, 285.0, "Boarding")];
    let joined = o.d.pages[0].join(&[&texts[0], &both, &texts[1]]).unwrap();
    assert_eq!(joined.text(), "Seat 12A\nBoarding\nat nine\nGate 14");
}

#[test]
fn only_text_in_the_same_direction_can_be_joined() {
    let o = document(&(at(72.0, 300.0, "Seat") + "BT /F1 10 Tf 0 1 -1 0 200 200 Tm (Stub) Tj ET"));
    assert_eq!(o.d.pages[0].join(&[&o.boxed("Seat"), &o.boxed("Stub")]), None);
    assert_eq!(o.d.pages[0].join(&[&o.boxed("Seat")]), None);
    assert!(o.d.pages[0].split(&o.boxed("Seat")).is_empty());
}

/// Splits and joins boxes of real files at random. That alone must not change anything, and typing into the
/// result has to work like in any other box.
#[test]
fn real_files_can_be_regrouped() {
    for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |n| n.parse().unwrap());
        let mut dice = common::Dice(source.page_ids.len() as u64 + 3 + 1000 * number("SEED", 0));
        for _ in 0..number("EDITS", 2) {
            let index = dice.roll(source.page_ids.len());
            let mut d = Document::default();
            let ids = d.insert(0, &source);
            let o = Open { d: d.only(&[ids[index]]), ids: vec![ids[index]], f: PageFonts::new(&source, index) };
            let page = o.d.pages[0].clone();
            let boxes = page.boxes();
            if boxes.is_empty() || o.f.text().letters.len() > 20_000 {
                continue;
            }
            let first = dice.roll(boxes.len());
            let here = |what: &str| format!("page {index}, {what} {:?}", boxes[first].text.text());
            let old: Vec<TextBox> = if dice.roll(2) == 0 {
                page.split(&boxes[first].text)
            } else {
                let some: Vec<&TextBox> = boxes[first..].iter().take(2 + dice.roll(3)).map(|b| &*b.text).collect();
                page.join(&some).into_iter().collect()
            };
            if old.is_empty() {
                continue;
            }
            if put(&o, &old).pages[0].delta() != Ok(None) {
                return Err(here("a change by only regrouping"));
            }
            let mut b = dice.pick(&old).clone();
            let before = b.clone();
            let start = dice.roll(b.chars.len() + 1);
            let end = (start + dice.roll(4)).min(b.chars.len());
            let text = ["2", "12 December", "a longer text, "][dice.roll(3)];
            o.f.type_in(&mut b, start..end, text, None);
            check(&o, &before, &b)
                .map_err(|e| format!("{e}; {text:?} at {start}..{end} in {:?}, {}", before.text(), here("from")))?;
        }
        Ok(())
    });
}
