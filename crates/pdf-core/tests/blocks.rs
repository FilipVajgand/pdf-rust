mod common;

use common::{PdfBuilder, bytes, to_unicode};
use lopdf::dictionary;
use pdf_core::{
    Align, Block, PageText, Source,
    kurbo::{Affine, Point},
};
use std::{collections::HashMap, sync::Arc, time::Instant};

fn page(content: &str) -> Arc<PageText> {
    let builder = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold").font("F3", "Courier");
    let (doc, _) = builder.page(612.0, 792.0, content).finish();
    Source::from_bytes("test.pdf", bytes(doc), None).unwrap().page_text(0)
}

/// Writes text in Helvetica 10.
fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET\n")
}

/// How wide that is.
fn width(text: &str) -> f64 {
    page(&at(0.0, 100.0, text)).letters.iter().map(|l| l.advance * 10.0).sum()
}

fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 12.0 * i as f64, text)).collect()
}

/// The boxes from top to bottom and left to right, with "|" between their lines.
fn boxes(t: &PageText) -> Vec<String> {
    let mut all: Vec<(Point, String)> =
        t.blocks().iter().map(|b| (b.frame * Point::new(b.lines[0].left, 0.0), text(t, b))).collect();
    all.sort_by(|a, b| (-a.0.y, a.0.x).partial_cmp(&(-b.0.y, b.0.x)).unwrap());
    all.into_iter().map(|b| b.1).collect()
}

fn text(t: &PageText, b: &Block) -> String {
    let lines: Vec<String> = b.lines.iter().map(|l| t.read(&l.letters).trim().to_owned()).collect();
    lines.join("|")
}

fn find(t: &PageText, start: &str) -> Block {
    let found = t.blocks().into_iter().find(|b| text(t, b).starts_with(start));
    found.unwrap_or_else(|| panic!("no box starts with {start:?}: {:?}", boxes(t)))
}

const PARAGRAPH: [&str; 4] = [
    "Please arrive at the airport at least two hours before",
    "your flight. The gate closes twenty minutes before the",
    "plane leaves, and Latecomers will not be let on board",
    "under any circumstances.",
];

#[test]
fn date_is_its_own_box() {
    let t = page(&(at(72.0, 700.0, "Date") + &at(150.0, 700.0, "1 December") + &at(260.0, 700.0, "Gate B12")));
    assert_eq!(boxes(&t), ["Date", "1 December", "Gate B12"]);
    let date = find(&t, "1");
    assert_eq!((date.align, date.width), (Align::Left, None));
    assert_eq!(date.frame.as_coeffs(), [1.0, 0.0, 0.0, -1.0, 150.0, 700.0]);
    assert!((date.lines[0].right - width("1 December")).abs() < 1e-6);
    // In running text it isn't.
    assert_eq!(boxes(&page(&at(72.0, 700.0, "Signed on 1 December in Paris"))), ["Signed on 1 December in Paris"]);
    // Several pieces that continue each other are one line, whatever their style.
    let pieces = "BT /F1 10 Tf 72 700 Td (Signed on ) Tj /F2 10 Tf (1 Decem) Tj (ber) Tj /F1 10 Tf ( in Paris) Tj ET";
    assert_eq!(boxes(&page(pieces)), ["Signed on 1 December in Paris"]);
}

#[test]
fn a_letter_drawn_later_belongs_to_the_gap_it_fills() {
    // That's how text looks after someone changed one digit.
    let year = |new: &str, from: f64| {
        let start = 72.0 + width("In 2");
        [at(72.0, 700.0, "In 2"), at(start + width("0"), 700.0, "26 there"), at(start + from, 700.0, new)].concat()
    };
    assert_eq!(boxes(&page(&year("1", 0.0))), ["In 2126 there"]);
    // Something else on top of the text is still something else.
    assert_eq!(boxes(&page(&year("1", 3.0))), ["In 2 26 there", "1"]);
    let spaces = at(72.0, 700.0, "Total:          EUR") + &at(110.0, 700.0, "12.00");
    assert_eq!(boxes(&page(&spaces)), ["Total:", "12.00", "EUR"]);
}

#[test]
fn missing_spaces_are_read_from_the_gaps() {
    let t = page("BT /F1 10 Tf 72 700 Td [(V) 80 (at) -20 (er) -280 (of) -400 (two)] TJ ET");
    assert_eq!(boxes(&t), ["Vater of two"]);
    let spaced = "BT /F1 10 Tf 72 700 Td [(G) -300 (A) -300 (T) -300 (E) -900 (T) -300 (W) -300 (O)] TJ ET";
    assert_eq!(boxes(&page(spaced)), ["GATE TWO"]);
    assert_eq!(boxes(&page("BT /F1 10 Tf 4 Tc 72 700 Td (GATE TWO) Tj ET")), ["GATE TWO"]);
}

#[test]
fn table_cells_stay_apart() {
    // A line between them.
    let ruled = at(72.0, 700.0, "Adult") + &at(100.0, 700.0, "Child") + "98 690 m 98 712 l S";
    assert_eq!(boxes(&page(&ruled)), ["Adult", "Child"]);
    // No lines, narrow gaps, and each row written in one go.
    let row = |y: f64, a: &str, b: &str, c: &str| {
        let gap = |x: f64, text: &str| -(x - width(text)) * 100.0;
        format!("BT /F1 10 Tf 72 {y} Td [({a}) {} ({b}) {} ({c})] TJ ET\n", gap(64.0, a), gap(40.0, b))
    };
    let t = page(
        &(row(700.0, "Window seat", "2", "18") + &row(688.0, "Extra bag", "1", "35") + &row(676.0, "Meal", "2", "9")),
    );
    assert_eq!(boxes(&t), ["Window seat", "2", "18", "Extra bag", "1", "35", "Meal", "2", "9"]);
    // Cells with a coloured background.
    let filled = "0.9 g 70 695 51 16 re f 0.8 g 121 695 40 16 re f 0 g\n".to_owned();
    let t = page(&(filled + &at(72.0, 700.0, "From here") + &at(123.0, 700.0, "To")));
    assert_eq!(boxes(&t), ["From here", "To"]);
    // Rows of a table aren't a paragraph.
    let rows = lines(72.0, 700.0, &["a longer cell in the first row", "another cell in the second"]);
    assert_eq!(boxes(&page(&(rows + "60 697.5 200 0.5 re f"))).len(), 2);
}

#[test]
fn paragraph_is_one_box() {
    let t = page(&lines(72.0, 700.0, &PARAGRAPH));
    assert_eq!(boxes(&t), [PARAGRAPH.join("|")]);
    let b = &t.blocks()[0];
    let widest = PARAGRAPH.iter().map(|l| width(l)).fold(0.0, f64::max);
    assert_eq!(b.align, Align::Left);
    assert!((b.width.unwrap() - widest).abs() < 1e-6);
    assert_eq!(b.lines.iter().map(|l| l.baseline).collect::<Vec<_>>(), [0.0, 12.0, 24.0, 36.0]);

    // The next paragraph starts after a short line, even without extra space between them.
    let two = lines(72.0, 700.0, &PARAGRAPH) + &lines(72.0, 652.0, &PARAGRAPH);
    assert_eq!(boxes(&page(&two)), [PARAGRAPH.join("|"), PARAGRAPH.join("|")]);
    // An underlined word doesn't cut it in two.
    let link = lines(72.0, 700.0, &PARAGRAPH) + "100 686.5 60 0.6 re f";
    assert_eq!(boxes(&page(&link)).len(), 1);
}

#[test]
fn address_lines_stay_separate() {
    let address = ["John Smith", "12 Main Street", "London SW1A 1AA", "United Kingdom"];
    assert_eq!(boxes(&page(&lines(72.0, 700.0, &address))), address);
    // Also above the text of a letter.
    let letter = lines(72.0, 700.0, &address) + &lines(72.0, 600.0, &PARAGRAPH);
    assert_eq!(boxes(&page(&letter)).len(), 5);
}

#[test]
fn heading_stays_apart_from_its_text() {
    let heading = "BT /F2 10 Tf 72 712 Td (Check-in and boarding rules for all of our passengers) Tj ET\n";
    let t = page(&(heading.to_owned() + &lines(72.0, 700.0, &PARAGRAPH)));
    assert_eq!(boxes(&t).len(), 2, "{:?}", boxes(&t));
}

#[test]
fn first_line_can_be_indented() {
    let mut rest = PARAGRAPH;
    rest[0] = "Arrive at the airport at least two hours before";
    let content = at(92.0, 700.0, rest[0]) + &lines(72.0, 688.0, &rest[1..]);
    let t = page(&content);
    assert_eq!(boxes(&t), [rest.join("|")]);
    let b = &t.blocks()[0];
    assert!((b.indent - 20.0).abs() < 1e-6 && b.lines[0].left == b.indent && b.lines[1].left == 0.0);
    // Also after a paragraph with only one line.
    let after = page(&(at(92.0, 712.0, "Welcome aboard.") + &content));
    assert_eq!(boxes(&after), ["Welcome aboard.".to_owned(), rest.join("|")]);
}

/// Lines whose word gaps are stretched so that all but the last are equally wide.
fn justified(x: f64, top: f64, texts: &[&str], full: f64) -> String {
    let mut out = String::new();
    for (i, text) in texts.iter().enumerate() {
        let gaps = text.matches(' ').count() as f64;
        let extra = if i + 1 < texts.len() { (full - width(text)) / gaps } else { 0.0 };
        out += &format!("BT /F1 10 Tf {extra} Tw {x} {} Td ({text}) Tj ET\n", top - 12.0 * i as f64);
    }
    out
}

#[test]
fn justified_paragraph() {
    let t = page(&justified(72.0, 700.0, &PARAGRAPH, 270.0));
    assert_eq!(boxes(&t), [PARAGRAPH.join("|")]);
    let b = &t.blocks()[0];
    assert_eq!(b.align, Align::Justify);
    assert!((b.width.unwrap() - 270.0).abs() < 1e-6);
    // Narrow columns have wide gaps, but they're still text.
    let narrow = ["When the plane", "leaves you will", "be glad of every", "minute."];
    let t = page(&justified(72.0, 700.0, &narrow, 92.0));
    assert_eq!(boxes(&t), [narrow.join("|")]);
}

#[test]
fn two_columns_stay_apart() {
    let t = page(&(lines(72.0, 700.0, &PARAGRAPH) + &lines(340.0, 700.0, &PARAGRAPH)));
    assert_eq!(boxes(&t), [PARAGRAPH.join("|"), PARAGRAPH.join("|")]);
}

#[test]
fn price_column_is_right_aligned() {
    let prices = ["9.50", "1,250.00", "120.00"];
    let mut content = String::new();
    for (i, price) in prices.iter().enumerate() {
        let y = 700.0 - 16.0 * i as f64;
        content += &(at(72.0, y, ["Seat", "Business class", "Bag"][i]) + &at(300.0 - width(price), y, price));
    }
    let t = page(&content);
    assert_eq!(boxes(&t), ["Seat", "9.50", "Business class", "1,250.00", "Bag", "120.00"]);
    for price in prices {
        let b = find(&t, price);
        assert_eq!(b.align, Align::Right, "{price}");
        assert!((b.frame.as_coeffs()[4] - 300.0).abs() < 1e-6, "the right edge is what stays put");
        assert!(b.lines[0].right.abs() < 1e-6 && b.lines[0].left < 0.0);
    }
    assert_eq!(find(&t, "Business").align, Align::Left);
    // On its own, the cell around it shows it.
    let cell = at(300.0 - width("9.50"), 700.0, "9.50") + "200 690 104 20 re S";
    assert_eq!(find(&page(&cell), "9.50").align, Align::Right);
}

#[test]
fn centred_line() {
    let centred = |middle: f64, y: f64, text: &str| at(middle - width(text) / 2.0, y, text);
    // Around the same middle as its neighbours, in the middle of its cell, or in the middle of the page.
    let neighbours = centred(200.0, 700.0, "Boarding pass") + &centred(200.0, 684.0, "Economy");
    let cell = centred(200.0, 700.0, "Seat 12A") + "150 690 100 20 re S";
    let alone = centred(306.0, 700.0, "Boarding pass") + &lines(72.0, 600.0, &PARAGRAPH);
    for (content, start) in [(neighbours, "Economy"), (cell, "Seat"), (alone, "Boarding")] {
        let b = find(&page(&content), start);
        assert_eq!(b.align, Align::Center, "{start}");
        assert!((b.lines[0].left + b.lines[0].right).abs() < 1e-6);
    }
}

#[test]
fn rotated_stub() {
    let turned = "q 0 1 -1 0 500 100 cm\n".to_owned();
    let content = turned + &at(0.0, 0.0, "1 December") + &at(120.0, 0.0, "Seat 4C") + "Q\n" + &at(72.0, 700.0, "Name");
    let t = page(&content);
    assert_eq!(t.blocks().len(), 3);
    let date = find(&t, "1 December");
    assert_eq!(date.frame.as_coeffs().map(|c| c.round() + 0.0), [0.0, 1.0, 1.0, 0.0, 500.0, 100.0]);
    // Any other angle works too.
    let (sin, cos) = 33f64.to_radians().sin_cos();
    let slanted = format!("q {cos} {sin} -{sin} {cos} 200 200 cm\n{}Q", lines(0.0, 0.0, &PARAGRAPH));
    let t = page(&slanted);
    assert_eq!(boxes(&t), [PARAGRAPH.join("|")]);
    let expected = Affine::translate((200.0, 200.0)) * Affine::rotate(33f64.to_radians()) * Affine::FLIP_Y;
    let same = t.blocks()[0].frame.as_coeffs().iter().zip(expected.as_coeffs()).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(same);
}

#[test]
fn double_struck_bold_counts_once() {
    let t = page(&(at(72.0, 700.0, "Total still") + &at(72.4, 700.0, "Total still")));
    assert_eq!(boxes(&t), ["Total still"]);
    let b = &t.blocks()[0];
    // The one on top is the letter, the one below is its copy.
    assert_eq!(b.lines[0].letters, (11..22).collect::<Vec<_>>());
    assert_eq!(b.copies.len(), 11);
    assert!(b.copies.iter().all(|(letter, copy)| letter - copy == 11), "{:?}", b.copies);
}

#[test]
fn bullets_split_off() {
    let t = page(
        &(at(72.0, 700.0, "\\225 first point") + &at(72.0, 688.0, "- second point") + &at(72.0, 676.0, "- 12.50")),
    );
    assert_eq!(boxes(&t), ["•", "first point", "-", "second point", "- 12.50"]);
    let numbers = at(72.0, 700.0, "1.")
        + &at(90.0, 700.0, "First")
        + &at(72.0, 688.0, "2.  Second")
        + &at(72.0, 676.0, "3. Third");
    assert_eq!(boxes(&page(&numbers)), ["1.", "First", "2.", "Second", "3. Third"]);
    let hanging = at(72.0, 700.0, "\\225") + &lines(84.0, 700.0, &PARAGRAPH);
    assert_eq!(boxes(&page(&hanging)), ["•".to_owned(), PARAGRAPH.join("|")]);
}

#[test]
fn raised_letters_stay_in_their_line() {
    let t = page("BT /F1 10 Tf 72 700 Td (On 1) Tj /F1 6 Tf 4 Ts (st) Tj 0 Ts /F1 10 Tf ( December) Tj ET");
    assert_eq!(boxes(&t), ["On 1st December"]);
    // A label above its value is no such thing.
    let label = "BT /F1 6 Tf 72 712 Td (DATE) Tj ET BT /F1 14 Tf 72 700 Td (12 DEC) Tj ET";
    assert_eq!(boxes(&page(label)), ["DATE", "12 DEC"]);
}

#[test]
fn text_on_a_dotted_line_stays_apart_from_it() {
    let t = page(&(at(72.0, 700.0, "Name: ____________") + &at(106.0, 700.0, "Jane Doe")));
    assert_eq!(boxes(&t), ["Name: ____________", "Jane Doe"]);
}

#[test]
fn typewriter_text_has_wide_spaces() {
    let t = page("BT /F3 10 Tf 72 700 Td (Flight to  Rome    10:45) Tj ET");
    assert_eq!(boxes(&t), ["Flight to  Rome", "10:45"]);
}

#[test]
fn letters_that_cannot_be_read_move_along() {
    let page = |text: &str| {
        let content = at(72.0, 700.0, text);
        let builder = PdfBuilder::new().page_with(612.0, 792.0, &content, |doc, page| {
            let table = to_unicode(doc, &[("40", "\u{E001}")]);
            let font =
                dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "ToUnicode" => table };
            page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        });
        Source::from_bytes("test.pdf", bytes(builder.finish().0), None).unwrap().page_text(0)
    };
    let t = page("speci@ed text");
    assert!(t.letters[5].text.is_empty() && !t.letters[5].editable && t.letters[5].movable);
    assert_eq!(t.blocks().len(), 1);
    assert_eq!(t.blocks()[0].lines[0].letters.len(), 13);
    assert!(page("@@").blocks().is_empty(), "nothing to edit here");
}

#[test]
fn sentences_can_be_two_spaces_apart() {
    let line = "The gate closes at noon.  Please be there at 11.  Thank you!";
    assert_eq!(boxes(&page(&at(72.0, 700.0, line))), [line]);
    // Stretched lines have even more room there.
    let stretched = "BT /F1 10 Tf 72 700 Td [(The) -420 (gate) -420 (closes) -420 (at) -420 (noon.) -950 (Please) -420 (hurry.)] TJ ET";
    assert_eq!(boxes(&page(stretched)), ["The gate closes at noon. Please hurry."]);
    // A tab is wider than that.
    let tab = at(72.0, 700.0, "No.") + &at(72.0 + width("No.") + 16.0, 700.0, "Name");
    assert_eq!(boxes(&page(&tab)), ["No.", "Name"]);
}

#[test]
fn paragraph_lines_can_start_in_another_style() {
    let bold = "BT /F2 10 Tf 72 676 Td (plane) Tj /F1 10 Tf ( leaves, and latecomers will not be let on board) Tj ET\n";
    let content = lines(72.0, 700.0, &PARAGRAPH[..2]) + bold + &at(72.0, 664.0, PARAGRAPH[3]);
    assert_eq!(page(&content).blocks().len(), 1);
}

#[test]
fn contents_lines_stay_apart() {
    let mut content = String::new();
    for (i, title) in ["Tickets and prices", "What to bring along", "Getting your money back"].iter().enumerate() {
        let room = 300.0 - width("12") - 72.0 - width(title);
        let dots = " .".repeat((room / width(" .")) as usize - 1);
        let left = 300.0 - width("12") - width(&dots);
        let y = 700.0 - 12.0 * i as f64;
        content += &(at(72.0, y, title) + &at(left, y, &dots) + &at(300.0 - width("12"), y, "12"));
    }
    let found = boxes(&page(&content));
    assert_eq!(found.len(), 9, "{found:?}");
    assert!(found.contains(&"What to bring along".to_owned()) && found.contains(&"12".to_owned()));
}

#[test]
fn lists_of_words_stay_apart() {
    assert_eq!(boxes(&page(&lines(72.0, 700.0, &["export", "file", "function"]))).len(), 3);
    // Names of things beside their description.
    let mut content = String::new();
    for (i, name) in ["alias", "arrayvar"].iter().enumerate() {
        let y = 700.0 - 12.0 * i as f64;
        content += &(at(72.0, y, name) + &at(120.0, y - 12.0 * i as f64, "Names of things that can be listed."));
    }
    assert_eq!(boxes(&page(&content)).len(), 4);
}

#[test]
fn breaks_with_room_left_are_there_on_purpose() {
    let two = ["At Example Air we take care of the planet, as best we can.", "For more information, go to example.com"];
    let content = lines(72.0, 700.0, &two)
        + &at(72.0, 640.0, "A much longer line shows how far the text on this page can go, which is here.");
    assert_eq!(boxes(&page(&content)).len(), 3);
    // Text beside a picture is narrower than the rest of the page, but it's still a paragraph.
    let beside = lines(72.0, 700.0, &PARAGRAPH) + &at(72.0, 640.0, &(PARAGRAPH[0].to_owned() + " your flight leaves"));
    assert_eq!(boxes(&page(&beside))[0], PARAGRAPH.join("|"));
}

#[test]
fn web_addresses_start_no_continuation() {
    let centred = |y: f64, text: &str| at(300.0 - width(text) / 2.0, y, text);
    let t = page(&(centred(700.0, "Example Air Customer Service") + &centred(688.0, "help@example.com")));
    assert_eq!(boxes(&t).len(), 2);
}

#[test]
fn letter_spacing_can_make_a_big_gap() {
    // Some programs write a bullet and its text as one string, with a huge distance between letters.
    let content = "BT /F1 10 Tf 72 700 Td 20 Tc (\\225A) Tj 0 Tc 30.17 0 Td ( set of rules) Tj ET";
    assert_eq!(boxes(&page(content)), ["•", "A set of rules"]);
}

#[test]
fn lines_across_the_text_do_not_cut_it() {
    // A table's lines that end inside a gap of some text beside it.
    let turned = "q 0 1 -1 0 500 100 cm\n".to_owned() + &at(0.0, 0.0, "1 December 2026") + "Q\n";
    let after_day = 100.0 + width("1") + 1.0;
    assert_eq!(page(&(turned + &format!("300 {after_day} 197 0.7 re f"))).blocks().len(), 1);
}

#[test]
fn text_that_goes_on_is_not_cut() {
    // "your" would just have fitted on the first line, going by the third.
    let texts = [
        "Please arrive at the airport two hours before",
        "your flight. The gate closes twenty minutes before the",
        "plane leaves, and Latecomers will not be let on board of",
        "any plane.",
    ];
    assert!(width(texts[0]) + width(" your") < width(texts[2]));
    assert_eq!(boxes(&page(&lines(72.0, 700.0, &texts))), [texts.join("|")]);
}

#[test]
fn columns_of_numbers_and_dots_stay_apart() {
    for column in [["3", "4", "5"], ["12.50 EUR", "13.20 EUR", "18.00 EUR"], [".........", ".........", "........."]] {
        assert_eq!(boxes(&page(&lines(72.0, 700.0, &column))).len(), 3, "{column:?}");
        assert_eq!(boxes(&page(&lines(72.0, 700.0, &column[..2]))).len(), 2, "{column:?}");
    }
    // Every letter is as wide as the others here, so lines often end at the same place.
    let typed =
        "BT /F3 10 Tf 12 TL 72 700 Td (first setting: 0) Tj T* (other setting: 3) Tj T* (third setting: 5) Tj ET";
    assert_eq!(boxes(&page(typed)).len(), 3);
}

#[test]
fn paragraph_can_end_in_another_colour() {
    let link = "0 0 1 rg ".to_owned() + &at(72.0, 652.0, "Terms of Use.");
    let mut texts = PARAGRAPH.to_vec();
    texts[3] = "under any circumstances, as you can read in the rules of";
    let content = lines(72.0, 688.0, &texts) + &link.replace("652", "640");
    assert_eq!(boxes(&page(&content)), [texts.join("|") + "|Terms of Use."]);
    // A heading in another colour that follows closely isn't part of it.
    let heading = lines(72.0, 688.0, &PARAGRAPH) + &link.replace("652", "640");
    assert_eq!(boxes(&page(&heading)).len(), 2);
}

#[test]
fn one_coincidence_does_not_change_the_side() {
    // The line ends where a line of the table above it does, but it starts where the text further up does.
    let table_line = "Can also be left out";
    let line = "The return value is a list of flights.";
    let right = 72.0 + width(line);
    let left = right - width(table_line);
    let others: Vec<String> = (0..9).map(|n| format!("Row {} of the table", 10i32.pow(n))).collect();
    let others: Vec<&str> = others.iter().map(String::as_str).collect();
    let content = lines(72.0, 740.0, &PARAGRAPH)
        + &lines(left, 680.0, &others)
        + &at(left, 572.0, table_line)
        + &at(left, 560.0, "One more")
        + &at(72.0, 530.0, line);
    assert_eq!(find(&page(&content), "The return").align, Align::Left);
}

#[test]
fn centred_heading_can_wrap() {
    let big = |y: f64, text: &str| format!("BT /F2 30 Tf {} {y} Td ({text}) Tj ET\n", 306.0 - bold_width(text) * 1.5);
    let t = page(&(big(700.0, "Resetting the Main Password of") + &big(664.0, "Your Account")));
    let b = &t.blocks()[0];
    assert_eq!((b.lines.len(), b.align), (2, Align::Center));
}

/// In Helvetica-Bold 10.
fn bold_width(text: &str) -> f64 {
    let t = page(&format!("BT /F2 10 Tf 0 100 Td ({text}) Tj ET"));
    t.letters.iter().map(|l| l.advance * 10.0).sum()
}

#[test]
fn labels_without_spaces_are_still_labels() {
    let label = |y: f64, name: &str| format!("BT /F1 10 Tf 72 {y} Td [({name}) -278 (12)] TJ ET\n");
    assert_eq!(boxes(&page(&(label(700.0, "first round:") + &label(688.0, "round two:")))).len(), 2);
}

#[test]
fn typewriter_words_in_normal_text() {
    let keys = "BT /F3 10 Tf 72 700 Td [(Left) -600 (Click)] TJ /F1 10 Tf ( - selects something) Tj ET";
    assert_eq!(boxes(&page(keys)), ["Left Click - selects something"]);
}

#[test]
fn page_number_is_held_at_the_right_margin() {
    let end = 72.0 + width(PARAGRAPH[1]);
    let content = at(end - width("1 of 17"), 760.0, "1 of 17") + &lines(72.0, 700.0, &PARAGRAPH);
    assert_eq!(find(&page(&content), "1 of").align, Align::Right);
}

#[test]
fn small_print_on_whole_pixels() {
    // Browsers put each line on a whole pixel, which matters for small text.
    let content: String = [700.0, 691.0, 682.75, 673.75]
        .iter()
        .zip(PARAGRAPH)
        .map(|(y, text)| format!("BT /F1 6.75 Tf 72 {y} Td ({text}) Tj ET\n"))
        .collect();
    assert_eq!(boxes(&page(&content)), [PARAGRAPH.join("|")]);
}

/// Every letter is in one box, and the words are the ones that Poppler reads.
#[test]
fn real_files_are_grouped() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let [pages, boxes, slowest, words, missing] = [(); 5].map(|()| AtomicUsize::new(0));
    let details = std::sync::Mutex::new(vec![]);
    common::for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes.clone(), None).map_err(|e| format!("{e:?}"))?;
        let mut own: HashMap<String, i64> = HashMap::new();
        for index in 0..source.page_ids.len() {
            let t = source.page_text(index);
            let start = Instant::now();
            let blocks = t.blocks();
            let took = start.elapsed().as_micros() as usize;
            if took > slowest.fetch_max(took, Relaxed) && took > 20_000 {
                details.lock().unwrap().push(format!(
                    "{took} us: {name} page {}, {} letters",
                    index + 1,
                    t.letters.len()
                ));
            }
            pages.fetch_add(1, Relaxed);
            boxes.fetch_add(blocks.len(), Relaxed);
            let mut times = vec![0; t.letters.len()];
            for b in &blocks {
                let finite =
                    b.frame.as_coeffs().iter().all(|c| c.is_finite()) && b.lines.iter().all(|l| l.left <= l.right);
                if !finite || b.lines.is_empty() || b.width.is_some() != (b.lines.len() > 1) {
                    return Err(format!("page {}: odd box {b:?}", index + 1));
                }
                b.letters().chain(b.copies.iter().map(|c| c.1)).for_each(|id| times[id] += 1);
                for line in &b.lines {
                    for word in t.read(&line.letters).split_whitespace() {
                        *own.entry(word.to_owned()).or_default() += 1;
                    }
                }
            }
            // Poppler also reads what can't be seen.
            let hidden: Vec<usize> = (0..t.letters.len()).filter(|&id| times[id] == 0).collect();
            for piece in hidden.chunk_by(|&a, &b| t.letters[a].show == t.letters[b].show) {
                t.read(piece).split_whitespace().for_each(|word| *own.entry(word.to_owned()).or_default() += 1);
            }
            for (id, letter) in t.letters.iter().enumerate() {
                let upright = letter.matrix.determinant() > 0.0 && !letter.text.trim().is_empty();
                if times[id] > 1 || times[id] == 0 && letter.editable && upright {
                    return Err(format!(
                        "page {}: letter {id} ({:?}) is in {} boxes",
                        index + 1,
                        letter.text,
                        times[id]
                    ));
                }
            }
        }
        if let Some(theirs) = common::poppler_text(&bytes) {
            let joined = [("ﬀ", "ff"), ("ﬃ", "ffi"), ("ﬄ", "ffl"), ("ﬁ", "fi"), ("ﬂ", "fl")];
            let theirs = joined.iter().fold(theirs, |text, (one, two)| text.replace(one, two));
            // They split up rows of dots.
            let theirs: Vec<&str> = theirs.split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).collect();
            let mut lost = vec![];
            for word in &theirs {
                match own.get_mut(*word) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => lost.push(*word),
                }
            }
            words.fetch_add(theirs.len(), Relaxed);
            missing.fetch_add(lost.len(), Relaxed);
            if lost.len() * 50 > theirs.len() {
                let some: Vec<_> = lost.iter().take(12).collect();
                details.lock().unwrap().push(format!(
                    "{} of {} words differ in {name}: {some:?}",
                    lost.len(),
                    theirs.len()
                ));
            }
        }
        Ok(())
    });
    details.into_inner().unwrap().iter().for_each(|d| println!("{d}"));
    println!("{pages:?} pages, {boxes:?} boxes, slowest {slowest:?} us, {missing:?} of {words:?} words differ");
    // Formulas and scripts written from right to left account for most of these.
    assert!(missing.load(Relaxed) * 20 <= words.load(Relaxed));
}
