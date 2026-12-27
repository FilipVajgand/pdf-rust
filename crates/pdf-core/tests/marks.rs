//! Underlines, strike-throughs, marker and links stay with their words.

mod common;

use common::{PdfBuilder, editing::*};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Align, Color, Document, Edit, PageFonts, PageText, Source, TextBox, draw,
    kurbo::{Affine, Point, Rect, Vec2},
    layout, to_bytes,
};

/// Some words on a page: where they start, where they end, and their baseline.
type Place = (f64, f64, f64);

fn find(t: &PageText, words: &str) -> Place {
    for b in t.blocks().iter().map(|block| TextBox::from_block(t, block)) {
        let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
        if let Some(start) = text.find(words) {
            let start = text[..start].chars().count();
            let [first, last] = [start, start + words.chars().count() - 1].map(|i| b.chars[i].was.unwrap());
            let baseline = b.from.as_ref().unwrap().lines[first.line].baseline;
            let [a, b] = [first.x, last.x + last.width].map(|x| b.frame * Point::new(x, baseline));
            return (a.x, b.x, a.y);
        }
    }
    panic!("{words:?} isn't on the page");
}

/// A page where "@" stands for what `mark` draws for the given words.
fn marked(content: &str, words: &str, mark: impl Fn(Place) -> String) -> Open {
    let at = find(page(&content.replace('@', "")).f.text(), words);
    page(&content.replace('@', &mark(at)))
}

fn change_and_save(o: &Open, start: &str, old: &str, new: &str) -> std::sync::Arc<Source> {
    let before = o.boxed(start);
    let mut b = before.clone();
    change(&o.f, &mut b, old, new);
    check(o, &before, &b).unwrap_or_else(|e| panic!("{old:?} -> {new:?}: {e}"))
}

/// The lines and areas on a page, from left to right.
fn bars(t: &PageText) -> Vec<Rect> {
    let round = |n: f64| (n * 100.0).round() / 100.0;
    let mut all: Vec<Rect> = t.shapes.iter().map(|s| s.bounds()).collect();
    all.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    all.into_iter().map(|r| Rect::new(round(r.x0), round(r.y0), round(r.x1), round(r.y1))).collect()
}

#[track_caller]
fn assert_bars(t: &PageText, wanted: &[Rect]) {
    let found = bars(t);
    let same = |a: &Rect, b: &Rect| {
        let off = [a.x0 - b.x0, a.x1 - b.x1, a.y0 - b.y0, a.y1 - b.y1];
        off.iter().all(|d| d.abs() < 0.03)
    };
    let all = found.len() == wanted.len() && found.iter().zip(wanted).all(|(a, b)| same(a, b));
    assert!(all, "{found:.2?} instead of {wanted:.2?}");
}

/// An underline 0.8 points thick.
fn underline((x0, x1, y): Place) -> String {
    format!("{x0} {} {} 0.8 re f ", y - 2.0, x1 - x0)
}

fn under((x0, x1, y): Place) -> Rect {
    Rect::new(x0, y - 2.0, x1, y - 1.2)
}

#[test]
fn underline_grows_with_date() {
    let lines: [fn(Place) -> String; 5] = [
        underline,
        |(x0, x1, y)| format!("0.8 w {x0} {y1} m {x1} {y1} l S ", y1 = y - 1.6),
        |(x0, x1, y)| format!("0.8 w {x1} {y1} m {x0} {y1} l h S ", y1 = y - 1.6),
        |(x0, x1, y)| {
            let (x0, x1, y1) = (2.0 * x0, 2.0 * x1, 2.0 * y - 3.2);
            format!("q 0.5 0 0 0.5 0 0 cm 1.6 w {x0} {y1} m {x1} {y1} l S Q ")
        },
        |(x0, x1, y)| format!("{x0} {y0} m {x1} {y0} l {x1} {y1} l {x0} {y1} l h f ", y0 = y - 2.0, y1 = y - 1.2),
    ];
    for line in lines {
        // It can be drawn before its text or after it.
        for content in ["@ BT TEXT ET", "BT TEXT ET @"] {
            let content = content.replace("TEXT", "/F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj");
            let o = marked(&content, "1 December", line);
            let t = change_and_save(&o, "Signed", "1 ", "12 ").page_text(0);
            assert_bars(&t, &[under(find(&t, "12 December"))]);
        }
    }
}

#[test]
fn underline_moves_with_its_words() {
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET", "Paris", underline);
    let t = change_and_save(&o, "Signed", "1 ", "12 ").page_text(0);
    assert_bars(&t, &[under(find(&t, "Paris"))]);
    // Words before it don't matter if they take no more room.
    let t = change_and_save(&o, "Signed", "1", "2").page_text(0);
    assert_bars(&t, &[under(find(&t, "Paris"))]);
}

#[test]
fn new_text_takes_it_from_what_is_in_front() {
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET", "1 December", underline);
    for (old, new, marked) in [
        ("1 December", "1 December 2026", "1 December 2026"),
        ("1 December", "soon", "soon"),
        ("on ", "on about ", "1 December"),
        (" in", " or so in", "1 December"),
        ("ce", "", "1 Dember"),
    ] {
        let t = change_and_save(&o, "Signed", old, new).page_text(0);
        assert_bars(&t, &[under(find(&t, marked))]);
    }
}

#[test]
fn strike_and_marker_follow() {
    let strike = |(x0, x1, y): Place| format!("0.6 w {x0} {y1} m {x1} {y1} l S ", y1 = y + 3.5);
    let o = marked("BT /F1 12 Tf 50 100 Td (Only 1 day left) Tj ET @", "1 day", strike);
    let t = change_and_save(&o, "Only", "1 ", "12 ").page_text(0);
    let (x0, x1, y) = find(&t, "12 day");
    assert_bars(&t, &[Rect::new(x0, y + 3.2, x1, y + 3.8)]);

    let marker = |(x0, x1, y): Place| format!("q 1 1 0 rg {} {} {} 14 re f Q ", x0 - 1.0, y - 3.0, x1 - x0 + 2.0);
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Only 1 day left) Tj ET", "1 day", marker);
    let saved = change_and_save(&o, "Only", "1 ", "12 ");
    let t = saved.page_text(0);
    let (x0, x1, y) = find(&t, "12 day");
    assert_bars(&t, &[Rect::new(x0 - 1.0, y - 3.0, x1 + 1.0, y + 11.0)]);
    // It's still below the letters.
    assert!(t.letters.iter().all(|l| l.visible));
}

#[test]
fn double_and_shared_lines() {
    // Two lines below the same words, and three words underlined with one instruction.
    let double =
        |(x0, x1, y): Place| format!("{x0} {} {w} 0.4 re {x0} {} {w} 0.4 re f ", y - 1.6, y - 2.6, w = x1 - x0);
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Total 1,234.00 EUR) Tj ET", "1,234.00", double);
    let t = change_and_save(&o, "Total", "1,", "21,").page_text(0);
    let (x0, x1, y) = find(&t, "21,234.00");
    assert_bars(&t, &[Rect::new(x0, y - 1.6, x1, y - 1.2), Rect::new(x0, y - 2.6, x1, y - 2.2)]);

    let content = "BT /F1 12 Tf 50 100 Td (one two three) Tj ET";
    let plain = page(content);
    let places = ["one", "two", "three"].map(|w| find(plain.f.text(), w));
    let boxes: String = places.map(|p| underline(p).replace(" f", "")).concat();
    let o = page(&format!("{boxes} f {content}"));
    let t = change_and_save(&o, "one", "wo", "wenty").page_text(0);
    assert_bars(&t, &["one", "twenty", "three"].map(|w| under(find(&t, w))));
    let t = change_and_save(&o, "one", "two ", "").page_text(0);
    assert_bars(&t, &["one", "three"].map(|w| under(find(&t, w))));
}

#[test]
fn table_border_stays() {
    // As wide as the table, as wide as the column, and exactly below the text with other lines at its ends.
    let borders: [fn(Place) -> String; 4] = [
        |(_, _, y)| format!("0.5 w 40 {y1} m 360 {y1} l S ", y1 = y - 4.0),
        |(x0, x1, y)| format!("0.5 w {} {y1} m {} {y1} l S ", x0 - 4.0, x1 + 4.0, y1 = y - 4.0),
        |(x0, x1, y)| {
            let (y0, y1) = (y - 3.0, y + 12.0);
            format!("0.5 w {x0} {y0} m {x1} {y0} l S {x0} {y0} m {x0} {y1} l S {x1} {y0} m {x1} {y1} l S ")
        },
        |(x0, x1, y)| {
            let (y0, far) = (y - 3.0, x1 + 90.0);
            format!("{x0} {y0} {} 0.5 re f {x1} {y0} {} 0.5 re f ", x1 - x0, far - x1)
        },
    ];
    for border in borders {
        let o = marked("@ BT /F1 12 Tf 50 100 Td (1 December) Tj ET", "1 December", border);
        let old = bars(o.f.text());
        assert_bars(&change_and_save(&o, "1 Dec", "1 ", "12 ").page_text(0), &old);
        assert_bars(&change_and_save(&o, "1 Dec", "1 December", "").page_text(0), &old);
    }
}

#[test]
fn cell_background_stays() {
    let areas: [fn(Place) -> String; 4] = [
        // With some room around the text, and as wide as the column.
        |(x0, x1, y)| format!("q 0.9 g {} {} {} 20 re f Q ", x0 - 5.0, y - 6.0, x1 - x0 + 10.0),
        |(x0, _, y)| format!("q 0.9 g {x0} {} 200 14 re f Q ", y - 3.0),
        // As wide as the text, but much taller.
        |(x0, x1, y)| format!("q 0.9 g {x0} {} {} 60 re f Q ", y - 30.0, x1 - x0),
        // With round corners.
        |(x0, x1, y)| {
            let (y0, y1) = (y - 3.0, y + 11.0);
            format!("q 0.9 g {x0} {y0} m {x1} {y0} l {} {y1} {x1} {y1} {x1} {y1} c {x0} {y1} l h f Q ", x1 + 2.0)
        },
    ];
    for area in areas {
        let o = marked("@ BT /F1 12 Tf 50 100 Td (1 December) Tj ET", "1 December", area);
        let old = bars(o.f.text());
        assert_bars(&change_and_save(&o, "1 Dec", "1 ", "12 ").page_text(0), &old);
    }
    // This one also limits where the next things are drawn.
    let cut = |(x0, x1, y): Place| format!("q {x0} {} {} 0.8 re W f 1 0 0 rg 0 0 400 200 re f Q ", y - 2.0, x1 - x0);
    let o = marked("@ BT /F1 12 Tf 50 100 Td (1 December) Tj ET", "1 December", cut);
    let old = bars(o.f.text());
    assert_bars(&change_and_save(&o, "1 Dec", "1 ", "12 ").page_text(0), &old);
}

#[test]
fn deleting_text_removes_its_underline() {
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET", "1 December", underline);
    let saved = change_and_save(&o, "Signed", "1 December ", "");
    assert_bars(&saved.page_text(0), &[]);
    // Nothing is left of it, not even an instruction to paint nothing.
    let content = saved.doc.get_page_content(saved.page_ids[0]);
    assert!(!String::from_utf8_lossy(&content).split_whitespace().any(|op| op == "f" || op == "re"));

    let mut b = o.boxed("Signed");
    let all = b.chars.len();
    o.f.type_in(&mut b, 0..all, "", None);
    let saved = check(&o, &o.boxed("Signed"), &b).unwrap();
    assert_bars(&saved.page_text(0), &[]);
    // Typing goes on where the deleted text was, but only what was marked is marked.
    o.f.type_in(&mut b, 0..0, "New", None);
    assert_bars(&check(&o, &o.boxed("Signed"), &b).unwrap().page_text(0), &[]);
}

/// Underlines from macOS leave out the places where letters such as "p" and "g" cross them.
fn with_gaps(t: &PageText, word: &str) -> Vec<Place> {
    let (start, end, y) = find(t, word);
    let mut parts = vec![];
    let mut from = start;
    for (i, c) in word.char_indices().filter(|(_, c)| "gpy".contains(*c)) {
        let x = if i == 0 { start } else { find(t, &word[..i]).1 };
        parts.push((from, x + 0.3, y));
        from = x + if c == 'p' { 3.0 } else { 6.2 };
    }
    parts.push((from, end, y));
    parts.retain(|p| p.1 - p.0 > 0.5);
    parts
}

#[test]
fn underline_with_gaps_moves_and_joins() {
    for word in ["page", "grouping", "company"] {
        let content = format!("BT /F1 12 Tf 50 100 Td (See 1 {word} now) Tj ET");
        let parts = with_gaps(page(&content).f.text(), word);
        let o = page(&format!("{} {content}", parts.iter().copied().map(underline).collect::<String>()));
        // It moves as it is.
        let t = change_and_save(&o, "See", "1 ", "12 ").page_text(0);
        let wanted: Vec<Rect> = with_gaps(&t, word).into_iter().map(under).collect();
        assert_bars(&t, &wanted);
        // Below changed words, it's a simple line.
        for new in [format!("{word}s"), format!("my {word}")] {
            // What's typed in front of it isn't underlined.
            let new_word = if new.starts_with("my") { word } else { &new };
            let t = change_and_save(&o, "See", word, &new).page_text(0);
            if new_word == word {
                assert_eq!(bars(&t).len(), 1, "{:?}", bars(&t));
            } else {
                assert_bars(&t, &[under(find(&t, new_word))]);
            }
        }
        // The first and last letter belong to it, even if only a gap is below them.
        let (first, last) = (&word[..1], &word[word.len() - 1..]);
        let t = change_and_save(&o, "See", word, &format!("{first}{last}")).page_text(0);
        assert_bars(&t, &[under(find(&t, &format!("{first}{last}")))]);
    }
    // Two underlined words with nothing below the space between them.
    let content = "BT /F1 12 Tf 50 100 Td (See one two) Tj ET";
    let plain = page(content);
    let [one, two] = ["one", "two"].map(|w| underline(find(plain.f.text(), w)));
    let o = page(&format!("{one}{two}{content}"));
    let t = change_and_save(&o, "See", "one", "ones").page_text(0);
    assert_bars(&t, &["ones", "two"].map(|w| under(find(&t, w))));
}

#[test]
fn chrome_underline_has_no_gaps_at_old_places() {
    // Chrome draws one line and cuts holes for letters like "g", so moving only the line isn't enough.
    let o = open(sample("chrome-ticket.pdf"));
    let before = o.boxed("Please be at");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "12 December");
    let saved = check(&o, &before, &b).unwrap();
    let t = saved.page_text(0);
    let (x0, x1, y) = find(&t, "baggage rules");
    let mut d = Document::default();
    d.insert(0, &saved);
    let picture = draw(&d.pages[0], 4.0, None).unwrap();
    let size = d.pages[0].size();
    let row = ((size.1 - y + 1.1) * 4.0) as usize;
    for x in (x0 * 4.0) as usize + 2..(x1 * 4.0) as usize - 2 {
        let at = (row * picture.width as usize + x) * 4;
        assert!(picture.bgra[at + 1] < 0x80, "a gap {} points after the start", x as f64 / 4.0 - x0);
    }
}

#[test]
fn wrapped_underline_is_on_both_lines() {
    let content = "@ BT /F1 12 Tf 14 TL 50 150 Td (Please be at the gate by noon on) Tj T* (weekdays, because the doors close) Tj T* \
                   (very early, and nobody will wait) Tj ET";
    let o = marked(content, "the gate by noon on", underline);
    // "on" doesn't fit on the first line any more.
    let t = change_and_save(&o, "Please", "Please", "Everyone").page_text(0);
    let ((x0, _, y), (_, x1, _)) = (find(&t, "on weekdays"), find(&t, "the gate by noon"));
    let on = x0 + (find(&t, "noon").1 - find(&t, "noon").0) / 2.0;
    assert!((on - x0 - 13.344).abs() < 0.01 && x1 < 300.0);
    assert_bars(&t, &[under((x0, on, y)), under(find(&t, "the gate by noon"))]);
    let t = change_and_save(&o, "Please", "Please be", "Be").page_text(0);
    assert_bars(&t, &[under(find(&t, "the gate by noon on"))]);

    // One that was on two lines, and then fits on one.
    let plain = page(&content.replace('@', ""));
    let (a, b) = (find(plain.f.text(), "noon on"), find(plain.f.text(), "weekdays"));
    let o = page(&content.replace('@', &(underline(a) + &underline(b))));
    let before = o.boxed("Please");
    let mut b = before.clone();
    change(&o.f, &mut b, "Please be at the gate", "Be here");
    let t = check(&o, &before, &b).unwrap().page_text(0);
    assert_bars(&t, &[under(find(&t, "noon on weekdays"))]);
}

#[test]
fn spaces_at_the_end_of_a_line_are_not_underlined() {
    let content = "@ BT /F1 12 Tf 50 150 Td (Please bring your) Tj 0 -14 Td (passports to the desk) Tj ET";
    let o = marked(content, "your", underline);
    // The typed space is the last thing that's underlined, and the line's own space comes after it.
    for new in ["yours ", "yours  "] {
        let t = change_and_save(&o, "Please", "your", new).page_text(0);
        assert_bars(&t, &[under(find(&t, "yours"))]);
    }
}

#[test]
fn new_look_goes_for_the_underline_too() {
    let red = |o: &Open, words: &str, change: &dyn Fn(&mut pdf_core::Style)| {
        let before = o.boxed("Signed");
        let mut b = before.clone();
        let start = b.text().find(words).unwrap();
        b.restyle(start..start + words.len(), change);
        let saved = check(o, &before, &b).unwrap();
        let mut d = Document::default();
        d.insert(0, &saved);
        (saved.page_text(0), draw(&d.pages[0], 4.0, None).unwrap())
    };
    let color_under = |picture: &pdf_core::Bitmap, (x0, x1, y): Place| {
        let at = ((200.0 - y + 1.6) * 4.0) as usize * picture.width as usize + ((x0 + x1) * 2.0) as usize;
        [picture.bgra[at * 4 + 2], picture.bgra[at * 4 + 1], picture.bgra[at * 4]]
    };
    let content = "@ 0 0 1 rg 0 0 1 RG BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET";
    // A line in the colour of its words takes the new one. Any other line keeps its own.
    for (mark, wanted) in [("0 0 1 rg", [255, 0, 0]), ("0 1 0 rg", [0, 255, 0])] {
        let o = marked(content, "1 December", |at| format!("{mark} {}", underline(at)));
        let (t, picture) = red(&o, "1 December", &|s| s.color = Color::Rgb([255, 0, 0]));
        assert_eq!(color_under(&picture, find(&t, "1 December")), wanted);
    }
    // Only a part of the words.
    let o =
        marked(content, "1 December", |(x0, x1, y)| format!("0.8 w 0 0 1 RG {x0} {y} m {x1} {y} l S ", y = y - 1.6));
    let (t, picture) = red(&o, "1 Dec", &|s| s.color = Color::Rgb([255, 0, 0]));
    assert_eq!(color_under(&picture, find(&t, "1 Dec")), [255, 0, 0]);
    assert_eq!(color_under(&picture, find(&t, "ember")), [0, 0, 255]);
    // Larger letters have a thicker line further below.
    let (t, _) = red(&o, "1 December", &|s| s.size *= 2.0);
    let (x0, x1, y) = find(&t, "1 December");
    assert_bars(&t, &[Rect::new(x0, y - 4.0, x1, y - 2.4)]);
}

#[test]
fn moving_a_box_moves_its_marks() {
    let marks = |at: Place| {
        let (x0, x1, y) = at;
        format!("q 1 1 0 rg {x0} {} {} 14 re f Q {}", y - 3.0, x1 - x0, underline(at))
    };
    for turned in ["", "0.8 0.6 -0.6 0.8 90 -40 cm"] {
        let content = format!("@ BT /F1 12 Tf 50 100 Td (Only 1 day left) Tj ET q 0.5 g 200 20 150 40 re f Q {turned}");
        let o = marked(&content, "1 day", marks);
        let before = o.boxed("Only");
        let mut b = before.clone();
        // Onto something that's painted later.
        b.frame = Affine::translate(Vec2::new(180.0, -70.0)) * b.frame;
        let saved = check(&o, &before, &b).unwrap();
        let t = saved.page_text(0);
        assert!(t.letters.iter().all(|l| l.visible));
        let at = find(&t, "1 day");
        let marker = Rect::new(at.0, at.2 - 3.0, at.1, at.2 + 11.0);
        let mut found = bars(&t);
        found.retain(|r| r.height() < 20.0);
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|r| (r.y1 - marker.y1).abs() < 0.03 && (r.x1 - marker.x1).abs() < 0.03));
        let mut d = Document::default();
        d.insert(0, &saved);
        let picture = draw(&d.pages[0], 4.0, None).unwrap();
        let above = ((200.0 - at.2 - 10.5) * 4.0) as usize * picture.width as usize + (at.0 * 4.0) as usize + 3;
        assert_eq!(picture.bgra[above * 4..above * 4 + 3], [0, 255, 255], "the marker is hidden");
    }
}

#[test]
fn marker_never_hides_other_text() {
    // The new text has to go above the marker of the next line. Its own marker would hide that line.
    let content = "q 1 1 0 rg 50 97 60 13 re f Q BT /F1 12 Tf 50 100 Td (1 December) Tj ET \
                   q 1 1 1 rg 50 83 250 13.5 re f Q BT /F1 12 Tf 50 86 Td (All of this has to stay visible) Tj ET";
    let (x0, x1, _) = find(page(content).f.text(), "1 December");
    let o = page(&content.replace("97 60 13", &format!("97 {} 13", x1 - x0)).replace("50 97", &format!("{x0} 97")));
    let before = o.boxed("1 Dec");
    let mut b = before.clone();
    change(&o.f, &mut b, "1 December", "3 May\n24 July");
    let saved = check(&o, &before, &b).unwrap();
    let t = saved.page_text(0);
    let below: Vec<_> = t.letters.iter().filter(|l| (l.origin().y - 86.0).abs() < 0.01).collect();
    assert!(below.len() > 30 && below.iter().all(|l| l.visible));
}

#[test]
fn turned_text_keeps_its_underline() {
    let content = "q 0.8 0.6 -0.6 0.8 120 -30 cm @ BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET Q";
    let plain = page("BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET");
    let o = page(&content.replace('@', &underline(find(plain.f.text(), "1 December"))));
    let saved = change_and_save(&o, "Signed", "1 ", "12 ");
    let t = saved.page_text(0);
    let b = TextBox::from_block(&t, &t.blocks()[0]);
    let straight = page("BT /F1 12 Tf 50 100 Td (Signed on 12 December in Paris) Tj ET");
    let (x0, x1, _) = find(straight.f.text(), "12 December");
    assert_eq!(t.shapes.len(), 1);
    let bar = b.frame.inverse().transform_rect_bbox(t.shapes[0].bounds());
    let shape = t.shapes[0].corners.map(|p| b.frame.inverse() * p);
    let width = shape.iter().map(|p| p.x).fold(f64::MIN, f64::max) - shape.iter().map(|p| p.x).fold(f64::MAX, f64::min);
    assert!((width - (x1 - x0)).abs() < 0.05, "{width} instead of {}, in {bar:?}", x1 - x0);
}

#[test]
fn underline_leaves_its_drawing_or_cell() {
    // The text is cut to its cell, so new text goes on top, and so does the line below it.
    let content = "q 48 90 72 20 re W n @ BT /F1 12 Tf 50 100 Td (1 December) Tj ET Q";
    let o = marked(content, "1 December", underline);
    let t = change_and_save(&o, "1 Dec", "1 December", "12 December 2026, noon").page_text(0);
    let at = find(&t, "12 December 2026, noon");
    assert_bars(&t, &[under(at)]);
    let clip = t.shapes[0].bounds();
    assert!(clip.x1 > 121.0);

    let plain = page("BT /F1 12 Tf 50 100 Td (1 December) Tj ET");
    let line = underline(find(plain.f.text(), "1 December"));
    let inside = format!("0 0 1 rg {line} BT /F1 12 Tf 50 100 Td (1 December) Tj ET");
    let bytes = PdfBuilder::new().page_with(400.0, 200.0, "/Card Do", |doc, page| {
        let bounds: Vec<Object> = vec![0.into(), 0.into(), 115.into(), 200.into()];
        let resources = dictionary! { "Font" => dictionary! { "F1" => helvetica() } };
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => bounds, "Resources" => resources,
        };
        let card = doc.add_object(Stream::new(dict, inside.into_bytes()));
        page.set("Resources", dictionary! { "XObject" => dictionary! { "Card" => card } });
    });
    let o = open(bytes.build());
    let saved = change_and_save(&o, "1 Dec", "1 December", "12 December 2026, noon");
    let t = saved.page_text(0);
    let (x0, x1, y) = find(&t, "12 December 2026, noon");
    assert_bars(&t, &[under((x0, x1, y))]);
    let mut d = Document::default();
    d.insert(0, &saved);
    let picture = draw(&d.pages[0], 4.0, None).unwrap();
    let end = ((200.0 - y + 1.6) * 4.0) as usize * picture.width as usize + (x1 * 4.0) as usize - 3;
    assert_eq!(picture.bgra[end * 4..end * 4 + 3], [255, 0, 0], "the end of the line is cut off or not blue");
}

fn numbers(all: &[f64]) -> Vec<Object> {
    all.iter().map(|&n| n.into()).collect()
}

fn link(area: Rect, to: &str) -> Dictionary {
    dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => numbers(&[area.x0, area.y0, area.x1, area.y1]),
        "Border" => vec![0.into(), 0.into(), 0.into()],
        "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal(to) },
    }
}

/// A page with these notes on it. Half of them are objects of their own.
fn with_notes(content: &str, notes: Vec<Dictionary>) -> Open {
    let page = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
        let notes = notes.into_iter().enumerate();
        let notes: Vec<Object> =
            notes.map(|(i, n)| if i % 2 == 0 { doc.add_object(n).into() } else { n.into() }).collect();
        page.set("Annots", notes);
    });
    open(page.build())
}

/// The notes of the first page: where they are, and where they lead.
fn notes(saved: &Source) -> Vec<(Rect, String)> {
    let page = saved.doc.get_dictionary(saved.page_ids[0]).unwrap();
    let Ok(notes) = page.get(b"Annots").and_then(|a| saved.doc.dereference(a)).and_then(|a| a.1.as_array()) else {
        return vec![];
    };
    let read = |note: &Object| {
        let note = saved.doc.dereference(note).unwrap().1.as_dict().unwrap().clone();
        let area: Vec<f64> =
            note.get(b"Rect").unwrap().as_array().unwrap().iter().map(|n| f64::from(n.as_float().unwrap())).collect();
        let to = note.get(b"A").and_then(|a| saved.doc.dereference(a)).and_then(|a| a.1.as_dict()).ok();
        let to = to.and_then(|a| a.get(b"URI").ok()).and_then(|u| u.as_str().ok()).unwrap_or_default();
        (Rect::new(area[0], area[1], area[2], area[3]), String::from_utf8_lossy(to).into_owned())
    };
    notes.iter().map(read).collect()
}

#[track_caller]
fn assert_notes(saved: &Source, wanted: &[(Rect, &str)]) {
    let found = notes(saved);
    let same = |a: &(Rect, String), b: &(Rect, &str)| {
        let off = [a.0.x0 - b.0.x0, a.0.x1 - b.0.x1, a.0.y0 - b.0.y0, a.0.y1 - b.0.y1];
        off.iter().all(|d| d.abs() < 0.03) && a.1 == b.1
    };
    let all = found.len() == wanted.len() && found.iter().zip(wanted).all(|(a, b)| same(a, b));
    assert!(all, "{found:.2?} instead of {wanted:.2?}");
}

fn around_words((x0, x1, y): Place) -> Rect {
    Rect::new(x0, y - 3.0, x1, y + 10.0)
}

#[test]
fn link_area_follows() {
    let content = "BT /F1 12 Tf 50 100 Td (Ask Anna or see the 1 page help or Bob) Tj ET";
    let plain = page(content);
    let place = |words: &str| around_words(find(plain.f.text(), words));
    let o = with_notes(
        content,
        vec![link(place("Anna"), "anna"), link(place("1 page help"), "help"), link(place("Bob"), "bob")],
    );
    let saved = change_and_save(&o, "Ask", "1 ", "12 ");
    let t = saved.page_text(0);
    let at = |words: &str| around_words(find(&t, words));
    assert_notes(&saved, &[(at("Anna"), "anna"), (at("12 page help"), "help"), (at("Bob"), "bob")]);

    // Without its words, a link leads nowhere.
    let saved = change_and_save(&o, "Ask", "the 1 page help ", "");
    let t = saved.page_text(0);
    let at = |words: &str| around_words(find(&t, words));
    assert_notes(&saved, &[(at("Anna"), "anna"), (at("Bob"), "bob")]);

    // Some programs only find notes that are objects of their own.
    let page = saved.doc.get_dictionary(saved.page_ids[0]).unwrap();
    let all = saved.doc.dereference(page.get(b"Annots").unwrap()).unwrap().1.as_array().unwrap();
    assert!(all.iter().all(|note| note.as_reference().is_ok()));

    // The opened file is still the same.
    assert_eq!(notes(&o.d.pages[0].source).len(), 3);
}

#[test]
fn larger_link_areas_stay() {
    let content = "BT /F1 12 Tf 50 100 Td (Buy 1 ticket) Tj ET";
    // Buttons around the text, and a link on something else.
    for button in [Rect::new(30.0, 85.0, 160.0, 125.0), Rect::new(30.0, 96.0, 160.0, 112.0)] {
        let o = with_notes(content, vec![link(button, "buy"), link(Rect::new(200.0, 20.0, 300.0, 60.0), "other")]);
        let saved = change_and_save(&o, "Buy", "1 ticket", "12 tickets");
        assert_notes(&saved, &[(button, "buy"), (Rect::new(200.0, 20.0, 300.0, 60.0), "other")]);
    }
}

#[test]
fn unchanged_marks_change_nothing() {
    for (file, index) in [("chrome-ticket.pdf", 0), ("chrome-letter.pdf", 0), ("macos-invoice.pdf", 0)] {
        let o = open(sample(file));
        for block in o.f.text().blocks() {
            let mut d = o.d.clone();
            d.set_edit(o.ids[index], None, Some(Edit::Text(TextBox::from_block(o.f.text(), &block))));
            assert_eq!(d.pages[index].delta().unwrap(), None, "{file}");
        }
    }
    // Text that's typed and deleted again leaves nothing behind either.
    let o = marked("@ BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET", "1 December", underline);
    let mut b = o.boxed("Signed");
    o.f.type_in(&mut b, 11..11, "2", None);
    o.f.type_in(&mut b, 11..12, "", None);
    assert_eq!(o.put(&b).pages[0].delta().unwrap(), None);
}

#[test]
fn marks_do_not_change_the_usual_size() {
    // Most letters are large, but no style with or without an underline has as many as the small one.
    let content = "@ BT /F1 8 Tf 50 100 Td (A small start, ) Tj /F1 12 Tf (then large and larger) Tj ET";
    let o = marked(content, "and larger", underline);
    let mut b = o.boxed("A small");
    assert_eq!(b.usual_size, 12.0);
    let gap = b.line_gap;
    b.restyle(17..20, |s| s.color = Color::Rgb([255, 0, 0]));
    assert_eq!((b.usual_size, b.line_gap), (12.0, gap));
}

#[test]
fn link_on_two_lines() {
    let content = "BT /F1 12 Tf 14 TL 50 150 Td (Please be at the gate by noon on) Tj T* (weekdays, because the doors close) Tj T* \
                   (very early, and nobody will wait) Tj ET";
    let plain = page(content);
    let (a, b) = (find(plain.f.text(), "noon on"), find(plain.f.text(), "weekdays"));
    // As one area for both lines, with each line's own corners.
    let corners = |(x0, x1, y): Place| [x0, y + 10.0, x1, y + 10.0, x0, y - 3.0, x1, y - 3.0];
    let mut both = link(around_words(a).union(around_words(b)), "both");
    both.set("QuadPoints", numbers(&[corners(a), corners(b)].concat()));
    // And as two areas.
    for all in [vec![both], vec![link(around_words(a), "both"), link(around_words(b), "both")]] {
        let o = with_notes(content, all);
        let before = o.boxed("Please");
        let mut b = before.clone();
        change(&o.f, &mut b, "Please be at the gate", "Be here");
        let saved = check(&o, &before, &b).unwrap();
        let t = saved.page_text(0);
        let (whole, second) = (find(&t, "noon on weekdays"), find(&t, "weekdays"));
        let areas: Vec<Rect> = notes(&saved).into_iter().map(|n| n.0).collect();
        let covers = |x: f64| areas.iter().any(|a| a.contains(Point::new(x, whole.2 + 2.0)));
        assert!(covers(whole.0 + 0.5) && covers(second.0 + 0.5) && covers(second.1 - 0.5), "{areas:?}");
        assert!(!covers(second.1 + 1.0) && !covers(whole.0 - 1.0), "{areas:?}");
        // Nothing is left on the second line.
        assert!(areas.iter().all(|a| a.y0 > whole.2 - 3.5), "{areas:?}");
    }
}

#[test]
fn highlights_from_other_programs_follow() {
    // Preview and Acrobat keep them as notes with a drawing.
    let content = "BT /F1 12 Tf 50 100 Td (Only 1 day left) Tj ET";
    let at = find(page(content).f.text(), "1 day");
    let area = around_words(at);
    let bytes = PdfBuilder::new().font("F1", "Helvetica").page_with(400.0, 200.0, content, |doc, page| {
        let look = dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => numbers(&[area.x0, area.y0, area.x1, area.y1]),
            "Resources" => dictionary! {
                "ExtGState" => dictionary! { "M" => dictionary! { "BM" => "Multiply" } },
            },
        };
        let draw = format!("/M gs 1 1 0 rg {} {} {} {} re f", area.x0, area.y0, area.width(), area.height());
        let look = doc.add_object(Stream::new(look, draw.into_bytes()));
        let note = dictionary! {
            "Type" => "Annot", "Subtype" => "Highlight", "F" => 4, "C" => numbers(&[1.0, 1.0, 0.0]),
            "Rect" => numbers(&[area.x0, area.y0, area.x1, area.y1]),
            "QuadPoints" => numbers(&[area.x0, area.y1, area.x1, area.y1, area.x0, area.y0, area.x1, area.y0]),
            "AP" => dictionary! { "N" => look },
        };
        page.set("Annots", vec![doc.add_object(note).into()]);
    });
    let o = open(bytes.build());
    let saved = change_and_save(&o, "Only", "1 ", "12 ");
    let t = saved.page_text(0);
    let new = around_words(find(&t, "12 day"));
    assert_notes(&saved, &[(new, "")]);
    // It's stretched, not cut or repeated, and the text below it can still be read.
    assert_bars(&t, &[new]);
    let page = saved.doc.get_dictionary(saved.page_ids[0]).unwrap();
    let note = page.get(b"Annots").unwrap().as_array().unwrap()[0].clone();
    let note = saved.doc.dereference(&note).unwrap().1.as_dict().unwrap().clone();
    let quads: Vec<f64> =
        note.get(b"QuadPoints").unwrap().as_array().unwrap().iter().map(|n| f64::from(n.as_float().unwrap())).collect();
    let wanted = [new.x0, new.y1, new.x1, new.y1, new.x0, new.y0, new.x1, new.y0];
    assert!(quads.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.03), "{quads:?}");
}

#[test]
fn right_aligned_marks_grow_to_the_left() {
    let o = marked("@ BT /F1 12 Tf 50 100 Td (1,234.00) Tj ET", "1,234.00", underline);
    let before = o.boxed("1,234");
    let mut b = before.clone();
    b.set_align(Align::Right, &o.f);
    // The box is held at its other side now, but nothing has moved yet.
    assert_bars(&check(&o, &before, &b).unwrap().page_text(0), &bars(o.f.text()));
    change(&o.f, &mut b, "1,", "21,");
    let t = check(&o, &before, &b).unwrap().page_text(0);
    let at = find(&t, "21,234.00");
    assert_bars(&t, &[under(at)]);
    assert!((at.1 - find(o.f.text(), "1,234.00").1).abs() < 0.01);
}

#[test]
fn marks_are_found_again_after_saving() {
    let content = "BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET";
    let o = marked(&format!("@ {content}"), "1 December", underline);
    let saved = change_and_save(&o, "Signed", "1 ", "12 ");
    let mut d = Document::default();
    let ids = d.insert(0, &saved);
    let o = Open { d, ids, f: PageFonts::new(&saved, 0) };
    let t = change_and_save(&o, "Signed", "12 December", "24 December").page_text(0);
    assert_bars(&t, &[under(find(&t, "24 December"))]);
    // Two changed boxes on one page don't get in each other's way.
    let mut b = o.boxed("Signed");
    change(&o.f, &mut b, "12 ", "1 ");
    let mut d = o.d.clone();
    let slot = d.set_edit(o.ids[0], None, Some(Edit::Text(b.clone())));
    let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
    let t = saved.page_text(0);
    assert_bars(&t, &[under(find(&t, "1 December"))]);
    // And undoing the change brings the old line back.
    d.set_edit(o.ids[0], Some(slot), None);
    let saved = Source::from_bytes("saved.pdf", to_bytes(&d).unwrap(), None).unwrap();
    let t = saved.page_text(0);
    assert_bars(&t, &[under(find(&t, "12 December"))]);
    assert_eq!(layout(&b, &o.f).lines.len(), 1);
}
