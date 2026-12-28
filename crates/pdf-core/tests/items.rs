//! Pictures and drawings on a page: they're where they were put, and look the same in the saved file.

mod common;

use common::{Dice, PdfBuilder, open, pixel, text_page};
use image::{DynamicImage, GrayImage, ImageEncoder, ImageFormat, RgbImage, RgbaImage, codecs, metadata::Orientation};
use pdf_core::{
    Bitmap, Document, Edit, Item, NotAPicture, OpenError, Page, Picture, Source, What, draw, draw_item,
    kurbo::{Point, Rect, Shape, Size, Vec2},
    smooth, to_bytes,
};
use std::{io::Cursor, sync::Arc, time::Instant};

const RED: [u8; 3] = [220, 30, 30];
const GREEN: [u8; 3] = [30, 160, 60];
const BLUE: [u8; 3] = [30, 60, 200];
const YELLOW: [u8; 3] = [240, 200, 20];

/// Four coloured quarters: red and green, and below them blue and yellow.
fn quarters(width: u32, height: u32) -> DynamicImage {
    let color = |x, y| match (x < width / 2, y < height / 2) {
        (true, true) => RED,
        (false, true) => GREEN,
        (true, false) => BLUE,
        (false, false) => YELLOW,
    };
    RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b] = color(x, y);
        [r, g, b, 255].into()
    })
    .into()
}

fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn png(image: &DynamicImage) -> Vec<u8> {
    encoded(image, ImageFormat::Png)
}

fn jpeg(image: &DynamicImage) -> Vec<u8> {
    let mut out = vec![];
    codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&image.to_rgb8()).unwrap();
    out
}

fn read(file: &[u8]) -> Arc<Picture> {
    Arc::new(Picture::read(file).unwrap())
}

/// Puts something on a page. The area is in points from the page's top left, as you see it.
fn put(d: &mut Document, page: usize, item: Item, area: Rect) -> usize {
    let item = item.placed(&d.pages[page], area);
    d.set_edit(d.pages[page].id, None, Some(Edit::Item(item)))
}

/// The same for something that already has its place.
fn put_as_it_is(d: &mut Document, item: Item) -> usize {
    d.set_edit(d.pages[0].id, None, Some(Edit::Item(item)))
}

fn is_close(a: [u8; 3], b: [u8; 3], by: u8) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= by)
}

/// Checks the middle of each quarter of an area, given in points.
fn check_quarters(b: &Bitmap, scale: f64, area: Rect, wanted: [[u8; 3]; 4]) {
    let at = |x: f64, y: f64| area.origin() + Vec2::new(area.width() * x, area.height() * y);
    let places = [at(0.25, 0.25), at(0.75, 0.25), at(0.25, 0.75), at(0.75, 0.75)];
    let found = places.map(|p| pixel(b, p.x * scale, p.y * scale));
    assert!(found.iter().zip(&wanted).all(|(a, b)| is_close(*a, *b, 12)), "{found:?} instead of {wanted:?}");
}

/// The page as it is in the saved file.
fn saved(d: &Document) -> Document {
    open(to_bytes(d).unwrap())
}

fn blank() -> Document {
    open(PdfBuilder::new().page(200.0, 100.0, "").build())
}

/// The pictures in a file, with their settings.
fn pictures(file: &[u8]) -> Vec<lopdf::Stream> {
    let doc = lopdf::Document::load_mem(file).unwrap();
    let streams = doc.objects.values().filter_map(|o| o.as_stream().ok());
    streams
        .filter(|s| s.dict.get(b"Subtype").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"Image")))
        .cloned()
        .collect()
}

#[test]
fn a_picture_is_where_it_was_put() {
    for file in [png(&quarters(40, 20)), jpeg(&quarters(64, 32))] {
        let mut d = open(PdfBuilder::new().page(200.0, 100.0, "0.5 g 0 0 200 100 re f 0 g 0 0 5 5 re f").build());
        let area = Rect::new(50.0, 30.0, 130.0, 70.0);
        put(&mut d, 0, Item::picture(&read(&file)), area);
        for d in [&d, &saved(&d)] {
            let b = draw(&d.pages[0], 2.0, None).unwrap();
            check_quarters(&b, 2.0, area, [RED, GREEN, BLUE, YELLOW]);
            for (x, y) in [(48.0, 50.0), (132.0, 50.0), (90.0, 28.0), (90.0, 72.0)] {
                assert!(is_close(pixel(&b, x * 2.0, y * 2.0), [128; 3], 2), "{x},{y}");
            }
        }
    }
}

#[test]
fn a_picture_is_upright_on_a_turned_page() {
    let picture = read(&png(&quarters(40, 20)));
    for own in [0, 90, 180, 270] {
        let file = PdfBuilder::new().page_with(300.0, 400.0, "2 0 0 2 0 0 cm q", |_, page| {
            page.set("CropBox", vec![20.into(), 30.into(), 280.into(), 370.into()]);
            page.set("Rotate", own);
        });
        let mut d = open(file.build());
        let id = d.pages[0].id;
        for _ in 0..4 {
            let area = Rect::new(50.0, 60.0, 130.0, 100.0);
            let slot = put(&mut d, 0, Item::picture(&picture), area);
            check_quarters(&draw(&d.pages[0], 1.0, None).unwrap(), 1.0, area, [RED, GREEN, BLUE, YELLOW]);
            d.set_edit(id, Some(slot), None);
            d.rotate(&[id], 1);
        }
    }
}

#[test]
fn each_one_has_its_own_place() {
    let mut d = blank();
    let picture = read(&png(&quarters(40, 20)));
    let areas = [(10.0, 10.0), (100.0, 10.0), (10.0, 60.0)].map(|at| Rect::from_origin_size(at, (60.0, 30.0)));
    put(&mut d, 0, Item::picture(&picture), areas[0]);
    let ink = Item::ink(&[vec![Point::new(0.0, 0.0), Point::new(60.0, 0.0)]], 10.0, BLUE);
    let line = put(&mut d, 0, ink, areas[1]);
    put(&mut d, 0, Item::picture(&picture), areas[2]);
    let check = |page: &Page, line: [u8; 3]| {
        let b = draw(page, 1.0, None).unwrap();
        check_quarters(&b, 1.0, areas[0], [RED, GREEN, BLUE, YELLOW]);
        check_quarters(&b, 1.0, areas[2], [RED, GREEN, BLUE, YELLOW]);
        assert!(is_close(pixel(&b, 130.0, 25.0), line, 2), "{:?}", pixel(&b, 130.0, 25.0));
    };
    check(&d.pages[0], BLUE);
    check(&d.pages[0].without(line), [255; 3]);
    check(&saved(&d).pages[0], BLUE);
}

#[test]
fn transparent_png() {
    let clear = |x: u32| if x < 20 { [0, 0, 0, 0] } else { [0, 0, 0, 128] };
    let picture = read(&png(&RgbaImage::from_fn(40, 20, |x, _| clear(x).into()).into()));
    let mut d = open(PdfBuilder::new().page(200.0, 100.0, "1 0 0 rg 0 0 200 100 re f").build());
    put(&mut d, 0, Item::picture(&picture), Rect::new(50.0, 30.0, 130.0, 70.0));
    let b = draw(&saved(&d).pages[0], 1.0, None).unwrap();
    assert_eq!(pixel(&b, 70.0, 50.0), [255, 0, 0]);
    assert!(is_close(pixel(&b, 110.0, 50.0), [127, 0, 0], 2), "{:?}", pixel(&b, 110.0, 50.0));
}

#[test]
fn a_photo_keeps_its_data() {
    let photo = jpeg(&quarters(64, 32));
    let mut d = blank();
    put(&mut d, 0, Item::picture(&read(&photo)), Rect::new(0.0, 0.0, 80.0, 40.0));
    let [one] = &pictures(&to_bytes(&d).unwrap())[..] else { panic!("one picture") };
    assert!(one.content == photo, "it was written again");
    assert!(one.dict.get(b"SMask").is_err());
    // Without anything transparent, there's nothing to say about it.
    let mut d = blank();
    put(&mut d, 0, Item::picture(&read(&png(&quarters(40, 20)))), Rect::new(0.0, 0.0, 80.0, 40.0));
    assert_eq!(pictures(&to_bytes(&d).unwrap()).len(), 1);
}

#[test]
fn a_photo_doesnt_say_where_it_was_taken() {
    let photo = jpeg(&quarters(64, 32));
    let note = |kind: u8, text: &[u8]| {
        let length = (text.len() as u16 + 2).to_be_bytes();
        [&[0xff, kind], &length[..], text].concat()
    };
    // From the camera, from Photoshop, and a comment.
    let notes = [(0xe1, &b"Exif\0\0 N 44 48 E 20 27"[..]), (0xed, b"Photoshop 3.0 N 44 48"), (0xfe, b"at N 44 48")];
    let notes = notes.map(|(kind, text)| note(kind, text)).concat();
    let told = [&photo[..2], &notes, &photo[2..]].concat();
    let mut d = blank();
    put(&mut d, 0, Item::picture(&read(&told)), Rect::new(0.0, 0.0, 80.0, 40.0));
    let [one] = &pictures(&to_bytes(&d).unwrap())[..] else { panic!("one picture") };
    assert!(one.content == photo, "only the notes are gone");
}

/// Adds a note to a photo that says how the camera was held.
fn held(photo: &[u8], how: u8) -> Vec<u8> {
    let note = [&b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0"[..], &[how, 0, 0, 0], &[0; 4]].concat();
    let length = (note.len() as u16 + 2).to_be_bytes();
    [&photo[..2], &[0xff, 0xe1], &length, &note, &photo[2..]].concat()
}

#[test]
fn photos_are_the_right_way_up() {
    for how in 1..=8 {
        let photo = held(&jpeg(&quarters(64, 32)), how);
        let mut wanted = quarters(64, 32);
        wanted.apply_orientation(Orientation::from_exif(how).unwrap());
        let picture = read(&photo);
        assert_eq!((picture.width, picture.height), (wanted.width(), wanted.height()), "{how}");
        let mut d = blank();
        let area = Rect::from_origin_size((20.0, 10.0), (wanted.width() as f64, wanted.height() as f64));
        put(&mut d, 0, Item::picture(&picture), area);
        let wanted = wanted.to_rgb8();
        let (w, h) = (wanted.width(), wanted.height());
        let places = [(w / 4, h / 4), (3 * w / 4, h / 4), (w / 4, 3 * h / 4), (3 * w / 4, 3 * h / 4)];
        let wanted = places.map(|(x, y)| wanted.get_pixel(x, y).0);
        check_quarters(&draw(&d.pages[0], 1.0, None).unwrap(), 1.0, area, wanted);
    }
}

#[test]
fn a_plain_png_keeps_its_data() {
    let file = png(&DynamicImage::ImageRgb8(quarters(40, 20).to_rgb8()));
    let mut d = blank();
    // Something behind the end doesn't matter.
    put(&mut d, 0, Item::picture(&read(&[&file[..], b"more"].concat())), Rect::new(0.0, 0.0, 80.0, 40.0));
    let [one] = &pictures(&to_bytes(&d).unwrap())[..] else { panic!("one picture") };
    assert!(file.windows(one.content.len()).any(|part| part == one.content), "it was written again");
    check_quarters(
        &draw(&d.pages[0], 1.0, None).unwrap(),
        1.0,
        Rect::new(0.0, 0.0, 80.0, 40.0),
        [RED, GREEN, BLUE, YELLOW],
    );
}

#[test]
fn all_kinds_of_pixels() {
    let grey = |x: u32, _| [if x < 20 { 60 } else { 200 }].into();
    let grey: DynamicImage = GrayImage::from_fn(40, 20, grey).into();
    let kinds: [(&str, DynamicImage); 6] = [
        ("8 bits of grey", grey.clone()),
        ("grey and transparent", DynamicImage::ImageLumaA8(grey.to_luma_alpha8())),
        ("16 bits of grey", DynamicImage::ImageLuma16(grey.to_luma16())),
        ("16 bits of colour", DynamicImage::ImageRgb16(grey.to_rgb16())),
        ("16 bits of colour and transparent", DynamicImage::ImageRgba16(grey.to_rgba16())),
        ("colour", DynamicImage::ImageRgb8(grey.to_rgb8())),
    ];
    let mut files: Vec<_> = kinds.iter().map(|(name, image)| (*name, png(image))).collect();
    files.push(("a grey photo", {
        let mut out = vec![];
        codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&grey).unwrap();
        out
    }));
    for (name, file) in files {
        let mut d = blank();
        put(&mut d, 0, Item::picture(&read(&file)), Rect::new(50.0, 30.0, 130.0, 70.0));
        let b = draw(&saved(&d).pages[0], 1.0, None).unwrap();
        let found = (pixel(&b, 70.0, 50.0), pixel(&b, 110.0, 50.0));
        assert!(is_close(found.0, [60; 3], 4) && is_close(found.1, [200; 3], 4), "{name}: {found:?}");
    }
}

#[test]
fn colours_stay_what_they_are() {
    let red = |profile: &str| {
        let profile = std::fs::read(format!("/System/Library/ColorSync/Profiles/{profile}.icc")).unwrap();
        let image = RgbaImage::from_pixel(8, 8, [200, 60, 40, 255].into());
        let mut file = vec![];
        let mut encoder = codecs::png::PngEncoder::new(&mut file);
        encoder.set_icc_profile(profile).unwrap();
        encoder.write_image(image.as_raw(), 8, 8, image::ExtendedColorType::Rgba8).unwrap();
        let mut d = blank();
        put(&mut d, 0, Item::picture(&read(&file)), Rect::new(0.0, 0.0, 80.0, 80.0));
        let [one] = &pictures(&to_bytes(&d).unwrap())[..] else { panic!("one picture") };
        let kind = one.dict.get(b"ColorSpace").unwrap().clone();
        (pixel(&draw(&saved(&d).pages[0], 1.0, None).unwrap(), 40.0, 40.0), kind)
    };
    // Photos from an iPhone and screenshots describe their colours like this. These are the names that the same red
    // has on ordinary screens.
    let (found, kind) = red("Display P3");
    assert!(is_close(found, [218, 43, 28], 6), "{found:?}");
    assert!(kind.as_array().is_ok(), "{kind:?}");
    // One for another kind of picture doesn't mean anything.
    let (found, kind) = red("Generic CMYK Profile");
    assert!(is_close(found, [200, 60, 40], 2), "{found:?}");
    assert!(kind.as_name().is_ok(), "{kind:?}");
}

#[test]
fn photos_for_print() {
    // It has four colours for each pixel, and in the file they're the other way round.
    let photo = common::editing::sample("print-colours.jpg");
    let mut d = blank();
    let area = Rect::new(20.0, 10.0, 100.0, 90.0);
    put(&mut d, 0, Item::picture(&read(&photo)), area);
    let b = draw(&saved(&d).pages[0], 1.0, None).unwrap();
    let is_mostly = |x: f64, y: f64, wanted: [bool; 3]| {
        let found = pixel(&b, area.x0 + x * 80.0, area.y0 + y * 80.0);
        (0..3).all(|i| if wanted[i] { found[i] > 150 } else { found[i] < 120 })
    };
    assert!(is_mostly(0.25, 0.25, [true, false, false]) && is_mostly(0.75, 0.25, [false, true, false]));
    assert!(is_mostly(0.25, 0.75, [false, false, true]) && is_mostly(0.75, 0.75, [true, true, false]));
    // Programs don't agree which way round the four colours are, so there are only three in the file.
    let [one] = &pictures(&to_bytes(&d).unwrap())[..] else { panic!("one picture") };
    assert_eq!(one.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceRGB");
    assert_eq!(one.dict.get(b"Filter").unwrap().as_name().unwrap(), b"FlateDecode");
}

/// A PNG that shows a rough picture first, for slow connections.
fn interlaced(image: &RgbImage) -> Vec<u8> {
    let mut rows = vec![];
    for (x, y, wide, tall) in
        [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
    {
        for y in (y..image.height()).step_by(tall) {
            rows.push(0);
            (x..image.width()).step_by(wide).for_each(|x| rows.extend(image.get_pixel(x, y).0));
        }
    }
    let mut packed = lopdf::Stream::new(Default::default(), rows);
    packed.compress().unwrap();
    let checksum = |data: &[u8]| {
        !data.iter().fold(!0u32, |sum, byte| {
            (0..8).fold(sum ^ *byte as u32, |sum, _| if sum & 1 == 1 { sum >> 1 ^ 0xedb8_8320 } else { sum >> 1 })
        })
    };
    let part = |kind: &[u8], data: &[u8]| {
        let all = [kind, data].concat();
        [&(data.len() as u32).to_be_bytes(), &all[..], &checksum(&all).to_be_bytes()].concat()
    };
    let size = [image.width().to_be_bytes(), image.height().to_be_bytes()].concat();
    let head = [&size[..], &[8, 2, 0, 0, 1]].concat();
    [&b"\x89PNG\r\n\x1a\n"[..], &part(b"IHDR", &head), &part(b"IDAT", &packed.content), &part(b"IEND", b"")].concat()
}

#[test]
fn interlaced_png() {
    let mut d = blank();
    let area = Rect::new(20.0, 10.0, 180.0, 90.0);
    put(&mut d, 0, Item::picture(&read(&interlaced(&quarters(40, 20).to_rgb8()))), area);
    check_quarters(&draw(&saved(&d).pages[0], 1.0, None).unwrap(), 1.0, area, [RED, GREEN, BLUE, YELLOW]);
}

#[test]
fn other_files_are_refused() {
    let pdf = common::simple("A", 1);
    let mut huge = png(&quarters(4, 4));
    huge[16..24].copy_from_slice(&[0, 1, 0x86, 0xa0, 0, 1, 0x86, 0xa0]);
    for file in [&b""[..], b"hello", &pdf, &huge, &png(&quarters(40, 20))[..60]] {
        assert_eq!(Picture::read(file).err(), Some(NotAPicture::Unreadable));
    }
}

#[test]
fn a_picture_is_not_a_pdf() {
    for file in [png(&quarters(40, 20)), jpeg(&quarters(64, 32))] {
        assert_eq!(Source::from_bytes("a.pdf", file, None).err(), Some(OpenError::Picture));
    }
}

#[test]
fn damaged_pictures_do_no_harm() {
    let mut dice = Dice(7);
    for file in [png(&quarters(40, 20)), jpeg(&quarters(64, 32)), held(&jpeg(&quarters(64, 32)), 6)] {
        let mut drawn = 0;
        for _ in 0..300 {
            let mut damaged = file.clone();
            for _ in 0..=dice.roll(4) {
                let at = dice.roll(damaged.len());
                damaged[at] = dice.roll(256) as u8;
            }
            if dice.roll(4) == 0 {
                damaged.truncate(dice.roll(file.len()));
            }
            let Ok(picture) = Picture::read(&damaged) else { continue };
            let mut d = blank();
            put(&mut d, 0, Item::picture(&Arc::new(picture)), Rect::new(0.0, 0.0, 80.0, 40.0));
            draw(&d.pages[0], 0.5, None).unwrap();
            drawn += 1;
        }
        assert!(drawn > 0);
    }
}

#[test]
fn a_picture_on_several_pages_is_stored_once() {
    let mut d = open(PdfBuilder::new().page(200.0, 100.0, "").page(200.0, 100.0, "").page(200.0, 100.0, "").build());
    let clear = RgbaImage::from_fn(40, 20, |x, y| [x as u8, y as u8, 9, 100 + x as u8].into());
    let picture = read(&png(&clear.into()));
    for page in 0..3 {
        put(&mut d, page, Item::picture(&picture), Rect::new(0.0, 0.0, 80.0, 40.0));
        put(&mut d, page, Item::picture(&picture), Rect::new(50.0, 50.0, 90.0, 70.0));
    }
    // Its colours, and how transparent they are.
    assert_eq!(pictures(&to_bytes(&d).unwrap()).len(), 2);
}

#[test]
fn the_page_keeps_what_was_on_it() {
    let file = PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, &text_page("Boarding pass")).build();
    let mut d = open(file);
    put(&mut d, 0, Item::picture(&read(&png(&quarters(40, 20)))), Rect::new(100.0, 300.0, 180.0, 340.0));
    let page = &d.pages[0];
    assert_eq!(page.boxes().iter().map(|b| b.text.text()).collect::<Vec<_>>(), ["Boarding pass"]);
    let again = saved(&d);
    assert_eq!(again.pages[0].boxes().iter().map(|b| b.text.text()).collect::<Vec<_>>(), ["Boarding pass"]);
    // Changing the text goes together with it, whichever came first.
    let mut b = (*page.boxes()[0].text).clone();
    pdf_core::PageFonts::new(&page.source, 0).type_in(&mut b, 0..8, "Landing", None);
    let id = page.id;
    d.set_edit(id, None, Some(Edit::Text(b)));
    let texts = |d: &Document| d.pages[0].boxes().iter().map(|b| (b.slot, b.text.text())).collect::<Vec<_>>();
    assert_eq!(texts(&d), [(Some(1), "Landing pass".into())]);
    assert_eq!(texts(&saved(&d)), [(None, "Landing pass".into())]);
    let b = draw(&saved(&d).pages[0], 1.0, None).unwrap();
    check_quarters(&b, 1.0, Rect::new(100.0, 300.0, 180.0, 340.0), [RED, GREEN, BLUE, YELLOW]);
}

// Drawings

fn wave() -> Vec<Point> {
    (0..60).map(|i| Point::new(20.0 + i as f64 * 2.0, 50.0 + 25.0 * (i as f64 / 6.0).sin())).collect()
}

#[test]
fn a_drawing_goes_through_its_points() {
    let mut d = blank();
    let item = Item::ink(&[wave(), vec![Point::new(180.0, 20.0)]], 3.0, [20, 40, 160]);
    // It's as large as its lines.
    assert!((item.size.width - (163.0)).abs() < 0.01, "{:?}", item.size);
    let area = Rect::from_origin_size((18.5, 18.5), item.size);
    put(&mut d, 0, item, area);
    for d in [&d, &saved(&d)] {
        let b = draw(&d.pages[0], 4.0, None).unwrap();
        for p in wave() {
            assert!(is_close(pixel(&b, p.x * 4.0, p.y * 4.0), [20, 40, 160], 3), "{p:?}");
            // Well away from the line, there's nothing.
            assert_eq!(pixel(&b, p.x * 4.0, 90.0 * 4.0), [255; 3]);
        }
        // One click makes a dot.
        assert!(is_close(pixel(&b, 720.0, 80.0), [20, 40, 160], 3));
        assert_eq!(pixel(&b, 728.0, 80.0), [255; 3]);
    }
}

#[test]
fn a_drawing_is_where_it_was_drawn() {
    let mut d = blank();
    let to_view = d.pages[0].to_view();
    let points: Vec<Point> = wave().iter().map(|p| to_view.inverse() * *p).collect();
    put_as_it_is(&mut d, Item::ink(&[points], 3.0, GREEN));
    let b = draw(&d.pages[0], 4.0, None).unwrap();
    assert!(wave().iter().all(|p| is_close(pixel(&b, p.x * 4.0, p.y * 4.0), GREEN, 3)));
}

#[test]
fn a_change_can_be_shown_before_its_made() {
    let mut d = blank();
    let area = Rect::new(20.0, 20.0, 80.0, 50.0);
    let line = |color| Item::ink(&[vec![Point::new(0.0, 0.0), Point::new(90.0, 60.0)]], 8.0, color);
    put(&mut d, 0, Item::picture(&read(&png(&quarters(40, 20)))), area);
    put(&mut d, 0, line(RED), area);
    let (page, new) = (d.pages[0].clone(), line(BLUE).placed(&d.pages[0], area));
    let picture = |page: &Page| draw(page, 2.0, None).unwrap().bgra;
    // In its place: the line is still above the picture. With another one on top, that's the last.
    for slot in [0, 1, 2] {
        let slot = Some(slot).filter(|slot| *slot < 2);
        let shown = page.with(slot, Edit::Item(new.clone()));
        let mut d = d.clone();
        d.set_edit(page.id, slot, Some(Edit::Item(new.clone())));
        assert_eq!(shown.edits().len(), d.pages[0].edits().len());
        assert!(picture(&shown) == picture(&d.pages[0]) && picture(&shown) != picture(&page), "{slot:?}");
    }
    assert_eq!(page.edits().len(), 2, "the page itself is as it was");
}

#[test]
fn drawings_have_no_corners() {
    // The pointer is only seen now and then, so there are corners between the places.
    let square = [(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)].map(Point::from);
    let mut d = blank();
    let item = Item::ink(&[square.to_vec()], 2.0, [0; 3]);
    let area = Rect::from_origin_size((49.0, 29.0), item.size);
    put(&mut d, 0, item, area);
    let b = draw(&d.pages[0], 4.0, None).unwrap();
    assert_eq!(pixel(&b, 89.5 * 4.0, 30.5 * 4.0), [255; 3], "a sharp corner");
    assert_eq!(pixel(&b, 50.0 * 4.0, 30.0 * 4.0), [0; 3], "it begins where the pointer did");
    // Some programs leave out lines without any length, so a dot has one.
    let dot = smooth(&[Point::new(5.0, 5.0)]).bounding_box();
    assert!(dot.width() > 0.0 && dot.width() < 0.05);
}

#[test]
fn colour_and_thickness_can_be_changed() {
    let mut d = blank();
    // It's a bit larger than it was drawn, and its lines are thicker, too.
    let ink = Item::ink(&[wave()], 2.0, RED);
    let ink = ink.clone().placed(&d.pages[0], Rect::from_origin_size((20.0, 10.0), ink.size * 1.25));
    assert_eq!((ink.color(), ink.line_width().map(|w| (w * 1e6).round())), (Some(RED), Some(2.5e6)));
    let new = ink.with_color(BLUE).with_line_width(8.0);
    assert_eq!((new.color(), new.line_width().map(|w| (w * 1e6).round())), (Some(BLUE), Some(8e6)));
    // The line is where it was.
    let points = |item: &Item| match &item.what {
        What::Ink(ink) => ink.strokes[0].iter().map(|p| item.frame * *p).collect::<Vec<_>>(),
        _ => unreachable!(),
    };
    assert!(points(&ink).iter().zip(points(&new)).all(|(a, b)| a.distance(b) < 1e-9));
    let (slot, places) = (put_as_it_is(&mut d, new.clone()), points(&ink));
    let on_page = d.pages[0].to_view();
    let b = draw(&d.pages[0], 4.0, None).unwrap();
    for p in places.iter().map(|p| on_page * *p) {
        assert!(is_close(pixel(&b, p.x * 4.0, p.y * 4.0), BLUE, 3), "{p:?}");
        assert!(is_close(pixel(&b, p.x * 4.0, (p.y + 3.4) * 4.0), BLUE, 3), "not thick enough at {p:?}");
    }
    assert_eq!(slot, 0);
    // Pictures have neither, and marker has no lines.
    let picture = Item::picture(&read(&png(&quarters(4, 4))));
    assert_eq!((picture.color(), picture.line_width()), (None, None));
    assert_eq!((picture.with_color(RED), picture.with_line_width(3.0)), (picture.clone(), picture));
    let corners = [(20.0, 20.0), (60.0, 20.0), (60.0, 30.0), (20.0, 30.0)].map(Point::from);
    let marker = Item::highlight(&[corners], YELLOW);
    assert_eq!((marker.color(), marker.line_width()), (Some(YELLOW), None));
    assert_eq!((marker.with_color(RED), marker.with_line_width(3.0)), (Item::highlight(&[corners], RED), marker));
}

// Where they are

#[test]
fn only_the_lines_of_a_drawing_can_be_clicked() {
    let d = blank();
    let page = &d.pages[0];
    let on_page = |x: f64, y: f64| page.to_view().inverse() * Point::new(x, y);
    let ink = Item::ink(&[wave()], 3.0, [0; 3]);
    let area = Rect::from_origin_size((18.5, 23.5), ink.size);
    let ink = ink.placed(page, area);
    let p = wave()[10];
    assert!(ink.is_at(on_page(p.x, p.y), 0.0));
    assert!(ink.is_at(on_page(p.x, p.y + 6.0), 6.0));
    assert!(!ink.is_at(on_page(60.0, 30.0), 3.0), "inside of its outline, but not on a line");
    let picture = Item::picture(&read(&png(&quarters(40, 20)))).placed(page, Rect::new(50.0, 30.0, 130.0, 70.0));
    assert!(picture.is_at(on_page(90.0, 50.0), 0.0) && picture.is_at(on_page(51.0, 31.0), 0.0));
    assert!(!picture.is_at(on_page(48.0, 50.0), 0.0) && picture.is_at(on_page(48.0, 50.0), 3.0));
}

/// What an item covers, in points from the page's top left.
fn seen(page: &Page, item: &Item) -> Rect {
    (page.to_view() * item.frame).transform_rect_bbox(Rect::from_origin_size(Point::ZERO, item.size))
}

#[test]
fn resizing_keeps_the_shape_and_the_other_corner() {
    let mut d = blank();
    let id = d.pages[0].id;
    for _ in 0..4 {
        let page = d.pages[0].clone();
        let on_page = |p: Point| page.to_view().inverse() * p;
        let item = Item::picture(&read(&png(&quarters(40, 20)))).placed(&page, Rect::new(20.0, 30.0, 60.0, 50.0));
        let near =
            |a: Rect, b: Rect| (a.origin() - b.origin()).hypot() + (a.size() - b.size()).to_vec2().hypot() < 1e-6;
        let to = |right, bottom, x, y| seen(&page, &item.resized(right, bottom, on_page(Point::new(x, y))));
        assert!(near(to(true, true, 100.0, 70.0), Rect::new(20.0, 30.0, 100.0, 70.0)));
        assert!(near(to(false, false, 40.0, 40.0), Rect::new(40.0, 40.0, 60.0, 50.0)));
        assert!(near(to(true, false, 100.0, 10.0), Rect::new(20.0, 10.0, 100.0, 50.0)));
        assert!(near(to(false, true, 40.0, 40.0), Rect::new(40.0, 30.0, 60.0, 40.0)));
        // Off the diagonal, it still has the same shape.
        let odd = to(true, true, 100.0, 30.0);
        assert!((odd.width() - 2.0 * odd.height()).abs() < 1e-6 && odd.origin() == Point::new(20.0, 30.0), "{odd:?}");
        // It can't be turned over, or get too small to find again.
        let tiny = to(true, true, -50.0, -50.0);
        assert!(
            tiny.height() >= 3.9
                && tiny.height() < 6.0
                && near(tiny.with_size(Size::ZERO), Rect::new(20.0, 30.0, 20.0, 30.0))
        );
        d.rotate(&[id], 1);
    }
}

#[test]
fn an_item_alone_looks_as_on_the_page() {
    let mut d = blank();
    let id = d.pages[0].id;
    let clear = RgbaImage::from_fn(40, 20, |x, _| if x < 20 { [10, 200, 30, 255] } else { [200, 0, 0, 51] }.into());
    for turns in 0..4 {
        let page = d.pages[0].clone();
        let item = Item::picture(&read(&png(&clear.clone().into()))).placed(&page, Rect::new(20.0, 30.0, 60.0, 50.0));
        // As it is, and after the page was turned again.
        for again in 0..4 {
            let mut turned = page.as_ref().clone();
            turned.turns = (turned.turns + again) % 4;
            let b = draw_item(&item, turned.to_view(), 2.0).unwrap();
            let (long, short) = (80, 40);
            assert_eq!((b.width, b.height), if again % 2 == 0 { (long, short) } else { (short, long) });
            let (w, h) = (b.width as f64, b.height as f64);
            let first = [(0.25, 0.5), (0.5, 0.25), (0.75, 0.5), (0.5, 0.75)][again as usize];
            let alpha = |x: f64, y: f64| b.bgra[((y * h) as usize * b.width as usize + (x * w) as usize) * 4 + 3];
            assert_eq!(pixel(&b, first.0 * w, first.1 * h), [10, 200, 30], "{turns} {again}");
            assert_eq!(alpha(first.0, first.1), 255);
            let (x, y) = (1.0 - first.0, 1.0 - first.1);
            assert!(
                alpha(x, y).abs_diff(51) <= 1 && is_close(pixel(&b, x * w, y * h), [200, 0, 0], 3),
                "{turns} {again}"
            );
        }
        d.rotate(&[id], 1);
    }
}

#[test]
fn nothing_is_left_after_taking_it_away() {
    let mut d = blank();
    let id = d.pages[0].id;
    let slot = put(&mut d, 0, Item::picture(&read(&png(&quarters(40, 20)))), Rect::new(0.0, 0.0, 80.0, 40.0));
    assert!(d.pages[0].delta().unwrap().is_some());
    assert!(d.pages[0].without(slot).delta().unwrap().is_none());
    assert!(d.pages[0].delta().unwrap().is_some(), "that was a copy");
    d.set_edit(id, Some(slot), None);
    assert!(d.pages[0].delta().unwrap().is_none());
    assert_eq!(pictures(&to_bytes(&d).unwrap()).len(), 0);
}

#[test]
fn a_large_picture_is_ready_soon() {
    // Like a screenshot: large areas in one colour, with some detail.
    let image = RgbaImage::from_fn(3000, 2000, |x, y| {
        let detail = if (x / 7 + y / 11) % 5 == 0 { (x * y % 251) as u8 } else { 240 };
        [detail, 240, 240, 255].into()
    });
    let file = png(&image.into());
    let start = Instant::now();
    let picture = Picture::read(&file).unwrap();
    println!("{:?} for {} KB", start.elapsed(), file.len() / 1024);
    assert_eq!((picture.width, picture.height), (3000, 2000));
    let mut d = blank();
    put(&mut d, 0, Item::picture(&Arc::new(picture)), Rect::new(0.0, 0.0, 90.0, 60.0));
    let size = to_bytes(&d).unwrap().len();
    assert!(size < file.len() * 3 / 2, "{size} bytes instead of {}", file.len());
}

/// Changes a page so that it's drawn with these, and compares it with macOS's own engine by hand.
#[test]
#[ignore = "writes files to look at"]
fn files_for_other_programs() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("items");
    std::fs::create_dir_all(&folder).unwrap();
    let source = Source::from_bytes("a.pdf", common::simple("Page", 1), None).unwrap();
    let mut d = Document::default();
    d.insert(0, &source);
    let clear = RgbaImage::from_fn(80, 40, |x, y| [200, (y * 6) as u8, 0, (x * 3) as u8].into());
    put(&mut d, 0, Item::picture(&read(&png(&clear.into()))), Rect::new(72.0, 60.0, 232.0, 140.0));
    put(&mut d, 0, Item::picture(&read(&held(&jpeg(&quarters(64, 32)), 6))), Rect::new(300.0, 100.0, 380.0, 260.0));
    let ink = Item::ink(&[wave(), vec![Point::new(180.0, 20.0)]], 3.0, [20, 40, 160]);
    let area = Rect::from_origin_size((100.0, 300.0), ink.size * 2.0);
    put(&mut d, 0, ink, area);
    // Marker over the title, over the photo, and over other marker.
    let marker = |r: Rect, color| {
        let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(Point::from);
        Edit::Item(Item::highlight(&[corners], color))
    };
    let page = d.pages[0].id;
    for (r, color) in [
        (Rect::new(60.0, 690.0, 200.0, 730.0), [255, 235, 59]),
        (Rect::new(320.0, 560.0, 420.0, 660.0), [150, 215, 255]),
        (Rect::new(360.0, 500.0, 460.0, 600.0), [255, 175, 210]),
    ] {
        d.set_edit(page, None, Some(marker(r, color)));
    }
    std::fs::write(folder.join("items.pdf"), to_bytes(&d).unwrap()).unwrap();
    let b = draw(&d.pages[0], 2.0, None).unwrap();
    let rgb = b.bgra.as_chunks::<4>().0.iter().flat_map(|[b, g, r, _]| [*r, *g, *b]).collect();
    RgbImage::from_raw(b.width, b.height, rgb).unwrap().save(folder.join("items.png")).unwrap();
}
