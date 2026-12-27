//! Damaged files may be refused or look wrong, but they must never take the app down with them.

mod common;

use common::{Dice, PdfBuilder, simple};
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage, RgbaImage, codecs::jpeg::JpegEncoder};
use lopdf::{Dictionary, Object, Stream, dictionary};
use pdf_core::{
    Document, Edit, Item, Page, PageFonts, Picture, SaveOptions, Shrink, Source, TextBox, draw, draw_item,
    kurbo::{Point, Rect},
    letters_between, to_bytes, to_bytes_with,
};
use std::{
    io::Cursor,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Changes, removes, repeats or swaps a few pieces of a file.
fn damage(bytes: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..1 + dice.roll(6) {
        if out.len() < 2 {
            return out;
        }
        let at = dice.roll(out.len());
        let len = 1 + dice.roll(24).min(out.len() - at - 1);
        match dice.roll(6) {
            0 => out[at] = dice.roll(256) as u8,
            1 => drop(out.drain(at..at + len)),
            2 => out.truncate(at.max(20)),
            3 => {
                let piece = out[at..at + len].to_vec();
                let to = dice.roll(out.len());
                out.splice(to..to, piece);
            }
            // Numbers matter most: sizes, positions and references to other objects.
            _ => {
                if let Some(n) = out[at..].iter().position(u8::is_ascii_digit) {
                    let big = [&b"99999999999"[..], b"-1", b"0", b"4294967296", b"7"][dice.roll(5)];
                    out.splice(at + n..at + n + 1, big.iter().copied());
                }
            }
        }
    }
    out
}

/// What a worker is doing, so that the test can tell when it's stuck.
struct Busy {
    step: &'static str,
    since: Instant,
    bytes: Vec<u8>,
}

const LIMIT: Duration = Duration::from_secs(10);

fn keep(name: &str, bytes: &[u8]) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Does something with damaged copies of some files, all files side by side, and counts how far it gets. Set DAMAGE
/// to try more copies than the usual few.
fn try_damaged(kind: &str, files: &[Vec<u8>], what: impl Fn(&[u8], &mut Dice, &mut dyn FnMut(&'static str)) + Sync) {
    let rounds: usize = std::env::var("DAMAGE").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let busy: Vec<_> = files.iter().map(|_| Mutex::new(None::<Busy>)).collect();
    let finished = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for (n, (file, busy)) in files.iter().zip(&busy).enumerate() {
            let (finished, what) = (&finished, &what);
            scope.spawn(move || {
                let mut dice = Dice(0x9E3779B97F4A7C15 ^ (n as u64 + 1));
                let mut steps: Vec<(&str, usize)> = vec![];
                for round in 0..rounds {
                    let damaged = damage(file, &mut dice);
                    let mut step = |step| {
                        *busy.lock().unwrap() = Some(Busy { step, since: Instant::now(), bytes: damaged.clone() });
                        match steps.iter_mut().find(|s| s.0 == step) {
                            Some(s) => s.1 += 1,
                            None => steps.push((step, 1)),
                        }
                    };
                    let all = AssertUnwindSafe(|| what(&damaged, &mut dice, &mut step));
                    if catch_unwind(all).is_err() {
                        let path = keep(&format!("crash-{kind}-{n}-{round}"), &damaged);
                        println!("{kind} {n}, round {round} crashed: {}", path.display());
                        std::process::exit(1);
                    }
                }
                *busy.lock().unwrap() = None;
                finished.fetch_add(1, Ordering::Relaxed);
                println!("{kind} {n}: {rounds} damaged copies, {steps:?}");
            });
        }
        while finished.load(Ordering::Relaxed) < files.len() {
            std::thread::sleep(Duration::from_millis(20));
            for (n, busy) in busy.iter().enumerate() {
                if let Some(b) = &*busy.lock().unwrap()
                    && b.since.elapsed() > LIMIT
                {
                    let path = keep(&format!("hang-{kind}-{}-{n}", b.step), &b.bytes);
                    println!("{kind} {n}: {} hangs: {}", b.step, path.display());
                    std::process::exit(1);
                }
            }
        }
    });
}

#[test]
fn damaged_files_never_crash_or_hang() {
    let files = [
        simple("Damaged", 2),
        PdfBuilder::new().font("F1", "Helvetica").page(300., 200., "BT /F1 12 Tf 20 100 Td (Hello) Tj ET").build(),
        include_bytes!("files/chrome-ticket.pdf").to_vec(),
        include_bytes!("files/chrome-letter.pdf").to_vec(),
    ];
    let picture = Arc::new(Picture::read(&jpeg(&photo(), 80)).unwrap());
    let (compared, different) = (AtomicUsize::new(0), AtomicUsize::new(0));
    try_damaged("file", &files, |damaged, dice, step| {
        step("open");
        let Ok(source) = Source::from_bytes("damaged.pdf", damaged.to_vec(), None) else { return };
        let mut document = Document::default();
        document.insert(0, &source);
        let mut can_draw = |page: &Arc<Page>| {
            step("text");
            page.source.page_text(page.index);
            step("draw");
            draw(page, 0.5, None).is_ok()
        };
        let good: Vec<_> = document.pages.iter().filter(|p| can_draw(p)).map(|p| p.id).collect();
        step("compare");
        let saved = Source::from_bytes("saved.pdf", to_bytes(&document).unwrap(), None).unwrap();
        let mut copy = Document::default();
        copy.insert(0, &saved);
        let look = |d: &Document| d.pages.iter().map(|p| draw(p, 0.5, None).ok().map(|b| b.bgra)).collect::<Vec<_>>();
        compared.fetch_add(1, Ordering::Relaxed);
        different.fetch_add(usize::from(look(&document) != look(&copy)), Ordering::Relaxed);
        if good.contains(&document.pages[0].id) {
            step("edit");
            let fonts = PageFonts::new(&source, 0);
            let boxes = fonts.text().blocks();
            if !boxes.is_empty() {
                let mut b = TextBox::from_block(fonts.text(), &boxes[dice.roll(boxes.len())]);
                let at = dice.roll(b.chars.len() + 1);
                fonts.type_in(&mut b, at..at, "12 Ő", None);
                document.set_edit(good[0], None, Some(Edit::Text(b)));
                step("draw text");
                let _ = draw(&document.pages[0], 0.5, None);
            }
            step("mark");
            let page = document.pages[0].clone();
            let (to_page, (w, h)) = (page.to_view().inverse(), page.size());
            let mut place = || to_page * Point::new(w * dice.roll(100) as f64 / 99., h * dice.roll(100) as f64 / 99.);
            let (from, to) = (place(), place());
            let area = [from, Point::new(to.x, from.y), to, Point::new(from.x, to.y)];
            let areas = letters_between(&page.boxes(), from, to).filter(|a| !a.is_empty()).unwrap_or(vec![area]);
            let new = [
                Item::highlight(&areas, [255, 235, 59]),
                Item::ink(&[vec![from, to, place()]], 2., [200, 0, 0]),
                Item::picture(&picture).placed(&page, Rect::new(w * 0.2, h * 0.2, w * 0.6, h * 0.5)),
            ];
            for item in new {
                document.set_edit(good[0], None, Some(Edit::Item(item)));
            }
            step("draw items");
            let _ = draw(&document.pages[0], 0.5, None);
        }
        step("save");
        if let Ok(bytes) = to_bytes(&document) {
            step("open again");
            assert!(Source::from_bytes("saved.pdf", bytes, None).is_ok(), "a saved file can't be opened");
        }
    });
    // Some damage can be read in two ways, but nearly always, what's saved is what was on screen.
    let (compared, different) = (compared.into_inner(), different.into_inner());
    println!("{different} of {compared} looked different when they were saved");
    assert!(different * 100 <= compared, "{different} of {compared} looked different when they were saved");
}

fn photo() -> RgbImage {
    RgbImage::from_fn(60, 40, |x, y| [(x * 4) as u8, (y * 6) as u8, ((x * y) % 251) as u8].into())
}

fn jpeg(image: &RgbImage, quality: u8) -> Vec<u8> {
    let mut out = vec![];
    JpegEncoder::new_with_quality(&mut out, quality).encode_image(image).unwrap();
    out
}

fn png(image: impl Into<DynamicImage>) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image.into().write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn damaged_pictures_never_crash_or_hang() {
    let clear = RgbaImage::from_fn(60, 40, |x, y| [200, (y * 6) as u8, 0, (x * 4) as u8].into());
    let files = [
        jpeg(&photo(), 75),
        include_bytes!("files/print-colours.jpg").to_vec(),
        png(photo()),
        png(clear),
        png(GrayImage::from_fn(60, 40, |x, y| [(x * y) as u8].into())),
    ];
    try_damaged("picture", &files, |damaged, _, step| {
        step("read");
        let Ok(picture) = Picture::read(damaged) else { return };
        let picture = Arc::new(picture);
        let mut d = Document::default();
        d.insert(0, &Source::from_bytes("a.pdf", simple("A", 1), None).unwrap());
        let (page, area) = (d.pages[0].clone(), Rect::new(100., 100., 220., 180.));
        let item = Item::picture(&picture).placed(&page, area);
        step("draw alone");
        let _ = draw_item(&item, page.to_view(), 1.0);
        d.set_edit(page.id, None, Some(Edit::Item(item)));
        step("draw");
        let _ = draw(&d.pages[0], 0.5, None);
        step("save");
        to_bytes(&d).unwrap();
    });
}

/// A page with several kinds of pictures, all much finer than they're shown.
fn with_pictures(kinds: &[usize]) -> Vec<u8> {
    let mut dice = Dice(11);
    let mut noise = |count: usize| (0..count).map(|i| (i / 40) as u8 ^ dice.roll(64) as u8).collect::<Vec<u8>>();
    let show = |at: usize| format!("q 30 0 0 20 {} 100 cm /P{at} Do Q ", 20 + at * 40);
    let content: String = (0..kinds.len()).map(show).collect();
    let builder = PdfBuilder::new().page_with(300., 200., &content, |doc, page| {
        let mut list = Dictionary::new();
        for (at, kind) in kinds.iter().enumerate() {
            let mut picture = dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 120, "Height" => 80, "BitsPerComponent" => 8,
                "ColorSpace" => "DeviceRGB",
            };
            let mut mask = dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 120, "Height" => 80, "BitsPerComponent" => 8,
                "ColorSpace" => "DeviceGray",
            };
            let data = match kind {
                0 => {
                    picture.set("Filter", "DCTDecode");
                    jpeg(&RgbImage::from_raw(120, 80, noise(28_800)).unwrap(), 90)
                }
                1 => {
                    picture.set("ColorSpace", "DeviceCMYK");
                    noise(38_400)
                }
                2 => {
                    let colors = Object::string_literal(noise(768));
                    picture.set("ColorSpace", vec!["Indexed".into(), "DeviceRGB".into(), 255.into(), colors]);
                    noise(9600)
                }
                3 => {
                    picture.set("SMask", doc.add_object(Stream::new(mask, noise(9600))));
                    noise(28_800)
                }
                _ => {
                    mask.set("BitsPerComponent", 1);
                    mask.set("ImageMask", true);
                    mask.remove(b"ColorSpace");
                    picture.set("Mask", doc.add_object(Stream::new(mask, noise(1200))));
                    noise(28_800)
                }
            };
            let mut picture = Stream::new(picture, data);
            if *kind == 3 {
                picture.compress().unwrap();
            }
            list.set(format!("P{at}"), doc.add_object(picture));
        }
        page.set("Resources", dictionary! { "XObject" => list });
    });
    builder.build()
}

#[test]
fn damaged_pictures_get_smaller_without_a_crash() {
    let files = [with_pictures(&[0]), with_pictures(&[1, 2]), with_pictures(&[3]), with_pictures(&[4, 0])];
    let (compared, different) = (AtomicUsize::new(0), AtomicUsize::new(0));
    try_damaged("shrink", &files, |damaged, dice, step| {
        step("open");
        let Ok(source) = Source::from_bytes("damaged.pdf", damaged.to_vec(), None) else { return };
        let mut document = Document::default();
        document.insert(0, &source);
        step("save");
        let plain = to_bytes(&document).unwrap();
        step("shrink");
        let shrink = [Shrink::Light, Shrink::Medium, Shrink::Strong][dice.roll(3)];
        let smaller = to_bytes_with(&document, &SaveOptions { shrink, ..Default::default() }).unwrap();
        assert!(smaller.len() <= plain.len() + 8, "{} instead of {}", smaller.len(), plain.len());
        step("compare");
        let look = |bytes: Vec<u8>| {
            let mut d = Document::default();
            d.insert(0, &Source::from_bytes("saved.pdf", bytes, None).unwrap());
            d.pages.iter().filter_map(|p| draw(p, 0.5, None).ok()).flat_map(|b| b.bgra).collect::<Vec<u8>>()
        };
        let (before, after) = (look(plain), look(smaller));
        let off: f64 = before.iter().zip(&after).map(|(a, b)| a.abs_diff(*b) as f64).sum();
        let is_same = before.len() == after.len() && off <= 0.2 * before.len() as f64;
        compared.fetch_add(1, Ordering::Relaxed);
        different.fetch_add(usize::from(!is_same), Ordering::Relaxed);
    });
    let (compared, different) = (compared.into_inner(), different.into_inner());
    println!("{different} of {compared} looked different when they were smaller");
    assert!(different * 100 <= compared, "{different} of {compared} looked different when they were smaller");
}
