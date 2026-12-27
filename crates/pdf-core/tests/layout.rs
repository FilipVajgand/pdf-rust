mod common;

use common::{PdfBuilder, bytes, to_unicode};
use lopdf::dictionary;
use pdf_core::{
    Align, FontUse, Layout, Measure, PageText, Source, TextBox,
    kurbo::{Affine, Point},
    layout,
};
use std::{collections::HashMap, sync::Arc, sync::OnceLock};

fn page(content: &str) -> Arc<PageText> {
    let builder = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold");
    let (doc, _) = builder.page(612.0, 792.0, content).finish();
    Source::from_bytes("test.pdf", bytes(doc), None).unwrap().page_text(0)
}

fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET\n")
}

fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 12.0 * i as f64, text)).collect()
}

/// Everything is Helvetica here.
struct Helvetica;

impl Measure for Helvetica {
    fn advance(&self, _: FontUse, text: &str) -> f64 {
        static WIDTHS: OnceLock<HashMap<String, f64>> = OnceLock::new();
        let widths = WIDTHS.get_or_init(|| {
            let all: String = (' '..='~').filter(|c| !"()\\".contains(*c)).collect();
            page(&at(0.0, 100.0, &all)).letters.iter().map(|l| (l.text.clone(), l.advance)).collect()
        });
        widths.get(text).copied().unwrap_or(0.5)
    }
}

/// How wide some text is at size 10.
fn width(text: &str) -> f64 {
    text.chars().map(|c| Helvetica.advance(FontUse::Pdf(0), &c.to_string()) * 10.0).sum()
}

/// The box that starts with this text.
fn boxed(content: &str, start: &str) -> TextBox {
    let content = if content.contains("BT") { content.to_owned() } else { at(100.0, 700.0, content) };
    let t = page(&content);
    let boxes: Vec<TextBox> = t.blocks().iter().map(|b| TextBox::from_block(&t, b)).collect();
    let found = boxes.iter().find(|b| b.text().starts_with(start));
    found.cloned().unwrap_or_else(|| {
        panic!("no box starts with {start:?}: {:?}", boxes.iter().map(TextBox::text).collect::<Vec<_>>())
    })
}

fn arrange(b: &TextBox) -> Layout {
    layout(b, &Helvetica)
}

/// The text of each line, without the spaces at its end.
fn line_texts(b: &TextBox) -> Vec<String> {
    let l = arrange(b);
    let shown = |i: &usize, line: &pdf_core::Line| line.at[*i - line.chars.start].shown;
    l.lines
        .iter()
        .map(|line| {
            let text: String =
                line.chars.clone().filter(|i| shown(i, line)).map(|i| b.chars[i].text.as_str()).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

/// Types something in the place of `old`.
fn change(b: &mut TextBox, old: &str, new: &str) {
    let text = b.text();
    let start = text.find(old).unwrap_or_else(|| panic!("{old:?} isn't in {text:?}"));
    let start = text[..start].chars().count();
    b.replace(start..start + old.chars().count(), new, None);
}

/// Which characters of a line are left where they were in the file.
fn kept(b: &TextBox, line: usize) -> String {
    let l = arrange(b);
    let line = &l.lines[line];
    line.chars.clone().zip(&line.at).filter(|(_, at)| at.kept).map(|(i, _)| b.chars[i].text.as_str()).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

const PARAGRAPH: [&str; 4] = [
    "Please arrive at the airport at least two hours before",
    "your flight. The gate closes twenty minutes before the",
    "plane leaves, and Latecomers will not be let on board",
    "under any circumstances.",
];

fn paragraph() -> TextBox {
    boxed(&lines(72.0, 700.0, &PARAGRAPH), "Please")
}

#[test]
fn one_line_widens_and_never_wraps() {
    let mut b = boxed("1 December", "1");
    let before = arrange(&b);
    assert_eq!(b.replace(1..1, "2", None), 2, "the cursor goes after the new text");
    let after = arrange(&b);
    assert_eq!(line_texts(&b), ["12 December"]);
    let (old, new) = (&before.lines[0].at, &after.lines[0].at);
    assert!(near(new[0].x, 0.0) && near(new[1].x, 5.56) && near(new[2].x, 11.12));
    assert!(near(new[10].x, old[9].x + 5.56));
    assert!(near(after.bounds.x1, before.bounds.x1 + 5.56) && after.bounds.x0 == before.bounds.x0);
    assert_eq!(kept(&b, 0), "1");
    // However long it gets, and even past the edge of the page.
    b.replace(0..0, &"very ".repeat(100), None);
    assert_eq!(arrange(&b).lines.len(), 1);
}

#[test]
fn words_after_the_edit_shift() {
    let mut b = boxed("Signed on 1 December in Paris", "Signed");
    let before = arrange(&b).lines[0].at.clone();
    change(&mut b, "1", "12");
    let after = arrange(&b).lines[0].at.clone();
    assert_eq!(kept(&b, 0), "Signed on 1");
    assert!((11..before.len()).all(|i| near(after[i + 1].x, before[i].x + 5.56)));
    // Taking it back puts everything where it was.
    b.replace(11..12, "", None);
    assert_eq!(arrange(&b).lines[0].at, before);
    // Also after typing the same again.
    b.replace(10..11, "", None);
    b.replace(10..10, "1", None);
    assert!(arrange(&b).lines[0].at.iter().zip(&before).all(|(a, b)| near(a.x, b.x)));
}

#[test]
fn right_aligned_grows_left() {
    let prices = ["9.50", "1,250.00", "120.00"];
    let content: String =
        prices.iter().enumerate().map(|(i, p)| at(300.0 - width(p), 700.0 - 16.0 * i as f64, p)).collect();
    let mut b = boxed(&content, "9.50");
    assert_eq!(b.align, Align::Right);
    b.replace(0..0, "1", None);
    let l = arrange(&b);
    assert!(near(l.lines[0].at[0].x, -width("19.50")) && l.bounds.x1.abs() < 1e-6);
    assert_eq!(kept(&b, 0), "9.50");
}

#[test]
fn centred_grows_both_ways() {
    let centred = |y: f64, text: &str| at(200.0 - width(text) / 2.0, y, text);
    let mut b = boxed(&(centred(700.0, "Boarding pass") + &centred(684.0, "Economy")), "Economy");
    assert_eq!(b.align, Align::Center);
    change(&mut b, "Economy", "Economy plus");
    let l = arrange(&b);
    assert!(near(l.bounds.x0, -width("Economy plus") / 2.0) && near(l.bounds.x1, width("Economy plus") / 2.0));
}

#[test]
fn width_makes_it_wrap_and_clearing_it_unwraps() {
    let mut b = boxed("Signed on 1 December in Paris", "Signed");
    let before = arrange(&b);
    b.width = Some(width("Signed on 1 December") + 1.0);
    let l = arrange(&b);
    assert_eq!(line_texts(&b), ["Signed on 1 December", "in Paris"]);
    assert!(near(l.lines[1].baseline, 12.0) && near(l.lines[1].at[0].x, 0.0));
    assert_eq!(kept(&b, 0), "Signed on 1 December ", "what doesn't move isn't touched");
    assert_eq!(kept(&b, 1), "");
    assert!(near(l.bounds.width(), b.width.unwrap()));
    b.width = None;
    assert_eq!(arrange(&b), before);
}

#[test]
fn long_word_is_cut_when_it_does_not_fit() {
    let mut b = boxed("Donaudampfschiff ahoy", "Donau");
    b.width = Some(width("Donaudampf") + 0.5);
    assert_eq!(line_texts(&b), ["Donaudampf", "schiff ahoy"]);
    b.width = Some(1.0);
    assert_eq!(arrange(&b).lines.len(), "Donaudampfschiffahoy".len(), "one letter per line at the least");
}

#[test]
fn edit_in_paragraph_keeps_lines_above_and_below() {
    let mut b = paragraph();
    change(&mut b, "The gate", "A gate");
    assert_eq!(
        line_texts(&b),
        [PARAGRAPH[0], "your flight. A gate closes twenty minutes before the", PARAGRAPH[2], PARAGRAPH[3]]
    );
    assert_eq!(kept(&b, 0).trim_end(), PARAGRAPH[0]);
    assert_eq!(kept(&b, 1), "your flight. ");
    assert_eq!(kept(&b, 2).trim_end(), PARAGRAPH[2]);
    assert_eq!(kept(&b, 3), PARAGRAPH[3]);
}

#[test]
fn paragraph_rewraps_until_the_lines_match_again() {
    let mut b = paragraph();
    change(&mut b, "gate closes", "gate usually closes");
    let expected = [
        PARAGRAPH[0],
        "your flight. The gate usually closes twenty minutes",
        "before the plane leaves, and Latecomers will not be",
        "let on board under any circumstances.",
    ];
    assert_eq!(line_texts(&b), expected);
    // Each line is as full as it can be.
    let full = b.width.unwrap();
    assert!(width(&(expected[1].to_owned() + " before")) > full && width(&(expected[2].to_owned() + " let")) > full);
    assert!(expected.iter().all(|line| width(line) <= full));
    assert_eq!(b.text(), PARAGRAPH.join(" ").replace("gate closes", "gate usually closes"));
    // "your" moves up a line here, but the third line starts with the same word as before.
    let mut b = paragraph();
    change(&mut b, "two hours", "2 h");
    assert!(line_texts(&b)[1].starts_with("flight. The gate"));
    assert_eq!(line_texts(&b)[2..], PARAGRAPH[2..]);
    assert_eq!(kept(&b, 2).trim_end(), PARAGRAPH[2]);
}

#[test]
fn paragraph_gains_a_line() {
    let mut b = paragraph();
    change(&mut b, "circumstances.", "circumstances at all.");
    assert_eq!(arrange(&b).lines.len(), 4);
    b.replace(b.chars.len()..b.chars.len(), " Please also read the rules on page 3.", None);
    let l = arrange(&b);
    assert_eq!(l.lines.len(), 5);
    assert_eq!(l.lines.iter().map(|l| l.baseline).collect::<Vec<_>>(), [0.0, 12.0, 24.0, 36.0, 48.0]);
    assert!(l.bounds.y1 > 48.0);
}

/// Lines whose word gaps are stretched so that all but the last are equally wide.
fn justified(full: f64) -> String {
    let mut out = String::new();
    for (i, text) in PARAGRAPH.iter().enumerate() {
        let extra = if i < 3 { (full - width(text)) / text.matches(' ').count() as f64 } else { 0.0 };
        out += &format!("BT /F1 10 Tf {extra} Tw 72 {} Td ({text}) Tj ET\n", 700.0 - 12.0 * i as f64);
    }
    out
}

#[test]
fn justified_line_fills_width() {
    let mut b = boxed(&justified(270.0), "Please");
    assert_eq!((b.align, b.width.map(|w| w.round())), (Align::Justify, Some(270.0)));
    let end = |l: &Layout, line: usize| {
        let inked = l.lines[line].chars.clone().rev().find(|&i| b.chars[i].text != " ").unwrap();
        let at = &l.lines[line].at[inked - l.lines[line].chars.start];
        at.x + at.width
    };
    let l = arrange(&b);
    assert!((0..3).all(|i| near(end(&l, i), 270.0)) && end(&l, 3) < 200.0);
    let mut changed = b.clone();
    change(&mut changed, "twenty", "10");
    b = changed;
    let l = arrange(&b);
    let end = |line: usize| {
        let inked = l.lines[line].chars.clone().rev().find(|&i| b.chars[i].text != " ").unwrap();
        let at = &l.lines[line].at[inked - l.lines[line].chars.start];
        at.x + at.width
    };
    assert!((0..l.lines.len() - 1).all(|i| near(end(i), 270.0)), "{:?}", line_texts(&b));
    assert!(end(l.lines.len() - 1) < 269.0, "the last line isn't stretched");
}

#[test]
fn small_changes_fit_into_a_stretched_line() {
    // The spaces are at their usual width on the first line, so it's full. They can shrink a little.
    let full = width(PARAGRAPH[0]);
    let mut b = boxed(&justified(full), "Please");
    change(&mut b, "two", "20");
    change(&mut b, "20 hours", "20. hours");
    assert_eq!(line_texts(&b)[1..], PARAGRAPH[1..]);
}

#[test]
fn untouched_layout_equals_original() {
    let boxes = [paragraph(), boxed(&justified(270.0), "Please"), boxed("1 December", "1")];
    for b in &boxes {
        assert!(arrange(b).lines.iter().all(|l| l.at.iter().all(|at| at.kept || !at.shown)), "{:?}", b.text());
    }
}

#[test]
fn return_starts_a_new_line() {
    let mut b = boxed("Name and address", "Name");
    b.replace(4..5, "\n", None);
    assert_eq!(line_texts(&b), ["Name", "and address"]);
    let l = arrange(&b);
    assert!(near(l.lines[1].baseline, 12.0) && near(l.lines[1].at[0].x, 0.0));
    b.replace(b.chars.len()..b.chars.len(), "\n", None);
    assert_eq!(arrange(&b).lines.len(), 3, "there's an empty line at the end now");
}

#[test]
fn pasted_text_is_cleaned_up() {
    let mut b = boxed("Name", "Name");
    let end = b.replace(4..4, ":\tJose\u{301}\r\nParis\u{7}\u{2028}12\u{a0}rue", None);
    assert_eq!(b.text(), "Name: José\nParis\n12 rue");
    assert_eq!((end, b.chars.len()), (23, 23));
}

#[test]
fn emptied_box_takes_new_text_in_the_same_style() {
    let mut b = boxed("1 December", "1");
    b.replace(0..10, "", None);
    let l = arrange(&b);
    assert_eq!((l.lines.len(), b.text().as_str()), (1, ""));
    assert!(l.bounds.height() > 5.0, "the cursor needs a line to stand on");
    b.replace(0..0, "Soon", None);
    assert_eq!((b.chars[0].style, b.styles.len()), (0, 1));
}

#[test]
fn new_text_takes_the_style_around_it() {
    let content = "BT /F1 10 Tf 100 700 Td (Date: ) Tj /F2 10 Tf 1 0 0 rg (1 December) Tj ET";
    let mut b = boxed(content, "Date");
    assert_eq!(b.styles.len(), 2);
    b.replace(16..16, "!", None);
    b.replace(6..7, "24", None);
    b.replace(0..0, "The ", None);
    let styles: Vec<usize> = b.chars.iter().map(|c| c.style).collect();
    assert_eq!(b.text(), "The Date: 24 December!");
    assert_eq!(styles, [vec![0; 10], vec![1; 12]].concat());
}

#[test]
fn restyling_and_back_leaves_no_trace() {
    let mut b = boxed("Signed on 1 December", "Signed");
    let before = arrange(&b);
    b.restyle(10..11, |s| s.size = 20.0);
    assert_eq!(b.styles.len(), 2);
    let l = arrange(&b);
    assert!(!l.lines[0].at[10].kept && near(l.lines[0].at[11].x, before.lines[0].at[11].x + 5.56));
    b.restyle(10..11, |s| s.size = 10.0);
    assert_eq!(arrange(&b), before);
}

#[test]
fn spaced_out_text_stays_spaced_out() {
    let mut b = boxed("BT /F1 10 Tf 3 Tc 100 700 Td (GATE B12) Tj ET", "GATE");
    let before = arrange(&b);
    b.replace(7..7, "0", None);
    let l = arrange(&b);
    assert!(near(l.lines[0].at[8].x, before.lines[0].at[7].x + 5.56 + 3.0));
}

#[test]
fn gaps_without_spaces_can_be_deleted() {
    let mut b = boxed("BT /F1 10 Tf 100 700 Td [(Gate) -300 (B12)] TJ ET", "Gate");
    assert_eq!(b.text(), "Gate B12");
    assert!(arrange(&b).lines[0].at.iter().all(|at| at.kept));
    let gap = arrange(&b).lines[0].at[4];
    assert!(near(gap.width, 3.0));
    b.replace(4..5, "", None);
    assert!(near(arrange(&b).lines[0].at[4].x, gap.x));
    // New spaces are as wide as the ones already there.
    b.replace(4..4, " ", None);
    assert!(near(arrange(&b).lines[0].at[5].x, gap.x + 3.0));
}

#[test]
fn kerning_between_old_letters_is_kept() {
    let mut b = boxed("BT /F1 10 Tf 100 700 Td [(1 V) 80 (ater)] TJ ET", "1");
    b.replace(1..1, "2", None);
    let at = arrange(&b).lines[0].at.clone();
    assert!(near(at[4].x - at[3].x, width("V") - 0.8));
}

#[test]
fn joined_letters_can_be_split() {
    let (doc, _) = PdfBuilder::new()
        .page_with(612.0, 792.0, &at(100.0, 700.0, "of@ce"), |doc, page| {
            let table = to_unicode(doc, &[("40", "ffi")]);
            let font =
                dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "ToUnicode" => table };
            page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        })
        .finish();
    let t = Source::from_bytes("test.pdf", bytes(doc), None).unwrap().page_text(0);
    let mut b = TextBox::from_block(&t, &t.blocks()[0]);
    assert_eq!((b.text().as_str(), b.chars.len()), ("offfice", 7));
    let whole = arrange(&b);
    assert!(whole.lines[0].at.iter().all(|at| at.kept));
    b.replace(2..3, "", None);
    let at = arrange(&b).lines[0].at.clone();
    assert_eq!(at.iter().map(|at| at.kept).collect::<Vec<_>>(), [true, true, false, false, false, false]);
    assert!(near(at[3].x - at[2].x, width("f")), "the rest is typed anew");
}

#[test]
fn hyphen_goes_when_its_word_is_whole_again() {
    let texts = [
        "Please be at the airport early, since the check-in coun-",
        "ter closes one hour before your flight leaves, and secu-",
        "rity takes a while.",
    ];
    let mut b = boxed(&lines(72.0, 700.0, &texts), "Please");
    assert_eq!(line_texts(&b), texts);
    change(&mut b, "Please be", "Be");
    assert!(
        line_texts(&b)[0].starts_with("Be at the airport early, since the check-in counter"),
        "{:?}",
        line_texts(&b)
    );
    assert!(b.text().contains("check-in counter closes"), "{}", b.text());
    // Not in a word that has one anyway.
    let texts = [
        "Please come early, a well-known fact is that this well-",
        "known airline is always on time, as it should be.",
    ];
    let mut b = boxed(&lines(72.0, 700.0, &texts), "Please");
    change(&mut b, "Please come", "Be");
    assert!(b.text().contains("this well-known airline"), "{}", b.text());
    let dash = boxed(
        &lines(
            72.0,
            700.0,
            &["We fly to Paris, Lisbon, Rome, and also Berlin -", "but only in the summer, when more people travel."],
        ),
        "We",
    );
    assert!(dash.text().contains("Berlin - but"), "{}", dash.text());
}

#[test]
fn moved_box_leaves_nothing_behind() {
    let mut b = boxed("1 December", "1");
    b.frame = Affine::translate((5.0, 0.0)) * b.frame;
    let l = arrange(&b);
    assert!(l.lines[0].at.iter().all(|at| !at.kept) && near(l.lines[0].at[0].x, 0.0));
}

#[test]
fn changing_the_side_does_not_move_a_line() {
    let mut b = boxed("1 December", "1");
    let place = |b: &TextBox, i: usize| b.frame * Point::new(arrange(b).lines[0].at[i].x, 0.0);
    let (start, end) = (place(&b, 0), place(&b, 9));
    for align in [Align::Right, Align::Center, Align::Left] {
        b.set_align(align, &Helvetica);
        assert!(place(&b, 0).distance(start) < 1e-9 && place(&b, 9).distance(end) < 1e-9);
        assert!(arrange(&b).lines[0].at.iter().all(|at| at.kept), "{align:?}");
    }
    // In a paragraph, the lines move but the box doesn't.
    let mut b = paragraph();
    let before = b.frame * Point::new(b.width.unwrap() / 2.0, 0.0);
    b.set_align(Align::Center, &Helvetica);
    assert!((b.frame * Point::ORIGIN).distance(before) < 1e-9);
    let l = arrange(&b);
    let last = &l.lines[3].at;
    assert!(near(last[0].x, -(last[last.len() - 1].x + last[last.len() - 1].width)));
}

#[test]
fn raised_letters_stay_raised() {
    let mut b = boxed("BT /F1 10 Tf 100 700 Td (On 1) Tj /F1 6 Tf 4 Ts (st) Tj 0 Ts /F1 10 Tf ( December) Tj ET", "On");
    assert_eq!((b.styles.len(), b.styles[1].rise, b.styles[1].size), (2, 4.0, 6.0));
    b.replace(3..4, "31", None);
    assert_eq!(b.text(), "On 31st December");
    assert_eq!(b.chars[5].style, 1);
}

/// Every box in the real files is arranged exactly as it was, until something changes.
#[test]
fn real_files_are_arranged_as_they_were() {
    common::for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        for index in 0..source.page_ids.len() {
            let t = source.page_text(index);
            for block in t.blocks() {
                let b = TextBox::from_block(&t, &block);
                let l = arrange(&b);
                let wrong = l.lines.iter().enumerate().find_map(|(n, line)| {
                    let i = line.at.iter().position(|at| at.shown && !at.kept)?;
                    Some(format!("line {n}, {:?}: {:?}", b.chars[line.chars.start + i], line.at[i]))
                });
                if l.lines.len() != block.lines.len() || wrong.is_some() {
                    return Err(format!("page {}: {:?} moved: {wrong:?}", index + 1, b.text()));
                }
            }
        }
        Ok(())
    });
}

/// Changes boxes of real files at random and checks what people rely on.
#[test]
fn random_edits_keep_their_promises() {
    let check = |b: &TextBox| -> Result<Layout, String> {
        let l = arrange(b);
        let mut next = 0;
        for (n, line) in l.lines.iter().enumerate() {
            if line.chars.start != next || line.at.len() != line.chars.len() {
                return Err(format!("line {n} starts at {} instead of {next}", line.chars.start));
            }
            let after = b.chars.get(line.chars.end);
            next = line.chars.end + usize::from(after.is_some_and(|c| c.text == "\n"));
            if !line.at.iter().all(|at| at.x.is_finite() && at.width.is_finite()) || !line.baseline.is_finite() {
                return Err(format!("line {n} isn't anywhere"));
            }
            let text = b.text_of(line.chars.clone());
            let inked = line.chars.clone().zip(&line.at).filter(|(i, at)| at.shown && b.chars[*i].text != " ");
            let right = inked.map(|(_, at)| at.x + at.width).fold(f64::MIN, f64::max);
            let left = line.at.first().map_or(0.0, |at| at.x);
            let changed = !line.at.iter().all(|at| at.kept);
            if let Some(width) = b.width.filter(|_| changed && line.chars.len() > 1) {
                // The first letter of a line stays where it was, and that can be slightly outside the box.
                if right - left > width + 0.1 * b.usual_size && text.trim().contains(' ') {
                    return Err(format!("{text:?} is {} wide instead of {width}", right - left));
                }
                let last = after.is_none_or(|c| c.text == "\n");
                if b.align == Align::Justify
                    && !last
                    && text.trim().contains(' ')
                    && (right - width).abs() > 0.1 * b.usual_size
                {
                    return Err(format!("{text:?} ends at {right} instead of {width}"));
                }
            }
        }
        if next < b.chars.len() { Err(format!("{next} of {} characters are placed", b.chars.len())) } else { Ok(l) }
    };
    let edits = std::sync::atomic::AtomicUsize::new(0);
    let texts = ["2", "12 December", "a much longer text than before, ", "-", " ", "\n", "Ő", "x\n\ny", "ﬁ", ""];
    common::for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let mut dice = common::Dice(source.page_ids.len() as u64);
        // EDITS=500 tries many more.
        for _ in 0..std::env::var("EDITS").map_or(12, |n| n.parse().unwrap()) {
            let index = dice.roll(source.page_ids.len());
            let t = source.page_text(index);
            let blocks = t.blocks();
            for _ in 0..blocks.len().min(6) {
                let first = TextBox::from_block(&t, &blocks[dice.roll(blocks.len())]);
                let before = arrange(&first);
                let mut b = first.clone();
                for round in 0..8 {
                    let start = dice.roll(b.chars.len() + 1);
                    let end = (start + dice.roll(4) * dice.roll(6)).min(b.chars.len());
                    let new = *dice.pick(&texts);
                    let failed = |e| {
                        format!("page {}, round {round}, {start}..{end} -> {new:?}: {e} in {:?}", index + 1, b.text())
                    };
                    let mut changed = b.clone();
                    let after = changed.replace(start..end, new, None);
                    if changed.text_of(after..changed.chars.len()) != b.text_of(end..b.chars.len()) {
                        return Err(failed("the rest of the text isn't the same".into()));
                    }
                    let l = check(&changed).map_err(failed)?;
                    edits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // Lines before the one above the change can't change.
                    let line = arrange(&b).lines.iter().take_while(|l| l.chars.end <= start).count();
                    if l.lines[..line.saturating_sub(1)] != arrange(&b).lines[..line.saturating_sub(1)] {
                        return Err(failed("a line further up changed".into()));
                    }
                    if round == 0 && start == end {
                        let mut back = changed.clone();
                        back.replace(start..after, "", None);
                        if arrange(&back) != before {
                            return Err(failed("taking it back leaves a difference".into()));
                        }
                    }
                    b = changed;
                }
                b.width = Some(1.0 + dice.roll(300) as f64);
                check(&b).map_err(|e| format!("page {}, {:?} in {:?}: {e}", index + 1, b.text(), b.width))?;
                b.restyle(0..b.chars.len() / 2, |s| s.size *= 1.5);
                b.set_align(*dice.pick(&[Align::Left, Align::Center, Align::Right, Align::Justify]), &Helvetica);
                check(&b).map_err(|e| format!("page {}, {:?} as {:?}: {e}", index + 1, b.text(), b.align))?;
            }
        }
        Ok(())
    });
    println!("{edits:?} edits");
}
