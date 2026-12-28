//! Which fonts typed text gets.

mod common;

use common::{PdfBuilder, bytes, for_each_real_file, poppler_text};
use lopdf::{Dictionary, Document, Object, Stream, content::Content, dictionary};
use pdf_core::{
    Align, Color, Embedded, FontUse, Measure, NewObjects, PageFonts, PageText, Source, Style, Swap, TextBox, installed,
    kurbo::Affine, layout, may_embed,
};
use std::{collections::HashMap, path::Path, sync::Arc};

fn sample(name: &str) -> PageFonts {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files").join(name);
    PageFonts::new(&Source::open(&file, None).unwrap(), 0)
}

fn built(b: PdfBuilder) -> PageFonts {
    PageFonts::new(&Source::from_bytes("test.pdf", b.build(), None).unwrap(), 0)
}

/// The box whose text starts like this.
fn boxed(t: &PageText, start: &str) -> TextBox {
    let boxes = t.blocks().into_iter().map(|b| TextBox::from_block(t, &b));
    boxes.into_iter().find(|b| b.text().starts_with(start)).unwrap_or_else(|| panic!("no box starts with {start:?}"))
}

/// Replaces the first `old` with `new`, as if someone typed it.
fn change(f: &PageFonts, b: &mut TextBox, old: &str, new: &str) -> Vec<Swap> {
    let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
    let start = text[..text.find(old).unwrap()].chars().count();
    f.type_in(b, start..start + old.chars().count(), new, None).1
}

fn face(name: &str) -> FontUse {
    FontUse::Installed(installed().by_name(name, false, false).unwrap())
}

/// Which font each character is written with, as the font's name on this Mac or "file".
fn written_with(b: &TextBox) -> Vec<(String, String)> {
    let name = |i: usize| match b.font(i) {
        FontUse::Pdf(_) => "file".to_owned(),
        FontUse::Installed(face) => installed().face(face).postscript.clone(),
    };
    let mut words: Vec<(String, String)> = vec![];
    for (i, c) in b.chars.iter().enumerate() {
        match words.last_mut() {
            Some((text, font)) if *font == name(i) => text.push_str(&c.text),
            _ => words.push((c.text.clone(), name(i))),
        }
    }
    words
}

fn words(words: &[(&str, &str)]) -> Vec<(String, String)> {
    words.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn letters_in_the_file_are_used() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    assert_eq!(change(&f, &mut b, "1 D", "12 D"), []);
    assert_eq!(written_with(&b), words(&[("Signed on 12 December 2026 in Paris", "file")]));
    // The new 2 is as wide as the one in 2026.
    let l = layout(&b, &f);
    assert!((l.lines[0].at[11].width - l.lines[0].at[22].width).abs() < 1e-6);
}

#[test]
fn letters_from_other_pages_need_a_width() {
    // The page has just the first letter of "Lease agreement", so the others are only in its font.
    let page = |widths: &[i64]| {
        let mut doc = Document::load_mem(include_bytes!("files/chrome-letter.pdf")).unwrap();
        let id = doc.page_iter().next().unwrap();
        let content = Content::decode(&doc.get_page_content(id)).unwrap();
        let first =
            |operator: &str| content.operations.iter().find(|o| o.operator == operator).unwrap().operands.clone();
        let (font, letters) = (first("Tf"), first("Tj"));
        let (font, code) = (font[0].as_name().unwrap(), &letters[0].as_str().unwrap()[..2]);
        let content =
            format!("BT /{} 20 Tf 72 700 Td <{:02x}{:02x}> Tj ET", String::from_utf8_lossy(font), code[0], code[1]);
        doc.change_page_content(id, content.into_bytes()).unwrap();
        for object in doc.objects.values_mut() {
            if let Ok(font) = object.as_dict_mut()
                && font.has(b"CIDSystemInfo")
            {
                font.set("W", widths.iter().map(|&n| n.into()).collect::<Vec<Object>>());
            }
        }
        let f = PageFonts::new(&Source::from_bytes("letter.pdf", bytes(doc), None).unwrap(), 0);
        let mut b = boxed(f.text(), "L");
        f.type_in(&mut b, 1..1, "ease", None);
        written_with(&b)
    };
    assert_eq!(page(&[0, 65_535, 600]), words(&[("Lease", "file")]));
    assert_eq!(page(&[0, 4_294_967_295, 600]), words(&[("Lease", "file")]), "an absurd number does no harm");
    assert_eq!(page(&[65_000, 65_535, 600]), words(&[("Lease", "HelveticaNeue-Bold")]));
}

#[test]
fn missing_digit_switches_only_its_word() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    let before = b.clone();
    let swaps = change(&f, &mut b, "1 D", "19 D");
    let expected = [("Signed on ", "file"), ("19", "Georgia"), (" December 2026 in Paris", "file")];
    assert_eq!(written_with(&b), words(&expected));
    assert_eq!(
        swaps,
        [Swap { missing: "9".into(), from: "Georgia".into(), in_file: true, to: Some("Georgia".into()) }]
    );
    assert_eq!(swaps[0].to_string(), "“9” isn't in this PDF's Georgia, so that word uses the Georgia on this Mac.");
    // Without the 9 the word goes back to how it was.
    assert_eq!(f.type_in(&mut b, 11..12, "", None), (11, vec![]));
    assert_eq!(layout(&b, &f), layout(&before, &f));
    assert!((0..b.chars.len()).all(|i| b.original(i).is_some()));
}

#[test]
fn same_font_from_mac_preferred() {
    let f = sample("chrome-ticket.pdf");
    let mut b = boxed(f.text(), "14C");
    let swaps = change(&f, &mut b, "14C", "14Q");
    assert_eq!(written_with(&b), words(&[("14Q", "Arial-BoldMT")]));
    assert_eq!(
        swaps[0].to_string(),
        "“Q” isn't in this PDF's Arial Bold, so that word uses the Arial Bold on this Mac."
    );
}

#[test]
fn another_copy_of_the_font_in_the_file_comes_first() {
    // Chrome puts the same font into a file several times, each with the letters for one text size.
    let f = sample("chrome-ticket.pdf");
    let mut b = boxed(f.text(), "€ 153.40");
    let font = b.font(2);
    assert_eq!(f.code_for(index(font), "2"), None);
    assert_eq!(change(&f, &mut b, "153", "253"), []);
    let FontUse::Pdf(other) = b.font(2) else { panic!("{:?}", b.font(2)) };
    assert_eq!(f.text().fonts[other].name, "Arial-BoldMT");
    assert!(f.code_for(other, "2").is_some());
    // The other digits stay as they are.
    assert_eq!(b.font(3), font);
    assert!(b.original(3).is_some());
}

fn index(font: FontUse) -> usize {
    if let FontUse::Pdf(i) = font { i } else { panic!("{font:?} isn't in the file") }
}

/// A page in a font that calls itself something else than what it is.
fn renamed_font(name: &str, really: &str) -> PageFonts {
    let mut e = Embedded::new(installed().by_name(really, false, false).unwrap()).unwrap();
    let hex: String = e.code("Handgloves 135").unwrap().iter().map(|b| format!("{b:02X}")).collect();
    let content = format!("BT /F1 12 Tf 20 100 Td <{hex}> Tj ET");
    built(PdfBuilder::new().page_with(300.0, 200.0, &content, |doc, page| {
        let mut new = NewObjects::after(doc.max_id);
        let font = new.reserve();
        e.finish(font, &mut new);
        for (id, mut object) in new.objects {
            if let Ok(dict) = object.as_dict_mut() {
                for key in ["BaseFont", "FontName"] {
                    if dict.has(key.as_bytes()) {
                        dict.set(key, name);
                    }
                }
                // All it says about its look.
                if dict.has(b"Flags") {
                    dict.set("Flags", 4);
                    dict.set("FontWeight", 400);
                    dict.set("ItalicAngle", 0);
                }
            }
            doc.max_id = doc.max_id.max(id.0);
            doc.objects.insert(id, object);
        }
        page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
    }))
}

#[test]
fn closest_font_has_the_same_shapes() {
    for (name, really) in [
        ("Unobtainium", "Avenir-Book"),
        ("Unobtainium-Light", "HelveticaNeue-Light"),
        ("Unobtainium-Heavy", "AvenirNext-Heavy"),
        ("UnobtainiumSerif", "Baskerville"),
        ("UnobtainiumSerif-Bold", "Palatino-Bold"),
        ("Unobtainium-Italic", "GillSans-Italic"),
        ("UnobtainiumCondensed", "AvenirNextCondensed-Regular"),
        // Nothing says that all of its letters are equally wide, except the letters.
        ("Unobtainium", "Monaco"),
        ("Unobtainium-Black", "Arial-Black"),
        // It has the name of an installed font, but isn't that one.
        ("Verdana", "ArialNarrow"),
    ] {
        let f = renamed_font(name, really);
        let found = f.closest(FontUse::Pdf(0), &["m"]).unwrap();
        assert_eq!(installed().face(found).postscript, really, "{name}");
    }
}

#[test]
fn names_are_readable() {
    for (name, expected) in [
        ("TimesNewRomanPSMT", "Times New Roman"),
        ("HelveticaNeue-Light", "Helvetica Neue Light"),
        ("Georgia,BoldItalic", "Georgia Bold Italic"),
        ("Optima-Regular", "Optima"),
        ("SourceSansPro-SemiboldIt", "Source Sans Pro Semibold It"),
        ("MS-PGothic", "MS P Gothic"),
        ("FrutigerLTStd-Roman", "Frutiger LT Std"),
        ("LMRoman10-Regular-Identity-H", "LM Roman10"),
        ("CMR10", "CMR10"),
        ("Unobtainium@0", "Unobtainium"),
        ("", "font"),
    ] {
        assert_eq!(unknown_font(name, 32, "Georgia").name(FontUse::Pdf(0)), expected, "{name:?}");
    }
}

/// A page in a font that isn't in the file and that nobody has.
fn unknown_font(name: &str, flags: i64, widths_of: &str) -> PageFonts {
    let any = sample("chrome-letter.pdf");
    let width = |c: u8| any.advance(face(widths_of), &char::from(c).to_string()) * 1000.0;
    let widths: Vec<Object> = (32..127u8).map(|c| (width(c).round() as i64).into()).collect();
    let page = PdfBuilder::new().page_with(300.0, 200.0, "BT /F1 12 Tf 20 100 Td (Total 1 Unit) Tj ET", |doc, page| {
        let about = doc.add_object(dictionary! {
            "Type" => "FontDescriptor", "FontName" => name, "Flags" => flags, "ItalicAngle" => 0,
            "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80,
        });
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => name, "Encoding" => "WinAnsiEncoding",
            "FirstChar" => 32, "LastChar" => 126, "Widths" => widths, "FontDescriptor" => about,
        });
        page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
    });
    built(page)
}

#[test]
fn closest_font_when_absent() {
    for (name, flags, like, expected) in [
        ("Unobtainium-Bold", 2 | 32, "Georgia-Bold", "Georgia-Bold"),
        ("Unobtainium", 32, "Verdana", "Verdana"),
        ("Unobtainium-Italic", 2 | 32 | 64, "TimesNewRomanPS-ItalicMT", "TimesNewRomanPS-ItalicMT"),
        ("UnobtainiumMono", 1 | 32, "Menlo-Regular", "Menlo-Regular"),
        ("UnobtainiumMono", 1 | 2 | 32, "CourierNewPSMT", "CourierNewPSMT"),
        // The same widths as Arial, as these are made to be.
        ("LiberationSans-Bold", 32, "Arial-BoldMT", "Arial-BoldMT"),
    ] {
        let f = unknown_font(name, flags, like);
        let mut b = boxed(f.text(), "Total");
        let swaps = change(&f, &mut b, "1", "ő1");
        assert_eq!(written_with(&b), words(&[("Total ", "file"), ("ő1", expected), (" Unit", "file")]), "{name}");
        assert_eq!(swaps[0].missing, "ő");
    }
    let f = unknown_font("Unobtainium-Bold", 34, "Georgia-Bold");
    let swaps = change(&f, &mut boxed(f.text(), "Total"), "1", "ő1");
    assert_eq!(swaps[0].to_string(), "“ő” isn't in this PDF's Unobtainium Bold, so that word uses Georgia Bold.");
}

#[test]
fn subset_without_shape_is_missing() {
    // macOS writes fonts that could have a "j" according to their table of codes, but it's empty.
    let f = sample("macos-invoice.pdf");
    let mut b = boxed(f.text(), "Sunny Side");
    let font = index(b.font(0));
    assert!(f.code_for(font, "S").is_some());
    assert_eq!(f.code_for(font, "j"), None);
    assert_eq!(change(&f, &mut b, "Side", "Sidej")[0].missing, "j");
}

#[test]
fn drawn_letters_count_when_they_are_there() {
    // A font whose letters are little drawings has an "A", but no "B" although it names one.
    let page = PdfBuilder::new().page_with(300.0, 200.0, "BT /F1 12 Tf 20 100 Td (AA) Tj ET", |doc, page| {
        let a = doc.add_object(Stream::new(Dictionary::new(), b"600 0 0 0 500 700 d1 0 0 500 700 re f".to_vec()));
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "FirstChar" => 65, "LastChar" => 66,
            "FontBBox" => vec![0.into(), 0.into(), 600.into(), 700.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "Widths" => vec![600.into(), 600.into()], "CharProcs" => dictionary! { "A" => a },
            "Encoding" => dictionary! { "Differences" => vec![65.into(), "A".into(), "B".into()] },
        });
        page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
    });
    let f = built(page);
    let code = f.code_for(0, "A").unwrap();
    assert_eq!((code.bytes.as_slice(), (code.advance * 1000.0).round()), (&b"A"[..], 600.0));
    assert_eq!(f.code_for(0, "B"), None);
}

#[test]
fn bold_part_of_a_word_stays_bold() {
    let page = "BT /F1 12 Tf 20 100 Td (Sum ) Tj /F2 12 Tf (To) Tj /F1 12 Tf (tal) Tj ET";
    let f = built(PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold").page(300.0, 200.0, page));
    let mut b = boxed(f.text(), "Sum Total");
    // Only the fonts that lack a letter switch.
    change(&f, &mut b, "o", "ő");
    assert_eq!(written_with(&b), words(&[("Sum ", "file"), ("Tő", "Helvetica-Bold"), ("tal", "file")]));
    change(&f, &mut b, "a", "ş");
    assert_eq!(written_with(&b), words(&[("Sum ", "file"), ("Tő", "Helvetica-Bold"), ("tşl", "Helvetica")]));
}

#[test]
fn chinese_characters_switch_one_by_one() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    let swaps = change(&f, &mut b, "Paris", "Paris巴黎");
    let names = written_with(&b);
    assert_eq!(names[0], ("Signed on 1 December 2026 in Paris".into(), "file".into()));
    assert_eq!(names[1..].iter().map(|n| n.0.as_str()).collect::<String>(), "巴黎");
    assert_eq!(swaps.iter().map(|s| s.missing.as_str()).collect::<String>(), "巴黎");
}

#[test]
fn character_nobody_has_is_refused() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    // No character has this number.
    let (end, swaps) = f.type_in(&mut b, 0..0, "ab\u{378}c ", None);
    assert_eq!(end, 4);
    assert!(b.text().starts_with("abc Signed"), "{}", b.text());
    let refused = swaps.iter().find(|s| s.to.is_none()).unwrap();
    assert_eq!(refused.to_string(), "No font on this Mac can write “\u{378}” in a PDF.");
}

/// Emoji are colored pictures, which PDF fonts can't have. They'd be invisible.
#[test]
fn characters_without_an_outline_are_refused() {
    let f = sample("chrome-letter.pdf");
    for (typed, refused, kept) in [("😀", "😀", ""), ("a👩‍🚀b", "👩‍🚀", "ab"), ("❤️ ☺", "", "❤️ ☺")]
    {
        let mut b = boxed(f.text(), "Signed on 1");
        let (_, swaps) = f.type_in(&mut b, 0..0, typed, None);
        assert_eq!(b.text().split("Signed").next(), Some(kept));
        let missing: Vec<&str> = swaps.iter().filter(|s| s.to.is_none()).map(|s| s.missing.as_str()).collect();
        assert_eq!(missing.concat(), refused);
    }
    // The font of the emoji has real digits.
    let emoji = installed().by_name("AppleColorEmoji", false, false).unwrap();
    assert!(!f.can_write(FontUse::Installed(emoji), "😀"));
    assert!(f.can_write(FontUse::Installed(emoji), "1"));
}

/// Hebrew and Arabic run from right to left, and the letters of many other scripts join up or change places. They'd
/// come out wrong.
#[test]
fn scripts_that_cannot_be_written_are_refused() {
    let f = sample("chrome-letter.pdf");
    for (typed, refused, kept) in [
        ("שלום", "שלום", ""),
        ("a سلام b", "سلام", "a  b"),
        ("नमस्ते", "नमस्ते", ""),
        ("สวัสดี", "สวัสดี", ""),
        // Numbers copied from a chat often have marks around them that say where they run.
        ("\u{202A}+49 30\u{202C}\u{200E}\u{2066}1\u{2069}\u{61C}", "", "+49 301"),
    ] {
        let mut b = boxed(f.text(), "Signed on 1");
        let (_, swaps) = f.type_in(&mut b, 0..0, typed, None);
        assert_eq!(b.text().split("Signed").next(), Some(kept));
        let told: Vec<String> = swaps.iter().filter(|s| s.to.is_none()).map(Swap::to_string).collect();
        let wanted =
            (!refused.is_empty()).then(|| format!("“{refused}” is in a script that this app can't write yet."));
        assert_eq!(told, Vec::from_iter(wanted));
    }
    // Both reasons at once.
    let mut b = boxed(f.text(), "Signed on 1");
    let told: Vec<String> = f.type_in(&mut b, 0..0, "ש😀", None).1.iter().map(Swap::to_string).collect();
    assert_eq!(
        told,
        ["“ש” is in a script that this app can't write yet.", "No font on this Mac can write “😀” in a PDF."]
    );
}

#[test]
fn other_scripts_find_a_font() {
    let f = sample("chrome-letter.pdf");
    for text in ["Ω", "Жук", "→", "€", "☎", "ガ", "한", "œ", "ﬀ", "x\u{302}", "𝄞"] {
        let mut b = boxed(f.text(), "Signed on 1");
        let (_, swaps) = f.type_in(&mut b, 0..0, text, None);
        assert!(swaps.iter().all(|s| s.to.is_some()), "{text}: {swaps:?}");
        assert!(!b.text().starts_with("Signed"), "{text}");
    }
}

#[test]
fn fonts_that_forbid_embedding_are_skipped() {
    let (data, index) = installed().data(installed().by_name("Verdana", false, false).unwrap()).unwrap();
    let mut data = (*data).as_ref().to_vec();
    assert!(may_embed(&data, index));
    // Where the font's "OS/2" table is, and in it the permissions.
    let entry = data.windows(4).position(|w| w == b"OS/2").unwrap();
    let table = u32::from_be_bytes(data[entry + 8..entry + 12].try_into().unwrap()) as usize;
    for (kind, allowed) in [(0x0002, false), (0x0004, true), (0x0008, true), (0x0100, false), (0x0200, false)] {
        data[table + 8..table + 10].copy_from_slice(&u16::to_be_bytes(kind));
        assert_eq!(may_embed(&data, index), allowed, "{kind:#06x}");
    }
}

/// Writes a line of text with an installed font.
fn embedded_page(name: &str, text: &str) -> (Vec<u8>, usize) {
    let mut e = Embedded::new(installed().by_name(name, false, false).unwrap()).unwrap();
    let hex: String = text.chars().flat_map(|c| e.code(&c.to_string()).unwrap()).map(|b| format!("{b:02X}")).collect();
    let content = format!("BT /F1 24 Tf 40 100 Td <{hex}> Tj ET");
    let mut size = 0;
    let page = PdfBuilder::new().page_with(600.0, 200.0, &content, |doc, page| {
        let mut new = NewObjects::after(doc.max_id);
        let font = new.reserve();
        e.finish(font, &mut new);
        for (id, object) in new.objects {
            size += object.as_stream().map_or(0, |s| s.content.len());
            doc.max_id = doc.max_id.max(id.0);
            doc.objects.insert(id, object);
        }
        page.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
    });
    (page.build(), size)
}

#[test]
fn embedded_text_reads_back() {
    let latin = "Prix: é ő ș ß ñ Ł € 12";
    for (name, text) in [
        ("Georgia", latin),
        ("Arial-BoldMT", latin),
        ("TimesNewRomanPS-ItalicMT", latin),
        ("CourierNewPSMT", latin),
        // These two keep their outlines in another format.
        ("STIXTwoMath-Regular", "Prix: é ő ß ñ Ł € 12"),
        ("HiraginoSans-W3", "Prix: é ß ñ 日本語 12"),
    ] {
        let (pdf, size) = embedded_page(name, text);
        let read = poppler_text(&pdf).expect("Poppler is needed for this test");
        assert_eq!(read.trim(), text, "{name}");
        assert!(size < 25_000, "{name} takes {size} bytes");
        // This app reads it back too, with the font's name and look.
        let source = Source::from_bytes("test.pdf", pdf, None).unwrap();
        let t = source.page_text(0);
        assert_eq!(t.letters.iter().map(|l| l.text.as_str()).collect::<String>(), text);
        assert!(t.letters.iter().all(|l| l.editable), "{name}");
        let about = &t.fonts[0];
        let face = installed().face(installed().by_name(name, false, false).unwrap());
        assert_eq!(
            (&about.name, about.bold, about.italic, about.mono),
            (&face.postscript, face.is_bold(), face.italic, face.mono)
        );
        // Each letter is as wide as in the font.
        let f = PageFonts::new(&source, 0);
        for l in &t.letters {
            let expected = f.advance(FontUse::Installed(installed().by_name(name, false, false).unwrap()), &l.text);
            assert!((l.advance - expected).abs() < 6e-4, "{name}: {} is {} wide", l.text, l.advance);
        }
    }
}

#[test]
fn letters_that_fit_into_each_other_move_closer() {
    let f = sample("chrome-letter.pdf");
    for name in ["Arial", "TimesNewRomanPSMT", "HelveticaNeue"] {
        let kerning = f.kerning(face(name), "A", "V");
        assert!((-0.2..-0.03).contains(&kerning), "{name}: {kerning}");
        assert_eq!(f.kerning(face(name), "H", "H"), 0.0);
    }
    assert_eq!(f.kerning(face("CourierNewPSMT"), "A", "V"), 0.0);
}

#[test]
fn looks_are_read_from_names_and_descriptions() {
    for (name, flags, expected) in [
        // Bold, italic, serif, mono.
        ("ArialMT", 32, [false, false, false, false]),
        ("Arial-BoldItalicMT", 32, [true, true, false, false]),
        ("TimesNewRomanPSMT", 32, [false, false, true, false]),
        ("CourierNewPS-BoldMT", 32, [true, false, true, true]),
        ("Garamond", 32, [false, false, true, false]),
        ("NotoSerif-SemiBold", 4, [true, false, true, false]),
        ("OpenSans-Light", 4, [false, false, false, false]),
        ("CMBX10", 4, [true, false, true, false]),
        ("CMTI10", 4, [false, true, true, false]),
        ("CMTT10", 4, [false, false, true, true]),
        ("CMSS10", 4, [false, false, false, false]),
        ("Whatever", 2 | 64 | 1 << 18, [true, true, true, false]),
        ("Consolas", 32, [false, false, false, true]),
        // "Roman" at the end only means upright.
        ("Myriad-Roman", 32, [false, false, false, false]),
        ("Times-Roman", 32, [false, false, true, false]),
        ("LMRoman10-Bold-Identity-H", 4, [true, false, true, false]),
        ("Courier@0", 4, [false, false, true, true]),
    ] {
        let f = unknown_font(name, flags, "Georgia");
        let font = &f.text().fonts[0];
        assert_eq!([font.bold, font.italic, font.serif, font.mono], expected, "{name}");
    }
}

#[test]
fn new_boxes_use_installed_fonts() {
    let f = sample("chrome-letter.pdf");
    let style = Style {
        font: face("ArialMT"),
        size: 12.0,
        stretch: 1.0,
        slant: 0.0,
        rise: 0.0,
        spacing: 0.0,
        color: Color::Rgb([0; 3]),
        copies: vec![],
        marks: vec![],
    };
    let mut b = TextBox::new(Affine::IDENTITY, style, None);
    let (end, swaps) = f.type_in(&mut b, 0..0, "Hello Őry ☎ 你好", None);
    assert_eq!((end, b.align), (14, Align::Left));
    assert_eq!(written_with(&b)[0], ("Hello Őry ".into(), "ArialMT".into()));
    assert!(swaps.iter().all(|s| s.from == "Arial" && s.to.is_some()), "{swaps:?}");
    assert_eq!(b.text(), "Hello Őry ☎ 你好");
    assert_eq!(swaps[0].to_string(), "“☎你好” isn't in Arial, so that word uses Arial Unicode MS.");
}

/// The PostScript names or "file" for each piece of text, and whether it's really bold and italic.
fn look(f: &PageFonts, b: &TextBox, word: &str) -> (String, bool, bool) {
    let start = b.text_of(0..b.chars.len()).find(word).unwrap();
    let i = b.text()[..start].chars().count();
    let look = f.look(b.font(i));
    let end = i + word.chars().count();
    assert!((i..end).all(|n| b.font(n) == b.font(i)), "{word:?} has several fonts");
    let name = written_with(b).into_iter().find(|(text, _)| text.contains(word)).map(|(_, font)| font);
    (name.unwrap_or_else(|| "file".into()), look.bold, look.italic)
}

fn whole(b: &TextBox) -> std::ops::Range<usize> {
    0..b.chars.len()
}

#[test]
fn bold_is_the_files_own_if_it_has_one() {
    let content = "BT /F1 12 Tf 20 100 Td (Some plain words) Tj ET BT /F2 12 Tf 20 60 Td (Bold) Tj ET";
    let two = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold");
    let f = built(two.page(300.0, 200.0, content));
    let mut b = boxed(f.text(), "Some");
    assert_eq!(f.set_look(&mut b, 5..10, Some(true), None), []);
    assert_eq!(f.text().fonts[index(b.font(5))].name, "Helvetica-Bold");
    assert_eq!((b.font(4), b.font(10)), (b.font(0), b.font(0)));
    assert!(f.look(b.font(5)).bold && !f.look(b.font(4)).bold);
}

#[test]
fn bold_comes_from_the_same_family() {
    // The bold letters that are in this file aren't enough for these words.
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    f.set_look(&mut b, 10..20, Some(true), None);
    assert_eq!(written_with(&b)[1], ("1 December".into(), "Georgia-Bold".into()));
    f.set_look(&mut b, 0..15, None, Some(true));
    assert_eq!(look(&f, &b, "Signed"), ("Georgia-Italic".into(), false, true));
    assert_eq!(b.font(10), face("Georgia-BoldItalic"));
    assert_eq!(b.font(19), face("Georgia-Bold"));
}

#[test]
fn bold_and_back_is_what_was_there() {
    let sources = [
        (sample("chrome-letter.pdf"), "Signed on 1"),
        (sample("chrome-ticket.pdf"), "€ 153.40"),
        (sample("macos-invoice.pdf"), "Invoice"),
        (renamed_font("Unobtainium", "Avenir-Book"), "Hand"),
        (unknown_font("Unobtainium-Bold", 34, "Georgia-Bold"), "Total"),
    ];
    for (f, start) in sources {
        let before = boxed(f.text(), start);
        let mut b = before.clone();
        let bold = f.look(b.font(0)).bold;
        f.set_look(&mut b, whole(&before), Some(!bold), Some(true));
        assert!(whole(&b).all(|i| b.original(i).is_none()), "{start}");
        assert_eq!((f.look(b.font(0)).bold, f.look(b.font(0)).italic), (!bold, true), "{start}");
        f.set_look(&mut b, whole(&before), Some(bold), Some(false));
        assert!(whole(&b).all(|i| b.original(i).is_some()), "{start}");
        assert_eq!(layout(&b, &f), layout(&before, &f));
    }
}

#[test]
fn text_with_new_letters_goes_back_to_its_font_too() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    change(&f, &mut b, "1 D", "19 D");
    let before = written_with(&b);
    f.set_look(&mut b, 0..14, Some(true), None);
    f.set_look(&mut b, 0..14, Some(false), None);
    assert_eq!(written_with(&b), before);
}

#[test]
fn a_family_without_that_look_gets_another_one() {
    let f = sample("chrome-letter.pdf");
    let mut b = boxed(f.text(), "Signed on 1");
    f.set_family(&mut b, 0..6, "Monaco");
    assert_eq!(b.font(0), face("Monaco"));
    f.set_look(&mut b, 0..6, Some(true), None);
    let FontUse::Installed(bold) = b.font(0) else { panic!("it's in the file") };
    assert!(installed().face(bold).is_bold() && installed().face(bold).mono);
    // There are no Chinese italics.
    let mut b = boxed(f.text(), "Signed on 1");
    f.type_in(&mut b, 0..6, "你", None);
    let before = b.clone();
    f.set_look(&mut b, 0..1, None, Some(true));
    assert_eq!(b.font(0), before.font(0));
}

#[test]
fn another_family_keeps_the_look() {
    let f = sample("chrome-ticket.pdf");
    let mut b = boxed(f.text(), "14C");
    f.set_family(&mut b, 0..3, "Georgia");
    assert_eq!(b.font(0), face("Georgia-Bold"));
    // The family of the text around it is the one in the file.
    f.set_family(&mut b, 0..3, "Arial");
    assert!(whole(&b).all(|i| b.original(i).is_some()));
    // An empty box remembers it for what's typed next.
    let mut b = TextBox::new(Affine::IDENTITY, Style { font: face("Georgia"), ..b.styles[0].clone() }, None);
    f.set_look(&mut b, 0..0, Some(true), None);
    f.type_in(&mut b, 0..0, "New", None);
    assert_eq!(b.font(0), face("Georgia-Bold"));
}

#[test]
fn families_have_plain_names() {
    let families = |f: PageFonts| f.families();
    assert_eq!(families(sample("chrome-ticket.pdf")), ["Arial"]);
    assert_eq!(families(sample("chrome-letter.pdf")), ["Georgia", "Helvetica Neue"]);
    assert_eq!(families(sample("macos-invoice.pdf")), ["Georgia"]);
    for (name, family) in [
        ("SourceSansPro-SemiboldIt", "Source Sans Pro"),
        ("Unobtainium,BoldItalic", "Unobtainium"),
        ("Unobtainium-Light", "Unobtainium Light"),
        ("HelveticaNeue-Light", "Helvetica Neue"),
        ("Bold", "Bold"),
    ] {
        assert_eq!(families(unknown_font(name, 32, "Georgia")), [family], "{name}");
    }
}

/// Every letter that can be edited can also be typed again and is then just as wide.
#[test]
fn real_files_have_codes_for_their_letters() {
    let (all, lost) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let step = source.page_ids.len().div_ceil(12);
        for index in (0..source.page_ids.len()).step_by(step) {
            let f = PageFonts::new(&source, index);
            // Fonts for formulas can have several sizes of the same character.
            let mut widths: HashMap<(usize, &str), Vec<f64>> = HashMap::new();
            for l in f.text().letters.iter().filter(|l| l.editable && l.visible && l.text != " ") {
                widths.entry((l.font, &l.text)).or_default().push(l.advance);
            }
            for ((font, text), widths) in widths {
                all.fetch_add(widths.len(), relaxed);
                match f.code_for(font, text) {
                    Some(code) if widths.iter().any(|w| (code.advance - w).abs() < 1e-6) => {}
                    Some(code) => {
                        let name = &f.text().fonts[font].name;
                        return Err(format!(
                            "page {}: {text:?} in {name} is {} wide, not {widths:?}",
                            index + 1,
                            code.advance
                        ));
                    }
                    None => _ = lost.fetch_add(widths.len(), relaxed),
                }
            }
        }
        Ok(())
    });
    println!("{lost:?} of {all:?} letters have no code");
    assert!(lost.load(relaxed) * 1000 < all.load(relaxed), "{lost:?} of {all:?} letters have no code");
}

/// Types all kinds of things into real files.
#[test]
fn random_typing_gets_fonts() {
    let texts = ["2", "12 December", "Ő", "ß→", "漢字", "j", "Q9", "\u{378}", "", "x\u{302}", "Ω", " "];
    for_each_real_file(|name, bytes| {
        let source = Source::from_bytes(name, bytes, None).map_err(|e| format!("{e:?}"))?;
        let mut dice = common::Dice(source.page_ids.len() as u64);
        for _ in 0..4 {
            let f = PageFonts::new(&source, dice.roll(source.page_ids.len()));
            let blocks = f.text().blocks();
            for _ in 0..blocks.len().min(4) {
                let mut b = TextBox::from_block(f.text(), &blocks[dice.roll(blocks.len())]);
                for _ in 0..4 {
                    let start = dice.roll(b.chars.len() + 1);
                    let text = *dice.pick(&texts);
                    let range = start..(start + dice.roll(3)).min(b.chars.len());
                    let (end, _) = f.type_in(&mut b, range, text, None);
                    let written = b.text_of(start..end);
                    if written != text.replace('\u{378}', "") {
                        return Err(format!("typed {text:?}, got {written:?}"));
                    }
                    for (i, c) in b.chars.iter().enumerate() {
                        let fine = b.original(i).is_some()
                            || c.text == " "
                            || c.text == "\n"
                            || f.can_write(b.font(i), &c.text);
                        if !fine {
                            return Err(format!(
                                "{:?} in {:?} can't be written with {:?}",
                                c.text,
                                b.text(),
                                b.font(i)
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    });
}

#[test]
fn sources_are_shared() {
    fn is_shared<T: Send + Sync>() {}
    is_shared::<PageFonts>();
    is_shared::<Arc<Source>>();
    // Nothing here needs a real document.
    assert!(!bytes(PdfBuilder::new().page(10.0, 10.0, "").finish().0).is_empty());
}
