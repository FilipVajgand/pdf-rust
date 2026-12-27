//! How much memory the app needs. This has a file of its own, because it measures the whole process.

mod common;

use common::{pdf::Dice, *};
use gpui::{point, px};
use std::{prelude::v1::test, process::Command};

/// The number that Activity Monitor shows, too.
fn megabytes() -> f64 {
    let out = Command::new("footprint").arg(std::process::id().to_string()).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut words = text.split("Footprint: ").nth(1).unwrap().split_whitespace();
    let (number, unit) = (words.next().unwrap(), words.next().unwrap());
    number.parse::<f64>().unwrap() * if unit == "GB" { 1024. } else { 1. }
}

/// Large photos must not pile up: neither in the steps that can be undone, nor in memory that was freed.
#[test]
fn moving_a_photo_many_times() {
    let mut dice = Dice(1);
    let mut noise = || [dice.roll(256) as u8, dice.roll(256) as u8, dice.roll(256) as u8, 255];
    let photo = png("noise.png", image::RgbaImage::from_fn(1600, 1200, |_, _| noise().into()));
    assert!(std::fs::metadata(&photo).unwrap().len() > 5_000_000);
    let mut s = Screen::new(&[page("")]);
    let middle = s.page(0).center();
    s.drop_files(&[photo], middle);
    let start = megabytes();
    for n in 0..30 {
        let at = s.place(0, 0).center();
        let by = px(if n % 2 == 0 { 40. } else { -40. });
        s.drag(at, at + point(by, by));
    }
    let moved = megabytes();
    (0..30).for_each(|_| s.keys("cmd-z"));
    (0..30).for_each(|_| s.keys("cmd-shift-z"));
    let undone = megabytes();
    println!("{start:.0} MB, {moved:.0} MB after moving it, {undone:.0} MB after undoing and redoing that");
    assert!(moved.max(undone) < start + 150., "from {start:.0} to {moved:.0} and {undone:.0} MB");
}
