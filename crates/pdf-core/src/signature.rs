//! Takes a signature off the paper that it was photographed or scanned on.

use crate::{NotAPicture, draw::guarded, picture::decode};
use image::{DynamicImage, GrayImage, ImageFormat, Luma, Rgba, RgbaImage, imageops};
use std::io::Cursor;

/// More detail than this isn't needed, as signatures are small on a page.
const LARGEST: u32 = 1600;
/// The paper's brightness is measured in this many places along the longer side, because of shadows.
const PLACES: u32 = 16;
/// Ink is at least this much darker than the paper around it. Less can also be a crease.
const FAINTEST: f32 = 0.12;

/// Takes a signature off its paper. This gives a PNG file with nothing but the ink, cut to its size. Pictures that
/// don't look like ink on paper stay as they are.
pub fn off_paper(file: &[u8]) -> Result<Vec<u8>, NotAPicture> {
    guarded(|| take_off(file)).ok().flatten().ok_or_else(|| NotAPicture::because_of(file))
}

fn take_off(file: &[u8]) -> Option<Vec<u8>> {
    let mut picture = decode(file)?;
    if picture.width().max(picture.height()) > LARGEST {
        picture = picture.resize(LARGEST, LARGEST, imageops::FilterType::Triangle);
    }
    let has_paper = !picture.color().has_alpha() || picture.to_rgba8().pixels().all(|p| p.0[3] == 255);
    let ink = if has_paper { without_paper(&picture) } else { Some(picture.to_rgba8()) };
    let picture = ink.and_then(cut).map_or(picture, DynamicImage::from);
    let mut out = Cursor::new(vec![]);
    picture.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The ink on some paper, or `None` if it isn't that.
fn without_paper(picture: &DynamicImage) -> Option<RgbaImage> {
    let (light, colors) = (picture.to_luma8(), picture.to_rgb8());
    let (width, height) = light.dimensions();
    let paper = paper(&light)?;
    // How much darker than the paper a pixel is.
    let darker = |x, y| 1.0 - light.get_pixel(x, y).0[0] as f32 / paper.get_pixel(x, y).0[0].max(1) as f32;
    let pixels = || (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let mut all: Vec<f32> = pixels().map(|(x, y)| darker(x, y)).collect();
    // Thin lines cover little of the paper, and most of their pixels are at an edge.
    let ink = *share(&mut all, 0.995);
    if ink < FAINTEST {
        return None;
    }
    let from = (ink * 0.25).max(FAINTEST / 2.0);
    let opacity = |x, y| ((darker(x, y) - from) / (ink * 0.75 - from).max(0.01)).clamp(0.0, 1.0);
    if pixels().map(|(x, y)| opacity(x, y)).sum::<f32>() > (width * height) as f32 * 0.3 {
        return None;
    }
    Some(RgbaImage::from_fn(width, height, |x, y| {
        let (opacity, paper) = (opacity(x, y), paper.get_pixel(x, y).0[0].max(1) as f32);
        // At its edges, ink is mixed with paper.
        let color = colors.get_pixel(x, y).0.map(|c| {
            let mixed = (c as f32 / paper).min(1.0);
            ((mixed - 1.0 + opacity) / opacity.max(0.1)).clamp(0.0, 1.0) * 255.0
        });
        Rgba([color[0] as u8, color[1] as u8, color[2] as u8, (opacity * 255.0) as u8])
    }))
}

/// How bright the paper is at each pixel, or `None` if there's none.
fn paper(light: &GrayImage) -> Option<GrayImage> {
    let (width, height) = light.dimensions();
    let side = width.max(height).div_ceil(PLACES).max(4);
    let place = |x: u32, y: u32| {
        let part = imageops::crop_imm(light, x * side, y * side, side, side);
        // Most of it is paper, and a few pixels are brighter by chance.
        Luma([*share(&mut part.to_image().into_raw(), 0.8)])
    };
    let places = GrayImage::from_fn(width.div_ceil(side), height.div_ceil(side), place);
    // Paper is bright, also in a shadow. Other things have darker parts.
    let mut all = places.to_vec();
    let (dark, bright) = (*share(&mut all, 0.1), *share(&mut all, 0.9));
    let is_paper = bright >= 90 && dark as f32 >= bright as f32 * 0.35;
    is_paper.then(|| imageops::resize(&places, width, height, imageops::FilterType::Triangle))
}

/// The value that this share of the others is below.
fn share<T: PartialOrd>(all: &mut [T], share: f32) -> &T {
    let at = ((all.len() - 1) as f32 * share) as usize;
    all.select_nth_unstable_by(at, |a, b| a.partial_cmp(b).expect("no value is missing")).1
}

/// Leaves out what's empty around it. `None` if there's nothing at all.
fn cut(ink: RgbaImage) -> Option<RgbaImage> {
    let seen = || ink.enumerate_pixels().filter(|(.., p)| p.0[3] > 60);
    let (left, right) = (seen().map(|p| p.0).min()?, seen().map(|p| p.0).max()?);
    let (top, bottom) = (seen().map(|p| p.1).min()?, seen().map(|p| p.1).max()?);
    // Softer edges can reach a little further.
    let (left, top) = (left.saturating_sub(2), top.saturating_sub(2));
    let (right, bottom) = ((right + 3).min(ink.width()), (bottom + 3).min(ink.height()));
    Some(imageops::crop_imm(&ink, left, top, right - left, bottom - top).to_image())
}
