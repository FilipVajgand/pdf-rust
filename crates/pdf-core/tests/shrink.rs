//! Smaller files: pictures lose what nobody sees, and everything else stays as it is.

mod common;

use common::{Dice, PdfBuilder, open};
use image::{ExtendedColorType, RgbImage, codecs::jpeg::JpegEncoder};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Bitmap, Document, Edit, Item, Picture, SaveOptions, Shrink, draw, kurbo::Rect, sizes, to_bytes, to_bytes_with,
};

const LEVELS: [Shrink; 3] = [Shrink::Light, Shrink::Medium, Shrink::Strong];

fn shrunk(d: &Document, shrink: Shrink) -> Vec<u8> {
    let file = to_bytes_with(d, &SaveOptions { shrink, ..Default::default() }).unwrap();
    // Some programs insist on what's written about each part.
    for part in lopdf::Document::load_mem(&file).unwrap().objects.values().filter_map(|o| o.as_stream().ok()) {
        assert_eq!(part.dict.get(b"Length").unwrap().as_i64().ok(), Some(part.content.len() as i64), "{:?}", part.dict);
    }
    file
}

/// Something like a photo: soft areas, an edge, and a little noise.
fn photo(width: u32, height: u32) -> RgbImage {
    let mut dice = Dice(7);
    RgbImage::from_fn(width, height, |x, y| {
        let (u, v) = (x as f64 / width as f64, y as f64 / height as f64);
        let wave = (u * 9.0).sin() * (v * 7.0).cos();
        let edge = if (u - 0.5).hypot(v - 0.5) < 0.2 { 60.0 } else { 0.0 };
        let noise = dice.roll(9) as f64 - 4.0;
        let color = [120.0 + 70.0 * wave + edge, 110.0 + 80.0 * u, 160.0 - 90.0 * v + edge];
        color.map(|c| (c + noise).clamp(0.0, 255.0) as u8).into()
    })
}

fn picture(width: u32, height: u32, color: impl Into<Object>, data: Vec<u8>) -> Stream {
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => width, "Height" => height,
        "BitsPerComponent" => 8, "ColorSpace" => color.into(),
    };
    Stream::new(dict, data)
}

fn jpeg(photo: &RgbImage, quality: u8) -> Stream {
    let mut data = vec![];
    let (w, h) = photo.dimensions();
    JpegEncoder::new_with_quality(&mut data, quality).encode(photo, w, h, ExtendedColorType::Rgb8).unwrap();
    let mut stream = picture(w, h, "DeviceRGB", data);
    stream.dict.set("Filter", "DCTDecode");
    stream
}

fn packed(width: u32, height: u32, color: impl Into<Object>, data: Vec<u8>) -> Stream {
    let mut stream = picture(width, height, color, data);
    stream.compress().unwrap();
    stream
}

/// A page that shows a picture called P, and says something below it.
fn page_with(picture: Stream, content: &str) -> Document {
    page_with_parts(content, |doc, resources| {
        let picture = doc.add_object(picture);
        resources.set("XObject", dictionary! { "P" => picture });
    })
}

fn page_with_parts(content: &str, add: impl FnOnce(&mut lopdf::Document, &mut Dictionary)) -> Document {
    let content = format!("q {content} Q BT /F1 24 Tf 72 100 Td (Seat 14C) Tj ET");
    let builder = PdfBuilder::new().font("F1", "Helvetica").page_with(612.0, 792.0, &content, |doc, page| {
        add(doc, page.get_mut(b"Resources").unwrap().as_dict_mut().unwrap());
    });
    open(builder.build())
}

fn pictures(file: &[u8]) -> Vec<Stream> {
    let doc = lopdf::Document::load_mem(file).unwrap();
    let streams = doc.objects.values().filter_map(|o| o.as_stream().ok());
    let is_picture = |s: &&Stream| s.dict.get(b"Subtype").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"Image"));
    streams.filter(is_picture).cloned().collect()
}

fn size(picture: &Stream) -> (i64, i64) {
    let side = |key: &[u8]| picture.dict.get(key).unwrap().as_i64().unwrap();
    (side(b"Width"), side(b"Height"))
}

fn filter(picture: &Stream) -> String {
    let filter = picture.dict.get(b"Filter").map(|f| f.as_name().unwrap().to_vec());
    String::from_utf8(filter.unwrap_or_default()).unwrap()
}

fn look(file: &[u8], scale: f32) -> Bitmap {
    draw(&open(file.to_vec()).pages[0], scale, None).unwrap()
}

/// How far two pictures of a page are apart, on average and at the worst place, from 0 to 255.
fn difference(a: &Bitmap, b: &Bitmap) -> (f64, u8) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let off = || a.bgra.iter().zip(&b.bgra).map(|(a, b)| a.abs_diff(*b));
    (off().map(f64::from).sum::<f64>() / a.bgra.len() as f64, off().max().unwrap())
}

#[test]
fn photo_page_shrinks() {
    // Four by three inches, so there are 500 pixels for each of them.
    let d = page_with(jpeg(&photo(2000, 1500), 95), "q 288 0 0 216 100 400 cm /P Do Q");
    let before = to_bytes(&d).unwrap();
    let mut last = before.len();
    for (level, wanted) in LEVELS.into_iter().zip([(880, 660), (600, 450), (384, 288)]) {
        let file = shrunk(&d, level);
        assert_eq!(open(file.clone()).pages.len(), 1);
        assert!(file.len() * 10 < last * 7, "{level:?}: {} after {last}", file.len());
        last = file.len();
        assert_eq!(sizes(&d, level).unwrap()[0], last, "{level:?}");
        let [picture] = &pictures(&file)[..] else { panic!("one picture") };
        assert_eq!((size(picture), filter(picture)), (wanted, "DCTDecode".into()), "{level:?}");
        // The part of a JPEG that says how finely it stores the first of its three colours.
        let at = picture.content.windows(2).position(|two| two == [0xff, 0xc0]).unwrap();
        assert_eq!(picture.content[at + 11], if level == Shrink::Light { 0x11 } else { 0x22 }, "{level:?}");
        let (average, _) = difference(&look(&before, 1.0), &look(&file, 1.0));
        assert!(average < 0.8, "{level:?}: {average}");
    }
    let same = shrunk(&d, Shrink::None);
    assert_eq!(pictures(&same), pictures(&before));
    // Once is enough. Every further time would only make it look worse.
    for level in LEVELS {
        let once = shrunk(&d, level);
        assert_eq!(pictures(&shrunk(&open(once.clone()), level)), pictures(&once), "{level:?}");
    }
}

#[test]
fn text_stays_sharp() {
    let d = page_with(jpeg(&photo(2000, 1500), 95), "q 288 0 0 216 100 400 cm /P Do Q");
    let before = look(&to_bytes(&d).unwrap(), 3.0);
    for level in LEVELS {
        let file = shrunk(&d, level);
        let after = look(&file, 3.0);
        for y in (0..before.height).filter(|y| !(174 * 3..394 * 3).contains(y)) {
            let row = (y * before.width * 4) as usize..((y + 1) * before.width * 4) as usize;
            assert!(before.bgra[row.clone()] == after.bgra[row], "{level:?}, row {y}");
        }
        let text = open(file).pages[0].boxes()[0].text.clone();
        assert_eq!(text.chars.iter().map(|c| &*c.text).collect::<String>(), "Seat 14C");
    }
}

#[test]
fn never_grows() {
    // 72 pixels for each inch, and already packed tightly.
    let tight = jpeg(&photo(288, 216), 40);
    // Noise can't be packed any better.
    let mut dice = Dice(3);
    let noise = (0..120 * 90 * 3).map(|_| dice.roll(256) as u8).collect();
    let loose = packed(120, 90, "DeviceRGB", noise);

    for picture in [tight, loose] {
        let d = page_with(picture.clone(), "q 288 0 0 216 100 400 cm /P Do Q");
        for level in LEVELS {
            let file = shrunk(&d, level);
            if filter(&picture) == "DCTDecode" {
                assert_eq!(pictures(&file)[0].content, picture.content, "{level:?}");
            }
            assert_eq!(size(&pictures(&file)[0]), size(&picture));
            assert!(file.len() <= to_bytes(&d).unwrap().len() + 8, "{level:?}");
        }
    }
    // It isn't worth making a picture worse for a few bytes.
    let (photo, mut changed) = (photo(400, 300), 0);
    for quality in 50..=99 {
        let old = jpeg(&photo, quality);
        let d = page_with(old.clone(), "q 288 0 0 216 100 400 cm /P Do Q");
        let new = &pictures(&shrunk(&d, Shrink::Light))[0];
        let (before, after) = (old.content.len(), new.content.len());
        assert!(new.content == old.content || after * 5 <= before * 4, "{quality}: {after} after {before}");
        changed += (new.content != old.content) as u32;
    }
    assert!((5..40).contains(&changed), "{changed}");
}

/// Loose packing, so there's something to gain.
fn loose(width: u32, height: u32, color: impl Into<Object>, bits: i64, data: Vec<u8>) -> Stream {
    let mut stream = picture(width, height, color, data);
    stream.dict.set("BitsPerComponent", bits);
    stream
}

/// A red disc, as wide as the picture. Around it everything is black and invisible.
fn disc(side: u32) -> (Vec<u8>, Vec<u8>) {
    let is_in =
        |x: u32, y: u32| (x as f64 - side as f64 / 2.0).hypot(y as f64 - side as f64 / 2.0) < side as f64 * 0.45;
    let places = || (0..side).flat_map(|y| (0..side).map(move |x| (x, y)));
    let colors = places().flat_map(|(x, y)| if is_in(x, y) { [230, 40, 30] } else { [0; 3] }).collect();
    (colors, places().map(|(x, y)| if is_in(x, y) { 255 } else { 0 }).collect())
}

/// Ways to say which parts of the disc are visible.
fn masks(opacity: &[u8]) -> Vec<(&'static str, &'static str, Stream)> {
    let bits = |inverted: bool| -> Vec<u8> {
        let byte = |eight: &[u8]| eight.iter().fold(0, |byte, a| byte << 1 | ((*a > 127) != inverted) as u8);
        opacity.chunks(8).map(byte).collect()
    };
    let mut reversed = picture_of_gray(800, opacity.iter().map(|a| 255 - a).collect());
    reversed.dict.set("Decode", vec![1.into(), 0.into()]);
    // Half as many in both directions, and only where all four are visible.
    let four = |rows: &[u8], x: usize| [0, 1, 800, 801].iter().map(|i| rows[x * 2 + i]).min().unwrap();
    let half = opacity.chunks(1600).flat_map(|rows| (0..400).map(move |x| four(rows, x))).collect();
    let mut stencil = loose(800, 800, "DeviceGray", 1, bits(true));
    stencil.dict.remove(b"ColorSpace");
    stencil.dict.set("ImageMask", true);
    vec![
        ("smooth", "SMask", picture_of_gray(800, opacity.to_vec())),
        ("reversed", "SMask", reversed),
        ("black and white", "SMask", loose(800, 800, "DeviceGray", 1, bits(false))),
        ("black and white, packed", "SMask", {
            let mut mask = loose(800, 800, "DeviceGray", 1, bits(false));
            mask.compress().unwrap();
            mask
        }),
        ("smaller", "SMask", picture_of_gray(400, half)),
        ("stencil", "Mask", stencil),
    ]
}

#[test]
fn transparent_pictures_survive() {
    let (colors, opacity) = disc(800);
    for (is_photo, (what, kind, mask)) in
        [false, true].into_iter().flat_map(|is_photo| masks(&opacity).into_iter().map(move |mask| (is_photo, mask)))
    {
        let d = page_with_parts("0.6 0.9 0.7 rg 0 0 612 792 re f q 120 0 0 120 100 400 cm /P Do Q", |doc, list| {
            let mut picture = match is_photo {
                true => jpeg(&RgbImage::from_raw(800, 800, colors.clone()).unwrap(), 98),
                false => picture(800, 800, "DeviceRGB", colors.clone()),
            };
            picture.dict.set(kind, doc.add_object(mask.clone()));
            list.set("XObject", dictionary! { "P" => doc.add_object(picture) });
        });
        let before = look(&to_bytes(&d).unwrap(), 2.0);
        for level in LEVELS {
            let file = shrunk(&d, level);
            let found = pictures(&file);
            let what = format!("{what}, photo {is_photo}, {level:?}");
            for new in found {
                let (is_mask, was_packed) = (!new.dict.has(kind.as_bytes()), mask.content.len() < 10_000);
                assert!(size(&new).0 <= 400 || is_mask && (was_packed || kind == "Mask"), "{what}");
                assert!(!is_mask || new.content.len() <= mask.content.len(), "{what}");
            }
            let after = look(&file, 2.0);
            let (average, _) = difference(&before, &after);
            assert!(average < 0.3, "{what}: {average}");
            // At the edge of the disc there's nothing but red, green and what's in between.
            let ([r1, g1, b1], [r2, g2, b2]) = ([230.0, 40.0, 30.0], [153.0, 230.0, 179.0]);
            for (at, pixel) in after.bgra.chunks(4).enumerate() {
                let (x, y) = (at as u32 % after.width / 2, at as u32 / after.width / 2);
                if !(90..230).contains(&x) || !(262..402).contains(&y) {
                    continue;
                }
                let [b, g, r] = [0, 1, 2].map(|i| pixel[i] as f64);
                let t = ((g - g1) / (g2 - g1)).clamp(0.0, 1.0);
                let off = (r - (r1 + t * (r2 - r1))).abs().max((b - (b1 + t * (b2 - b1))).abs());
                assert!(off < 24.0, "{what}: {:?} at {x},{y}", [r, g, b]);
            }
        }
    }
}

fn picture_of_gray(side: u32, data: Vec<u8>) -> Stream {
    picture(side, side, "DeviceGray", data)
}

#[test]
fn the_largest_use_counts() {
    let photo = jpeg(&photo(1600, 1200), 92);
    // One inch wide, then three by two and a quarter; the drawing makes it twice as large.
    let small = "q 72 0 0 54 50 600 cm /P Do Q";
    for (what, content, wanted) in [
        ("alone", small, (150, 113)),
        ("twice", &format!("{small} q 216 0 0 162 50 200 cm /P Do Q"), (450, 338)),
        ("twice, but the large one first", &format!("q 216 0 0 162 50 200 cm /P Do Q {small}"), (450, 338)),
        ("in a drawing", &format!("{small} q 2 0 0 2 0 0 cm /X Do Q"), (300, 225)),
        ("on its side", &format!("{small} q 0 216 -162 0 300 200 cm /P Do Q"), (450, 338)),
        ("askew", &format!("{small} q 100 187.06 -140.3 75 300 200 cm /P Do Q"), (442, 331)),
        ("stretched", "q 432 0 0 54 50 600 cm /P Do Q", (900, 113)),
        ("upside down", "q -216 0 0 -162 300 600 cm /P Do Q", (450, 338)),
    ] {
        let d = page_with_parts(content, |doc, list| {
            let picture = doc.add_object(photo.clone());
            let own = dictionary! { "XObject" => dictionary! { "P" => picture } };
            let area = vec![0.into(), 0.into(), 612.into(), 792.into()];
            let form = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => area, "Resources" => own };
            let form = doc.add_object(Stream::new(form, small.replace(" 600 cm", " 60 cm").into_bytes()));
            list.set("XObject", dictionary! { "P" => picture, "X" => form });
        });
        let file = shrunk(&d, Shrink::Medium);
        assert_eq!(size(&pictures(&file)[0]), wanted, "{what}");
    }
    // On the second page it's larger.
    let mut doc = lopdf::Document::load_mem(&to_bytes(&page_with(photo.clone(), small)).unwrap()).unwrap();
    let first = doc.page_iter().next().unwrap();
    let mut second = doc.get_dictionary(first).unwrap().clone();
    second.set("Contents", doc.add_object(Stream::new(Dictionary::new(), b"q 432 0 0 324 50 200 cm /P Do Q".to_vec())));
    let (second, tree) =
        (doc.add_object(second), doc.catalog().unwrap().get(b"Pages").unwrap().as_reference().unwrap());
    let pages: Vec<Object> = vec![first.into(), second.into()];
    doc.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => 2, "Kids" => pages }.into());
    let file = shrunk(&open(common::bytes(doc)), Shrink::Medium);
    assert_eq!((size(&pictures(&file)[0]), open(file).pages.len()), ((900, 675), 2));
    // A page can have a unit of its own.
    let builder = PdfBuilder::new().page_with(300.0, 300.0, small.replace("600 cm", "60 cm").as_str(), |doc, page| {
        page.set("UserUnit", 2);
        page.set("Resources", dictionary! { "XObject" => dictionary! { "P" => doc.add_object(photo.clone()) } });
    });
    assert_eq!(size(&pictures(&shrunk(&open(builder.build()), Shrink::Medium))[0]), (300, 225));
    // A stamp isn't part of the page itself.
    let builder = PdfBuilder::new().page_with(300.0, 300.0, "", |doc, page| {
        let area = vec![20.into(), 20.into(), 164.into(), 128.into()];
        let own = dictionary! { "XObject" => dictionary! { "P" => doc.add_object(photo.clone()) } };
        let look = dictionary! { "Subtype" => "Form", "BBox" => area.clone(), "Resources" => own };
        let look = doc.add_object(Stream::new(look, b"q 144 0 0 108 20 20 cm /P Do Q".to_vec()));
        let stamp = dictionary! { "Subtype" => "Stamp", "Rect" => area, "AP" => dictionary! { "N" => look }, "F" => 4 };
        page.set("Annots", vec![doc.add_object(stamp).into()]);
    });
    assert_eq!(size(&pictures(&shrunk(&open(builder.build()), Shrink::Medium))[0]), (300, 225));
}

#[test]
fn pictures_in_unusual_places() {
    let photo = jpeg(&photo(1600, 1200), 92);
    let area = || vec![0.into(), 0.into(), 612.into(), 792.into()];
    let show = "q 144 0 0 108 0 0 cm /P Do Q";
    let cases = [
        ("a pattern", "/Pattern cs /Tiles scn 50 300 400 300 re f"),
        ("the pattern of some letters", "BT /Pattern cs /Tiles scn /F1 200 Tf 50 300 Td (HH) Tj ET"),
        ("a pattern of lines", "/Pattern CS /Tiles SCN 90 w 50 300 m 450 300 l S"),
        ("what says how much is visible", "/Half gs 0 0 1 rg 0 0 400 300 re f"),
        ("what says how much of letters is visible", "/Half gs BT /F1 200 Tf 20 20 Td (HH) Tj ET"),
        ("what says how much of a picture is visible", "/Half gs q 144 0 0 108 0 0 cm /Other Do Q"),
        ("what says how much of a drawing is visible", "/Half gs /Drawing Do"),
        ("a letter", "BT /Drawn 144 Tf 50 300 Td (a) Tj ET"),
    ];
    for (what, content) in cases {
        let d = page_with_parts(content, |doc, list| {
            let picture = doc.add_object(photo.clone());
            let own = || dictionary! { "XObject" => dictionary! { "P" => picture } };
            let tiles = dictionary! {
                "PatternType" => 1, "PaintType" => 1, "TilingType" => 1, "BBox" => vec![0.into(), 0.into(), 144.into(), 108.into()],
                "XStep" => 144, "YStep" => 108, "Resources" => own(),
            };
            let group = dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "BBox" => area(), "Resources" => own(),
                "Group" => dictionary! { "S" => "Transparency", "CS" => "DeviceRGB" },
            };
            let letter =
                doc.add_object(Stream::new(Dictionary::new(), b"1000 0 d0 q 1000 0 0 750 0 0 cm /P Do Q".to_vec()));
            let drawn = dictionary! {
                "Type" => "Font", "Subtype" => "Type3", "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
                "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
                "CharProcs" => dictionary! { "a" => letter }, "FirstChar" => 97, "LastChar" => 97, "Resources" => own(),
                "Widths" => vec![1000.into()],
                "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![97.into(), "a".into()] },
            };
            let helvetica = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
            let tiles = doc.add_object(Stream::new(tiles, show.into()));
            let shows = doc.add_object(Stream::new(group, show.into()));
            let mask = dictionary! { "S" => "Luminosity", "G" => shows };
            let other = doc.add_object(photo.clone());
            let drawing = dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "BBox" => area(),
                "Group" => dictionary! { "S" => "Transparency", "CS" => "DeviceRGB" },
            };
            let drawing = doc.add_object(Stream::new(drawing, b"0 0 1 rg 0 0 400 300 re f".to_vec()));
            list.set("XObject", dictionary! { "Other" => other, "Drawing" => drawing });
            list.set("Pattern", dictionary! { "Tiles" => tiles });
            list.set("ExtGState", dictionary! { "Half" => dictionary! { "SMask" => mask } });
            list.set("Font", dictionary! { "Drawn" => drawn, "F1" => helvetica });
        });
        let before = to_bytes(&d).unwrap();
        let file = shrunk(&d, Shrink::Medium);
        let sizes: Vec<_> = pictures(&file).iter().map(size).collect();
        // Those that a page only mentions stay.
        let wanted = if content.contains("Other") { [(300, 225), (300, 225)] } else { [(1600, 1200), (300, 225)] };
        assert!(sizes.iter().all(|s| wanted.contains(s)) && sizes.contains(&(300, 225)), "{what}: {sizes:?}");
        assert_eq!(
            sizes.iter().filter(|s| **s == (300, 225)).count(),
            if content.contains("Other") { 2 } else { 1 },
            "{what}"
        );
        let (average, _) = difference(&look(&before, 1.0), &look(&file, 1.0));
        assert!(average < 1.5, "{what}: {average}");
    }
}

#[test]
fn all_kinds_of_colours() {
    let (w, h) = (500, 400);
    let photo = photo(w, h);
    let rgb = || photo.as_raw().clone();
    let gray = || photo.pixels().map(|p| p.0[0]).collect::<Vec<u8>>();
    let halves = |values: Vec<u8>| values.chunks(2).map(|two| two[0] << 4 | two[1]).collect::<Vec<u8>>();
    let ink = |from: Vec<Object>, to: Vec<Object>| {
        Object::from(
            dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "N" => 1, "C0" => from, "C1" => to },
        )
    };
    let numbers = |all: &[f32]| all.iter().map(|n| (*n).into()).collect::<Vec<Object>>();
    let white = || numbers(&[0.9505, 1.0, 1.089]);
    let usual = || dictionary! { "WhitePoint" => white(), "Gamma" => numbers(&[1.8, 1.8, 1.8]) };
    // Every colour with six steps for red, green and blue.
    let cube: Vec<u8> = (0..216u32).flat_map(|n| [n / 36, n / 6 % 6, n % 6].map(|step| step as u8 * 51)).collect();
    let in_cube = photo.pixels().map(|p| p.0.iter().fold(0, |n, c| n * 6 + (*c as u32 + 25) / 51) as u8).collect();
    let palette = |colors: Vec<u8>| Object::String(colors, lopdf::StringFormat::Hexadecimal);
    let grays: Vec<u8> = (0..16u8).flat_map(|n| [n * 17; 3]).collect();
    let cmyk = || photo.pixels().flat_map(|p| [255 - p.0[0], 255 - p.0[1], 255 - p.0[2], 20]).collect::<Vec<u8>>();
    let wide = rgb().into_iter().flat_map(|c| [c, 77]).collect();
    let inverted = |mut picture: Stream, channels: usize| {
        picture.content.iter_mut().for_each(|c| *c = 255 - *c);
        picture.dict.set("Decode", numbers(&[1.0, 0.0].repeat(channels)));
        picture
    };
    let sixteenths = || halves(gray().into_iter().map(|c| c >> 4).collect());
    let lab = Object::from(vec![
        "Lab".into(),
        dictionary! { "WhitePoint" => white(), "Range" => numbers(&[-100.0, 100.0, -100.0, 100.0]) }.into(),
    ]);
    let separation =
        vec!["Separation".into(), "Ink".into(), "DeviceRGB".into(), ink(numbers(&[1.0; 3]), numbers(&[0.0, 0.2, 0.6]))];
    let indexed = |base: Object, last: i64, colors| vec!["Indexed".into(), base, last.into(), palette(colors)];
    // Those in the first group keep their colours as they are.
    let cases = [
        (true, "gray", loose(w, h, "DeviceGray", 8, gray())),
        (true, "three colours", loose(w, h, "DeviceRGB", 8, rgb())),
        (true, "exact colours", loose(w, h, vec!["CalRGB".into(), usual().into()], 8, rgb())),
        (
            true,
            "exact gray",
            loose(
                w,
                h,
                vec!["CalGray".into(), dictionary! { "WhitePoint" => white(), "Gamma" => 1.8 }.into()],
                8,
                gray(),
            ),
        ),
        (true, "inverted colours", inverted(loose(w, h, "DeviceRGB", 8, rgb()), 3)),
        (false, "16 grays", loose(w, h, "DeviceGray", 4, sixteenths())),
        (false, "fine steps", loose(w, h, "DeviceRGB", 16, wide)),
        (false, "print colours", loose(w, h, "DeviceCMYK", 8, cmyk())),
        (false, "inverted print colours", inverted(loose(w, h, "DeviceCMYK", 8, cmyk()), 4)),
        (false, "a palette", loose(w, h, indexed("DeviceRGB".into(), 215, cube), 8, in_cube)),
        (false, "a small palette", loose(w, h, indexed("DeviceRGB".into(), 15, grays), 4, sixteenths())),
        (false, "one ink", loose(w, h, separation, 8, gray())),
        (false, "colours as people see them", loose(w, h, lab, 8, rgb())),
    ];
    for (stays, what, picture) in cases {
        let d = page_with(picture.clone(), "q 120 0 0 96 100 400 cm /P Do Q");
        let before = look(&to_bytes(&d).unwrap(), 1.5);
        for level in LEVELS {
            let file = shrunk(&d, level);
            let new = &pictures(&file)[0];
            let wanted = [(367, 293), (250, 200), (160, 128)][level as usize - 1];
            assert_eq!(size(new), wanted, "{what}, {level:?}");
            let of = |key: &[u8], picture: &Stream| picture.dict.get(key).ok().cloned();
            if stays {
                assert_eq!(of(b"ColorSpace", new), of(b"ColorSpace", &picture), "{what}");
                assert_eq!(of(b"Decode", new), of(b"Decode", &picture), "{what}");
            } else {
                assert!(of(b"ColorSpace", new).unwrap().as_name().is_ok() && of(b"Decode", new).is_none(), "{what}");
            }
            let (average, _) = difference(&before, &look(&file, 1.5));
            assert!(average < [0.12, 0.25, 0.5][level as usize - 1], "{what}, {level:?}: {average}");
        }
    }
    // A colour profile is a file of its own.
    let d = page_with_parts("q 120 0 0 96 100 400 cm /P Do Q", |doc, list| {
        let profile =
            doc.add_object(Stream::new(dictionary! { "N" => 3, "Alternate" => "DeviceRGB" }, b"profile".to_vec()));
        let picture = loose(w, h, vec!["ICCBased".into(), profile.into()], 8, rgb());
        list.set("XObject", dictionary! { "P" => doc.add_object(picture) });
    });
    let new = lopdf::Document::load_mem(&shrunk(&d, Shrink::Light)).unwrap();
    assert!(new.objects.values().any(|o| o.as_stream().is_ok_and(|s| s.content == b"profile")));
}

#[test]
fn some_pictures_stay_as_they_are() {
    let mut dice = Dice(5);
    let mut noise = |count: usize| (0..count).map(|_| dice.roll(256) as u8).collect::<Vec<u8>>();
    let mut stencil = loose(1600, 1600, "DeviceGray", 1, noise(320_000));
    stencil.dict.remove(b"ColorSpace");
    stencil.dict.set("ImageMask", true);
    let mut keyed = loose(400, 400, "DeviceRGB", 8, noise(480_000));
    keyed.dict.set("Mask", vec![0.into(), 90.into(), 0.into(), 255.into(), 0.into(), 255.into()]);
    let cases = [
        ("a scan in black and white", loose(1600, 1600, "DeviceGray", 1, noise(320_000)), None),
        ("a stencil", stencil, None),
        ("a colour that's invisible", keyed, None),
        ("a mask that has to fit", loose(400, 400, "DeviceRGB", 8, noise(480_000)), Some(true)),
        ("a colour with a name", loose(400, 400, "Mine", 8, noise(480_000)), None),
        ("a tiny one", loose(36, 36, "DeviceRGB", 8, noise(36 * 36 * 3)), None),
    ];
    for (what, picture, matte) in cases {
        let d = page_with_parts("1 0 0 rg q 72 0 0 72 100 400 cm /P Do Q", |doc, list| {
            let mut picture = picture;
            if matte.is_some() {
                let mut mask = picture_of_gray(400, vec![200; 160_000]);
                mask.dict.set("Matte", vec![0.into(), 0.into(), 0.into()]);
                picture.dict.set("SMask", doc.add_object(mask));
            }
            list.set("XObject", dictionary! { "P" => doc.add_object(picture) });
            list.set("ColorSpace", dictionary! { "Mine" => "DeviceRGB" });
        });
        let before = to_bytes(&d).unwrap();
        assert_eq!(pictures(&shrunk(&d, Shrink::Strong)), pictures(&before), "{what}");
    }
    // It's shown small, but it also says how much of a large one is visible, and that one stays.
    let soft = page_with_parts("q 36 0 0 36 20 700 cm /M Do Q q 240 0 0 240 50 150 cm /P Do Q", |doc, list| {
        let mut dice = Dice(5);
        let noise = (0..500 * 500).map(|_| dice.roll(256) as u8).collect();
        let mask = doc.add_object(packed(500, 500, "DeviceGray", noise));
        let mut picture = jpeg(&photo(500, 500), 40);
        picture.dict.set("SMask", mask);
        list.set("XObject", dictionary! { "M" => mask, "P" => doc.add_object(picture) });
    });
    assert_eq!(pictures(&shrunk(&soft, Shrink::Medium)), pictures(&to_bytes(&soft).unwrap()));
    // Nobody knows how large this one would be: it's there, but it isn't shown.
    let d = page_with(jpeg(&photo(800, 600), 95), "");
    assert_eq!(pictures(&shrunk(&d, Shrink::Strong)), pictures(&to_bytes(&d).unwrap()));
}

#[test]
fn a_page_as_large_as_its_photo() {
    // Many programs give every pixel a point, and that makes a page of 33 inches. Nobody looks at it at that size.
    let page = |photo: Stream, content: &str| {
        let builder = PdfBuilder::new().page_with(2400.0, 1800.0, content, |doc, page| {
            let list = dictionary! { "XObject" => dictionary! { "P" => doc.add_object(photo) } };
            page.set("Resources", list);
        });
        open(builder.build())
    };
    let d = page(jpeg(&photo(2400, 1800), 92), "q 2400 0 0 1800 0 0 cm /P Do Q");
    for (level, wanted) in LEVELS.into_iter().zip([(2400, 1800), (2400, 1800), (1584, 1188)]) {
        assert_eq!(size(&pictures(&shrunk(&d, level))[0]), wanted, "{level:?}");
    }
    // A large plan has small letters, so it's treated like any other page.
    let d = page(jpeg(&photo(5000, 100), 92), "q 2400 0 0 48 0 0 cm /P Do Q");
    assert_eq!(size(&pictures(&shrunk(&d, Shrink::Strong))[0]).0, 3200);
}

#[test]
fn damaged_pictures_stay() {
    let mut cut = jpeg(&photo(1200, 900), 90);
    cut.content.truncate(cut.content.len() / 3);
    let mut wrong = jpeg(&photo(1200, 900), 90);
    wrong.dict.set("Width", 600);
    let short = loose(1200, 900, "DeviceRGB", 8, vec![90; 1_000_000]);
    let odd = loose(1200, 900, "DeviceCMYK", 8, vec![90; 1_000_000]);
    let nonsense = loose(1200, 900, "DeviceCMYK", 8, vec![]);
    let flat = loose(1200, 0, "DeviceRGB", 8, vec![90; 1_000_000]);
    let huge = loose(70_000, 100, "DeviceRGB", 8, vec![90; 21_000_000]);
    for (what, picture) in [
        ("cut", cut),
        ("wrong", wrong),
        ("short", short),
        ("odd", odd),
        ("nonsense", nonsense),
        ("flat", flat),
        ("huge", huge),
    ] {
        let d = page_with(picture, "q 72 0 0 54 100 400 cm /P Do Q");
        let before = to_bytes(&d).unwrap();
        let after = shrunk(&d, Shrink::Medium);
        let (average, _) = difference(&look(&before, 1.0), &look(&after, 1.0));
        assert!(average < 0.1, "{what}: {average}");
    }
    for (what, width, height, data) in [
        ("flat", 800, 0, vec![]),
        ("thin", 0, 800, vec![]),
        ("cut", 800, 800, vec![99; 9000]),
        ("none", 800, 800, vec![]),
    ] {
        let d = page_with_parts("q 72 0 0 72 100 400 cm /P Do Q", |doc, list| {
            let mut picture = jpeg(&photo(800, 800), 95);
            picture.dict.set("SMask", doc.add_object(loose(width, height, "DeviceGray", 8, data)));
            list.set("XObject", dictionary! { "P" => doc.add_object(picture) });
        });
        let (before, after) = (to_bytes(&d).unwrap(), shrunk(&d, Shrink::Medium));
        let (average, _) = difference(&look(&before, 1.0), &look(&after, 1.0));
        assert!(average < 0.1, "a mask that's {what}: {average}");
    }
}

#[test]
fn nothing_is_left_over() {
    let d = page_with_parts("q 72 0 0 54 100 400 cm /P Do Q", |doc, list| {
        let mut part = |text: &str| doc.add_object(Stream::new(dictionary! { "N" => 4 }, text.as_bytes().to_vec()));
        let (profile, note, large) = (part("left over: profile"), part("left over: note"), part("left over: large"));
        let mut picture = loose(600, 450, vec!["ICCBased".into(), profile.into()], 8, vec![60; 600 * 450 * 4]);
        picture.dict.set("Metadata", note);
        picture.dict.set("Alternates", vec![dictionary! { "Image" => large }.into()]);
        list.set("XObject", dictionary! { "P" => doc.add_object(picture) });
    });
    let new = lopdf::Document::load_mem(&shrunk(&d, Shrink::Light)).unwrap();
    let streams = new.objects.values().filter_map(|o| o.as_stream().ok());
    assert_eq!(streams.filter(|s| s.content.starts_with(b"left over")).count(), 0);
}

#[test]
fn scans_in_jpeg_2000() {
    let photo = common::editing::sample("photo.jp2");
    let page = |change: fn(&mut Dictionary)| {
        // It says itself which colours it has.
        let mut dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 400, "Height" => 300 };
        dict.set("Filter", "JPXDecode");
        change(&mut dict);
        page_with(Stream::new(dict, photo.clone()), "q 96 0 0 72 100 400 cm /P Do Q")
    };
    let d = page(|_| {});
    let file = shrunk(&d, Shrink::Strong);
    let new = &pictures(&file)[0];
    assert_eq!((size(new), filter(new)), ((128, 96), "DCTDecode".into()));
    assert_eq!(new.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceRGB");
    let (average, _) = difference(&look(&to_bytes(&d).unwrap(), 1.0), &look(&file, 1.0));
    assert!(average < 0.1, "{average}");
    // This one would have what's visible in the same data.
    let d = page(|dict| dict.set("SMaskInData", 1));
    assert_eq!(pictures(&shrunk(&d, Shrink::Strong)), pictures(&to_bytes(&d).unwrap()));
}

#[test]
fn drawings_stay_sharp() {
    // Thin lines and flat areas, as in a screenshot or a chart.
    let color = |x: u32, y: u32| match (x % 40, y % 25) {
        (0, _) | (_, 0) => [20, 20, 20],
        _ if (x / 40 + y / 25) % 3 == 0 => [240, 190, 30],
        _ => [250, 250, 250],
    };
    let chart = RgbImage::from_fn(400, 300, |x, y| color(x, y).into());
    // 110 pixels for each inch: too many for the strongest level only.
    let place = "q 261.8 0 0 196.4 100 400 cm /P Do Q";
    let d = page_with(picture(400, 300, "DeviceRGB", chart.as_raw().clone()), place);
    for level in [Shrink::Light, Shrink::Medium] {
        let file = shrunk(&d, level);
        let new = &pictures(&file)[0];
        assert_eq!((size(new), filter(new)), ((400, 300), "FlateDecode".into()), "{level:?}");
        assert!(new.content.len() < 10_000);
        assert!(look(&file, 2.0).bgra == look(&to_bytes(&d).unwrap(), 2.0).bgra, "{level:?}");
    }
    // Leaving out a tenth of the pixels would only blur it.
    assert_eq!(size(&pictures(&shrunk(&d, Shrink::Strong))[0]), (400, 300));
    // A small photo in it doesn't change that, even if a JPEG takes a little less.
    for (rows, wanted) in [(60, "FlateDecode"), (240, "DCTDecode")] {
        let mut mixed = chart.clone();
        photo(400, rows).enumerate_pixels().for_each(|(x, y, color)| mixed.put_pixel(x, y, *color));
        let d = page_with(picture(400, 300, "DeviceRGB", mixed.into_raw()), place);
        assert_eq!(filter(&pictures(&shrunk(&d, Shrink::Light))[0]), wanted);
    }
}

#[test]
fn pictures_added_here_shrink_too() {
    let mut d = page_with_parts("", |_, _| {});
    let mut png = std::io::Cursor::new(vec![]);
    photo(1600, 1200).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let picture = std::sync::Arc::new(Picture::read(png.get_ref()).unwrap());
    let item = Item::picture(&picture).placed(&d.pages[0], Rect::new(100.0, 100.0, 388.0, 316.0));
    d.set_edit(d.pages[0].id, None, Some(Edit::Item(item)));
    let before = to_bytes(&d).unwrap();
    let file = shrunk(&d, Shrink::Medium);
    let [new] = &pictures(&file)[..] else { panic!("one picture") };
    assert_eq!((size(new), filter(new)), ((600, 450), "DCTDecode".into()));
    assert!(!new.dict.has(b"DecodeParms"), "{:?}", new.dict);
    assert!(file.len() * 20 < before.len(), "{} after {}", file.len(), before.len());
    let (average, _) = difference(&look(&before, 1.0), &look(&file, 1.0));
    assert!(average < 0.6, "{average}");
}
