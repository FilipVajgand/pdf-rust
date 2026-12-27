//! Where the caret stands, what a click hits, and which boxes a page has.

mod common;

use common::{
    PdfBuilder, bytes,
    editing::{Open, change, open, page, sample},
    to_unicode,
};
use pdf_core::{
    Align, Caret, Edit, Layout, TextBox,
    kurbo::{Affine, Point},
    layout,
};

fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET\n")
}

fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 12.0 * i as f64, text)).collect()
}

const PARAGRAPH: [&str; 3] = ["Please arrive at the airport at", "least two hours before your", "flight leaves."];

fn start(index: usize) -> Caret {
    Caret { index, at_end: false }
}

fn arrange(o: &Open, b: &TextBox) -> Layout {
    layout(b, &o.f)
}

/// The middle of the caret.
fn stands(l: &Layout, b: &TextBox, index: usize) -> Point {
    l.caret(b, start(index)).center()
}

#[test]
fn caret_stands_between_letters() {
    let o = page(&at(50.0, 100.0, "1 December"));
    let b = o.boxed("1");
    let l = arrange(&o, &b);
    let letters = &o.f.text().letters;
    for (i, letter) in letters.iter().enumerate() {
        let caret = l.caret(&b, start(i));
        assert!((b.frame * Point::new(caret.x0, 0.0) - letter.origin()).hypot() < 1e-6);
        assert_eq!(caret.width(), 0.0);
        // It's as tall as the letters: from above "D" to below the line.
        assert!(caret.y0 < -7.2 && caret.y0 > -9.0 && caret.y1 > 1.5 && caret.y1 < 4.0);
    }
    assert!((l.caret(&b, start(10)).x0 - l.bounds.x1).abs() < 1e-6);
}

#[test]
fn caret_is_as_tall_as_the_letter_in_front() {
    let o = page("BT /F1 10 Tf 50 100 Td (small ) Tj /F1 20 Tf (large) Tj ET");
    let b = o.boxed("small");
    let l = arrange(&o, &b);
    let height = |i: usize| l.caret(&b, start(i)).height();
    assert!((height(8) - 2.0 * height(3)).abs() < 1e-6);
    assert_eq!(height(0), height(3));
}

#[test]
fn a_click_goes_to_the_nearest_place() {
    let o = page(&at(50.0, 100.0, "1 December"));
    let b = o.boxed("1");
    let l = arrange(&o, &b);
    for i in 0..=10 {
        assert_eq!(l.nearest(&b, stands(&l, &b, i)), start(i));
    }
    let d = l.lines[0].at[2];
    assert_eq!(l.nearest(&b, Point::new(d.x + 0.4 * d.width, -3.0)), start(2));
    assert_eq!(l.nearest(&b, Point::new(d.x + 0.6 * d.width, -3.0)), start(3));
    assert_eq!(l.nearest(&b, Point::new(-50.0, -300.0)), start(0));
    assert_eq!(l.nearest(&b, Point::new(500.0, 300.0)), start(10));
    // For a double click, what counts is the letter below the pointer.
    assert_eq!(l.char_at(Point::new(d.x + 0.9 * d.width, -3.0)), Some(2));
    assert_eq!(l.char_at(Point::new(500.0, 0.0)), Some(9));
}

#[test]
fn every_place_in_a_paragraph_can_be_clicked() {
    let o = page(&lines(72.0, 170.0, &PARAGRAPH));
    let b = o.boxed("Please");
    let l = arrange(&o, &b);
    assert_eq!(l.lines.len(), 3);
    for i in 0..=b.chars.len() {
        assert_eq!(l.nearest(&b, stands(&l, &b, i)), start(i), "place {i}");
    }
    // The space at which a line was wrapped can't be seen, so the end of the line is in front of it.
    let end = PARAGRAPH[0].len();
    assert_eq!(l.nearest(&b, Point::new(400.0, l.lines[0].baseline)), start(end));
    assert_eq!((l.line_of(start(end)), l.line_of(start(end + 1))), (0, 1));
}

#[test]
fn a_line_can_end_without_a_space() {
    let o = page(&at(50.0, 100.0, "well-known"));
    let mut b = o.boxed("well");
    b.width = Some(30.0);
    let l = arrange(&o, &b);
    assert_eq!(l.lines.len(), 2);
    // Behind the hyphen and in front of "known" are the same place in the text.
    let end = l.nearest(&b, Point::new(100.0, l.lines[0].baseline));
    assert_eq!(end, Caret { index: 5, at_end: true });
    assert_eq!((l.line_of(end), l.line_of(start(5))), (0, 1));
    assert!(l.caret(&b, end).x0 > 15.0 && l.caret(&b, start(5)).x0 == 0.0);
    assert_eq!(l.nearest(&b, Point::new(-10.0, l.lines[1].baseline)), start(5));
    // Elsewhere it makes no difference.
    assert_eq!(l.caret(&b, Caret { index: 3, at_end: true }), l.caret(&b, start(3)));
}

#[test]
fn empty_lines_have_a_place_too() {
    let o = page(&at(50.0, 100.0, "one"));
    for align in [Align::Left, Align::Center, Align::Right] {
        let mut b = o.boxed("one");
        b.set_align(align, &o.f);
        b.replace(3..3, "\n\ntwo", None);
        let l = arrange(&o, &b);
        for i in 0..=b.chars.len() {
            assert_eq!(l.nearest(&b, stands(&l, &b, i)), start(i), "{align:?} {i}");
        }
        assert_eq!(l.caret(&b, start(4)).x0, 0.0);
    }
    let empty = TextBox::new(Affine::IDENTITY, o.boxed("one").styles[0].clone(), None);
    let caret = layout(&empty, &o.f).caret(&empty, start(0));
    assert!(caret.x0 == 0.0 && caret.height() > 9.0);
}

#[test]
fn selected_letters_are_covered() {
    let o = page(&lines(72.0, 170.0, &PARAGRAPH));
    let mut b = o.boxed("Please");
    let l = arrange(&o, &b);
    assert_eq!(l.selection(&b, 3..3), []);
    let x = |i: usize| l.caret(&b, start(i)).x0;
    let [one] = l.selection(&b, 7..13)[..] else { panic!("one line") };
    assert!((one.x0 - x(7)).abs() < 1e-6 && (one.x1 - x(13)).abs() < 1e-6);
    assert!(one.y0 <= l.lines[0].baseline - 8.0 && one.y1 >= l.lines[0].baseline + 2.0);
    // Over several lines there's no gap in between.
    let end = b.chars.len();
    let all = l.selection(&b, 0..end);
    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|two| two[0].y1 == two[1].y0));
    assert!((all[2].x1 - x(end)).abs() < 1e-6);
    // An empty line shows that it's selected.
    b.replace(end..end, "\n\n", None);
    let l = arrange(&o, &b);
    let [last, empty] = l.selection(&b, end..end + 2)[..] else { panic!("two lines") };
    assert!(last.width() > 1.0 && empty.width() > 1.0);
}

#[test]
fn hyphens_of_split_words_are_skipped() {
    let texts = ["Your flight was changed and under-", "standing this takes some time, so", "please read all of it."];
    let o = page(&lines(72.0, 170.0, &texts));
    let mut b = o.boxed("Your");
    let hyphen = b.chars.iter().position(|c| c.soft).unwrap();
    // The hyphen isn't a letter that you can stand behind on its own.
    assert_eq!((b.after(hyphen - 1), b.after(hyphen)), (hyphen, hyphen + 2));
    assert_eq!((b.before(hyphen + 2), b.before(hyphen + 1)), (hyphen + 1, hyphen - 1));
    assert_eq!((b.before(0), b.after(b.chars.len())), (0, b.chars.len()));
    // Also when the word is on one line.
    b.width = None;
    assert_eq!(arrange(&o, &b).lines.len(), 1);
    assert_eq!(b.text_of(b.word_around(hyphen + 2)), "understanding");
}

#[test]
fn words_start_and_end() {
    let o = page(&at(50.0, 100.0, "On 12 December,  Anna's friend"));
    let b = o.boxed("On");
    let forward: Vec<usize> = (0..).scan(0, |i, _| Some(std::mem::replace(i, b.word_end(*i)))).take(8).collect();
    assert_eq!(forward, [0, 2, 5, 14, 23, 30, 30, 30]);
    let back: Vec<usize> = (0..).scan(30, |i, _| Some(std::mem::replace(i, b.word_start(*i)))).take(7).collect();
    assert_eq!(back, [30, 24, 17, 6, 3, 0, 0]);
    let around = |i: usize| b.text_of(b.word_around(i));
    assert_eq!([4, 7, 14, 15, 20].map(around), ["12", "December", ",", "  ", "Anna's"]);
    assert_eq!(around(29), "friend");
    let empty = TextBox::new(Affine::IDENTITY, b.styles[0].clone(), None);
    assert_eq!((empty.word_start(0), empty.word_end(0), empty.word_around(0)), (0, 0, 0..0));
}

/// The text of each box and which change it is.
fn listed(o: &Open) -> Vec<(Option<usize>, String)> {
    o.d.pages[0].boxes().iter().map(|b| (b.slot, b.text.text())).collect()
}

#[test]
fn page_lists_its_boxes_as_they_are_now() {
    let mut o = page(&[at(50.0, 100.0, "One"), at(50.0, 60.0, "Two"), at(50.0, 20.0, "Three")].concat());
    let text = |s: &str| s.to_owned();
    assert_eq!(listed(&o), [(None, text("One")), (None, text("Two")), (None, text("Three"))]);
    let mut b = o.boxed("Two");
    change(&o.f, &mut b, "Two", "2");
    o.d = o.put(&b);
    assert_eq!(listed(&o), [(None, text("One")), (None, text("Three")), (Some(0), text("2"))]);
    // Added ones are there as well, and those without any text aren't.
    let style = b.styles[0].clone();
    let mut new = TextBox::new(Affine::new([1.0, 0.0, 0.0, -1.0, 150.0, 100.0]), style, None);
    new.replace(0..0, "New", None);
    o.d.set_edit(o.ids[0], None, Some(Edit::Text(new)));
    b.replace(0..1, " ", None);
    o.d.set_edit(o.ids[0], Some(0), Some(Edit::Text(b)));
    assert_eq!(listed(&o), [(None, text("One")), (None, text("Three")), (Some(1), text("New"))]);
}

#[test]
fn boxes_have_their_outline() {
    let o = open(sample("chrome-ticket.pdf"));
    let boxes = o.d.pages[0].boxes();
    assert!(boxes.len() > 5);
    for b in &boxes {
        assert_eq!(b.bounds, layout(&b.text, &o.f).bounds);
    }
}

/// Changes a box, and says whether it's in the way then.
fn in_the_way(o: &Open, start: &str, f: impl FnOnce(&mut TextBox)) -> bool {
    let mut b = o.boxed(start);
    f(&mut b);
    let mut others = o.d.pages[0].boxes();
    others.retain(|other| !other.text.text().starts_with(start));
    o.d.pages[0].is_in_the_way(&b, &arrange(o, &b), &others)
}

#[test]
fn a_box_over_other_text_is_in_the_way() {
    let o = page(&[at(50.0, 100.0, "1 December"), at(125.0, 100.0, "Paris"), at(50.0, 80.0, "Terminal")].concat());
    assert_eq!(o.d.pages[0].boxes().len(), 3);
    assert!(!in_the_way(&o, "1 Dec", |_| {}));
    assert!(!in_the_way(&o, "1 Dec", |b| change(&o.f, b, "1", "12")));
    assert!(in_the_way(&o, "1 Dec", |b| change(&o.f, b, "1", "12 and 13")));
    // A line below only matters if it's really there.
    assert!(!in_the_way(&o, "1 Dec", |b| change(&o.f, b, "1 December", "3 May\n")));
    assert!(in_the_way(&o, "1 Dec", |b| change(&o.f, b, "1 December", "3 May\n\nor June")));
    // Being moved there counts too, and so does text that's turned.
    assert!(in_the_way(&o, "Term", |b| b.frame = Affine::translate((0.0, 19.0)) * b.frame));
    assert!(!in_the_way(&o, "Term", |b| b.frame = Affine::translate((0.0, 8.0)) * b.frame));
    assert!(in_the_way(&o, "Term", |b| b.frame *= Affine::rotate(-1.0)));
}

#[test]
fn a_box_past_the_edge_is_in_the_way() {
    let o = page(&at(435.0, 100.0, "1 December"));
    assert!(!in_the_way(&o, "1", |_| {}));
    assert!(!in_the_way(&o, "1", |b| change(&o.f, b, "1", "12")));
    assert!(in_the_way(&o, "1", |b| change(&o.f, b, "1", "12 and 13")));
    assert!(in_the_way(&o, "1", |b| b.frame = Affine::translate((0.0, 95.0)) * b.frame));
    // What was cut off before doesn't matter while it stays like that.
    let o = page(&at(480.0, 100.0, "Cut off here"));
    assert!(!in_the_way(&o, "Cut", |_| {}));
}

// Text that can't be changed

#[test]
fn a_scan_is_a_picture() {
    let is_picture = |content: &str| page(content).d.pages[0].is_picture();
    let picture = "q 300 0 0 100 50 50 cm 0.8 g 0 0 1 1 re f Q ";
    assert!(is_picture(picture));
    // Text that was recognised on a scan is there, but nobody sees it.
    let hidden = "BT /F1 12 Tf 3 Tr 60 100 Td (Hidden words) Tj ET ";
    assert!(is_picture(&[picture, hidden].concat()));
    assert!(!is_picture(&[picture, "BT /F1 12 Tf 60 100 Td (Words) Tj ET"].concat()));
    assert!(!is_picture("") && !is_picture(hidden));
}

#[test]
fn some_text_stays_as_it_is() {
    // Hebrew is read from right to left.
    let hebrew: Vec<(String, String)> =
        (0..5).map(|i| (format!("{:02X}", 0x41 + i), char::from_u32(0x05D0 + i).unwrap().to_string())).collect();
    let content = "BT /F1 12 Tf 50 150 Td (Words) Tj ET BT /F2 12 Tf 50 100 Td (ABCDE) Tj ET";
    let b = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica").page(500.0, 200.0, content);
    let (mut doc, pages) = b.finish();
    let readings: Vec<(&str, &str)> = hebrew.iter().map(|(code, text)| (code.as_str(), text.as_str())).collect();
    let table = to_unicode(&mut doc, &readings);
    let resources = doc.get_dictionary(pages[0]).unwrap().get(b"Resources").unwrap().as_dict().unwrap();
    let font = resources.get(b"Font").unwrap().as_dict().unwrap().get(b"F2").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(font).unwrap().set("ToUnicode", table);
    let o = open(bytes(doc));
    let is_fixed = |d: &pdf_core::Document, y: f64| d.pages[0].has_fixed_text_at(Point::new(60.0, y));
    assert!(is_fixed(&o.d, 103.0));
    assert!(!is_fixed(&o.d, 153.0), "this can be changed");
    assert!(!is_fixed(&o.d, 50.0), "there's nothing");
    // What was deleted isn't there any more.
    let mut b = o.boxed("Words");
    b.chars.clear();
    assert!(!is_fixed(&o.put(&b), 153.0));
}
