//! Taking a signature off the paper in a photo or scan.

mod common;

use common::Dice;
use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use pdf_core::{NotAPicture, off_paper};
use std::{io::Cursor, time::Instant};

const INK: [f64; 3] = [30., 45., 130.];

fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image.into().write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// How much of a pixel is covered by a line that goes up and down, this many pixels thick.
fn line(x: f64, y: f64, (w, h): (f64, f64), thick: f64) -> f64 {
    let (from, to) = (w * 0.25, w * 0.75);
    if x < from || x > to {
        return 0.;
    }
    let angle = (x - from) / (w * 0.06);
    let (at, slope) = (h * (0.5 + 0.2 * angle.sin()), h * 0.2 * angle.cos() / (w * 0.06));
    let distance = (y - at).abs() / (1. + slope * slope).sqrt();
    (thick / 2. + 0.5 - distance).clamp(0., 1.)
}

/// A photo of a signature: the light changes from one side to the other, and the paper isn't quite even.
fn photo(width: u32, height: u32, light: (f64, f64), noise: usize) -> RgbImage {
    let mut dice = Dice(3);
    RgbImage::from_fn(width, height, |x, y| {
        let light = light.0 + (light.1 - light.0) * x as f64 / width as f64;
        let ink = line(x as f64, y as f64, (width as f64, height as f64), width as f64 / 100.);
        let noise = dice.roll(2 * noise + 1) as f64 - noise as f64;
        INK.map(|c| ((255. - (255. - c) * ink) * light + noise).clamp(0., 255.) as u8).into()
    })
}

/// Compares what's left with the line that was drawn. It's cut to that line.
fn check(found: &RgbaImage, (width, height): (u32, u32), what: &str) {
    let size = (width as f64, height as f64);
    let ink = |x: u32, y: u32| line(x as f64, y as f64, size, size.0 / 100.);
    let all = || (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|(x, y)| ink(*x, *y) > 0.5);
    let ends = |v: Vec<u32>| (*v.iter().min().unwrap(), *v.iter().max().unwrap());
    let ((left, right), (top, bottom)) = (ends(all().map(|p| p.0).collect()), ends(all().map(|p| p.1).collect()));
    let near = |a: u32, b: u32| a.abs_diff(b) <= 8;
    assert!(
        near(found.width(), right - left) && near(found.height(), bottom - top),
        "{what}: {:?} instead of {left}..{right} and {top}..{bottom}",
        found.dimensions()
    );
    let (mut paper, mut lost, mut wrong, mut inked) = (0, 0, 0, 0);
    // It can be off by the few pixels that are left around it.
    let off = |a: u32, b: u32, size: u32| (a as i64 - (size as i64 - (b - a) as i64) / 2) as f64;
    let (dx, dy) = (off(left, right, found.width() - 1), off(top, bottom, found.height() - 1));
    for (x, y, p) in found.enumerate_pixels() {
        let ink = line(x as f64 + dx, y as f64 + dy, size, size.0 / 100.);
        let around = line(x as f64 + dx, y as f64 + dy, size, size.0 / 100. + 6.);
        if around == 0. {
            paper += (p.0[3] > 25) as u32;
        } else if ink == 1. && line(x as f64 + dx, y as f64 + dy, size, size.0 / 100. - 4.) == 1. {
            inked += 1;
            lost += (p.0[3] < 200) as u32;
            wrong += (0..3).any(|i| (p.0[i] as f64 - INK[i]).abs() > 30.) as u32;
        }
    }
    let area = found.width() * found.height();
    assert!(paper * 1000 < area, "{what}: {paper} spots of {area} are left of the paper");
    // The edges of a line are half transparent, and not half as dark, so that they look right on any colour.
    let edges = || found.pixels().filter(|p| (90..200).contains(&p.0[3]));
    let light = edges().filter(|p| p.0[0] > 120).count();
    assert!(light * 10 < edges().count(), "{what}: {light} of {} edges are light", edges().count());
    assert!(inked > 100 && lost * 50 < inked, "{what}: {lost} of {inked} are gone");
    assert!(wrong * 20 < inked, "{what}: {wrong} of {inked} have another colour");
}

fn found(file: &[u8]) -> RgbaImage {
    image::load_from_memory(&off_paper(file).unwrap()).unwrap().to_rgba8()
}

#[test]
fn only_the_ink_is_left() {
    let size = (900, 400);
    for (what, light, noise) in [
        ("a clean scan", (1., 1.), 0),
        ("grey paper", (0.8, 0.8), 3),
        ("in daylight", (0.95, 0.75), 4),
        ("with a shadow", (0.9, 0.45), 5),
    ] {
        let photo = photo(size.0, size.1, light, noise);
        check(&found(&encoded(photo.clone(), ImageFormat::Png)), size, what);
        check(&found(&encoded(photo, ImageFormat::Jpeg)), size, &format!("{what}, as a JPEG"));
    }
}

#[test]
fn a_large_photo_gets_smaller() {
    let file = encoded(photo(4000, 3000, (0.95, 0.75), 4), ImageFormat::Jpeg);
    let start = Instant::now();
    let found = found(&file);
    println!("{:?}", start.elapsed());
    assert!(found.width() > 700 && found.width() <= 1600, "{:?}", found.dimensions());
    assert_eq!(found.get_pixel(0, 0).0[3], 0);
}

#[test]
fn a_photo_on_its_side_is_turned() {
    let upright = photo(900, 400, (1., 1.), 0);
    let turned = DynamicImage::from(upright).rotate270();
    let mut file = encoded(turned, ImageFormat::Jpeg);
    // The camera says that it has to be turned to the right.
    let note = [&b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0"[..], &[0; 4]].concat();
    let length = (note.len() as u16 + 2).to_be_bytes();
    file.splice(2..2, [&[0xff, 0xe1], &length[..], &note].concat());
    check(&found(&file), (900, 400), "on its side");
}

#[test]
fn a_signature_without_paper_is_only_cut() {
    let image = RgbaImage::from_fn(300, 200, |x, y| {
        let is_ink = (100..180).contains(&x) && (50..90).contains(&y);
        [200, 10, 10, if is_ink { 180 } else { 0 }].into()
    });
    let found = found(&encoded(image, ImageFormat::Png));
    assert!((80..=88).contains(&found.width()) && (40..=48).contains(&found.height()), "{:?}", found.dimensions());
    assert_eq!(found.get_pixel(found.width() / 2, found.height() / 2).0, [200, 10, 10, 180]);
}

#[test]
fn other_pictures_stay_as_they_are() {
    // A photo of something else, a logo on a dark ground and one on white, and an empty sheet with a crease.
    let mut dice = Dice(5);
    let scene = RgbImage::from_fn(300, 200, |x, y| [(x / 2) as u8, (y + 20) as u8, dice.roll(200) as u8].into());
    let logo = RgbImage::from_fn(300, 200, |x, _| if x % 60 < 40 { [20, 20, 60] } else { [240, 200, 0] }.into());
    let stripes = RgbImage::from_fn(300, 200, |x, _| if x % 8 < 4 { [20, 20, 60] } else { [255; 3] }.into());
    let sheet = RgbImage::from_fn(300, 200, |x, _| {
        [250 - dice.roll(8) as u8 - if (140..143).contains(&x) { 20 } else { 0 }; 3].into()
    });
    for (what, image) in [("scene", scene), ("logo", logo), ("stripes", stripes), ("sheet", sheet)] {
        let found = found(&encoded(image.clone(), ImageFormat::Png));
        assert_eq!(found.dimensions(), (300, 200), "{what}");
        assert!(DynamicImage::from(found).to_rgb8() == image, "{what}");
    }
}

#[test]
fn other_files_are_refused() {
    for file in [&b""[..], b"hello", b"\x89PNG\r\n\x1a\nhello"] {
        assert_eq!(off_paper(file).err(), Some(NotAPicture::Unreadable));
    }
    for (width, height) in [(1, 1), (1, 300), (300, 1), (2, 2)] {
        off_paper(&encoded(RgbImage::from_pixel(width, height, [9; 3].into()), ImageFormat::Png)).unwrap();
    }
}
