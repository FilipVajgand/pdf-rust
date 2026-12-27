//! Makes the pictures in a finished file smaller.
//!
//! Most of them have far more pixels than anyone can see at the size they're shown. How large that is, the
//! drawing engine says: it goes through all pages of the finished file and names every picture it comes across.

mod pixels;

use crate::{
    draw::{guarded, interpreter_settings},
    objects::{get, is_name},
    picture::pack_rows,
    save::{SaveError, write},
};
use hayro::{
    hayro_interpret::{
        BlendMode, CacheKey, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
        InterpreterCache, LumaData, Paint, RasterImage, SoftMask,
        font::{Glyph, GlyphRun},
        interpret_page,
        pattern::Pattern,
    },
    hayro_syntax::{
        Pdf,
        object::{Stream as PdfStream, stream::ImageDecodeParams},
        page::Page,
    },
    vello_cpu::kurbo::{Affine, BezPath, Rect, Size},
};
use image::{ExtendedColorType, codecs::png::CompressionType};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pixels::Pixels;
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    thread::available_parallelism,
};

/// How much smaller a file should get. Only pictures change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shrink {
    #[default]
    None,
    /// Hardly anybody sees a difference, also on paper.
    Light,
    Medium,
    /// Fine on a screen, but not when it's enlarged.
    Strong,
}

/// What pictures should be like.
pub(crate) struct Goal {
    /// Pixels for each inch.
    resolution: f64,
    quality: u8,
    colors: SamplingFactor,
}

impl Shrink {
    pub(crate) fn goal(self) -> Option<Goal> {
        let (resolution, quality, colors) = match self {
            Self::None => return None,
            Self::Light => (220.0, 85, SamplingFactor::R_4_4_4),
            // Eyes see colours half as sharply as light and dark.
            Self::Medium => (150.0, 75, SamplingFactor::R_4_2_0),
            Self::Strong => (96.0, 60, SamplingFactor::R_4_2_0),
        };
        Some(Goal { resolution, quality, colors })
    }
}

/// Pictures that take less than this, in bytes, aren't worth the trouble.
const SMALLEST: usize = 4096;
/// The longer side of A3, in inches.
const LARGE_PAPER: f64 = 16.5;

/// Makes all pictures of a file smaller where that's possible.
pub(crate) fn shrink(file: &mut Document, goal: &Goal) -> Result<(), SaveError> {
    let pictures = candidates(file);
    if pictures.is_empty() {
        return Ok(());
    }
    let Some(engine) = with_gallery(file, &pictures)? else { return Ok(()) };
    let (pages, gallery) = engine.pages().split_at(engine.pages().len() - pictures.len());
    let all_smaller = || -> Vec<_> {
        let shown = pages.par_iter().map(shown_on).reduce(HashMap::new, |mut all, more| {
            more.into_iter().for_each(|(id, size)| at_least(&mut all, id, size));
            all
        });
        let new = pictures.par_iter().zip(gallery);
        new.filter_map(|(id, page)| Some((*id, smaller(file, *id, page, *shown.get(id)?, goal)?))).collect()
    };
    // Large pictures take a lot of memory, and the window should stay smooth meanwhile.
    let threads = available_parallelism().map_or(1, |all| all.get().saturating_sub(2).max(1));
    let new = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(threads) => threads.install(all_smaller),
        Err(_) => all_smaller(),
    };
    for (id, (mut picture, mask)) in new {
        if let Some(mask) = mask {
            picture.dict.set("SMask", file.add_object(mask));
        }
        file.objects.insert(id, picture.into());
    }
    file.prune_objects();
    Ok(())
}

/// The pictures that could be made smaller.
fn candidates(file: &Document) -> Vec<ObjectId> {
    let pictures = || {
        let streams = file.objects.iter().filter_map(|(id, object)| Some((*id, object.as_stream().ok()?)));
        streams.filter(|(_, stream)| is_name(file, &stream.dict, b"Subtype", b"Image"))
    };
    let mask_of = |picture: &Stream| picture.dict.get(b"SMask").ok()?.as_reference().ok();
    let masks: HashSet<ObjectId> = pictures().filter_map(|(_, picture)| mask_of(picture)).collect();
    let can_change = |picture: &Stream| {
        let dict = &picture.dict;
        let mask = get(file, dict, b"SMask").and_then(|mask| mask.as_stream().ok());
        let number = |key: &[u8]| get(file, dict, key).and_then(|n| n.as_i64().ok());
        // Black and white ones are small as they are, and they'd get blurred.
        let has_colors = number(b"BitsPerComponent") != Some(1);
        // In these, a colour stands for "invisible", or the mask has to fit exactly.
        let is_special = get(file, dict, b"Mask").is_some_and(|mask| mask.as_array().is_ok())
            || mask.is_some_and(|mask| mask.dict.has(b"Matte"))
            || number(b"SMaskInData").is_some_and(|n| n != 0);
        // Some programs give colours a name that only the page knows.
        let is_named = get(file, dict, b"ColorSpace").and_then(|space| space.as_name().ok()).is_some_and(|name| {
            !matches!(
                name,
                b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK" | b"G" | b"RGB" | b"CMYK" | b"CalGray" | b"CalRGB"
            )
        });
        let length = picture.content.len() + mask.map_or(0, |mask| mask.content.len());
        length >= SMALLEST && has_colors && !is_special && !is_named
    };
    pictures().filter(|(id, picture)| !masks.contains(id) && can_change(picture)).map(|(id, _)| id).collect()
}

/// The file as the drawing engine sees it. For each of the pictures there's another page at the end that shows
/// only that one, so the engine can read all kinds of them.
fn with_gallery(file: &mut Document, pictures: &[ObjectId]) -> Result<Option<Pdf>, SaveError> {
    let Some((tree, mut pages)) = page_list(file) else { return Ok(None) };
    let before = Object::from(pages.clone());
    let show = file.add_object(Stream::new(Dictionary::new(), b"/P Do".to_vec()));
    let mut all = pages.get(b"Kids").and_then(Object::as_array).cloned().unwrap_or_default();
    for picture in pictures {
        let page = dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => show,
            "MediaBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
            "Resources" => dictionary! { "XObject" => dictionary! { "P" => *picture } },
        };
        all.push(file.add_object(page).into());
    }
    let count = all.len();
    pages.set("Count", count as i64);
    pages.set("Kids", all);
    file.objects.insert(tree, pages.into());
    let bytes = write(file);
    // Nothing leads to the extra pages anymore, so they'll go with everything else that isn't needed.
    file.objects.insert(tree, before);
    Ok(Pdf::new(Arc::new(bytes?)).ok().filter(|engine| engine.pages().len() == count))
}

fn page_list(file: &Document) -> Option<(ObjectId, Dictionary)> {
    let id = file.catalog().ok()?.get(b"Pages").ok()?.as_reference().ok()?;
    Some((id, file.get_dictionary(id).ok()?.clone()))
}

/// How large each picture on a page is shown at most, in inches.
fn shown_on(page: &Page<'_>) -> HashMap<ObjectId, Size> {
    let unit = page.raw().get::<f64>("UserUnit").unwrap_or(1.0) / 72.0;
    let area = page.intersected_crop_box();
    let longest = (area.x1 - area.x0).max(area.y1 - area.y0) * unit;
    let mut shown = HashMap::new();
    each_picture(page, |picture, to_page| {
        let [a, b, c, d, ..] = to_page.as_coeffs();
        let (width, height) = (picture.width() as f64 * a.hypot(b), picture.height() as f64 * c.hypot(d));
        let mut size = Size::new(width, height) * unit;
        // Many programs give every pixel of a photo a point, so its page is larger than a table. Nobody looks at
        // it at that size. A plan that's really so large has more pixels for each inch.
        if longest > LARGE_PAPER && (picture.width() as f64) < size.width * 100.0 {
            size *= LARGE_PAPER / longest;
        }
        let id = picture.stream().obj_id();
        at_least(&mut shown, (id.obj_number, id.gen_number as u16), size);
    });
    shown
}

fn at_least(shown: &mut HashMap<ObjectId, Size>, id: ObjectId, size: Size) {
    let known = shown.entry(id).or_insert(size);
    *known = Size::new(known.width.max(size.width), known.height.max(size.height));
}

/// A smaller version of a picture and of its mask, if there's one that saves enough.
fn smaller(
    file: &Document,
    id: ObjectId,
    gallery: &Page<'_>,
    shown: Size,
    goal: &Goal,
) -> Option<(Stream, Option<Stream>)> {
    let old = file.objects.get(&id)?.as_stream().ok()?;
    let old_mask = get(file, &old.dict, b"SMask").and_then(|mask| mask.as_stream().ok());
    let (channels, has_mask) = (plain_channels(file, &old.dict), old_mask.is_some() || old.dict.has(b"Mask"));
    let mut read = None;
    each_picture(gallery, |picture, _| {
        // Colours stay exactly as they are if they can.
        let plain = channels.and_then(|channels| plain_pixels(picture.stream(), channels));
        let seen = if plain.is_none() || has_mask { seen_pixels(picture) } else { None };
        let (seen, opacity) = seen.unzip();
        let is_plain = plain.is_some();
        read = plain.or(seen).map(|pixels| (pixels, is_plain, opacity.flatten()));
    });
    let (pixels, is_plain, opacity) = read?;

    let needed = |pixels: &Pixels| {
        let side = |inches: f64, now: usize| ((inches * goal.resolution).round() as usize).clamp(1, now);
        let (width, height) = (side(shown.width, pixels.width), side(shown.height, pixels.height));
        // Leaving out a few pixels blurs a picture without saving much.
        let is_worth_it = width * height * 3 <= pixels.width * pixels.height * 2;
        if is_worth_it { (width, height) } else { (pixels.width, pixels.height) }
    };
    let (width, height) = needed(&pixels);
    let pixels = match &opacity {
        Some(opacity) => pixels.scaled_with(opacity, width, height),
        None => pixels.scaled(width, height),
    };

    let mut new = as_photo(&pixels, goal)?;
    if !["DCTDecode", "JPXDecode"].iter().any(|photo| has_filter(file, &old.dict, photo.as_bytes())) {
        // It isn't a photo so far. A drawing or a screenshot looks better if it doesn't become one.
        let rows = as_rows(&pixels)?;
        if new.content.len() * 2 > rows.content.len() {
            new = rows;
        }
    }
    let new_mask = old_mask.zip(opacity).and_then(|(old, opacity)| {
        let (width, height) = needed(&opacity);
        let mask = opacity.scaled(width, height);
        let mut new = as_rows(&mask)?;
        let settings = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => mask.width as i64, "Height" => mask.height as i64,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
        };
        set_all(&mut new.dict, settings);
        (new.content.len() < old.content.len()).then_some(new)
    });
    let length = |picture: &Stream, mask: Option<&Stream>| picture.content.len() + mask.map_or(0, |m| m.content.len());
    if length(&new, new_mask.as_ref().or(old_mask)) * 5 > length(old, old_mask) * 4 {
        return None;
    }

    let mut dict = old.dict.clone();
    let packing = [&b"Filter"[..], b"DecodeParms", b"DL", b"F", b"FFilter", b"FDecodeParms"];
    // Larger versions of the same picture, and notes about it.
    for key in packing.into_iter().chain([&b"Alternates"[..], b"Metadata", b"OPI"]) {
        dict.remove(key);
    }
    dict.set("Width", pixels.width as i64);
    dict.set("Height", pixels.height as i64);
    dict.set("BitsPerComponent", 8);
    if !is_plain {
        dict.set("ColorSpace", if pixels.channels == 1 { "DeviceGray" } else { "DeviceRGB" });
        dict.remove(b"Decode");
    }
    set_all(&mut dict, new.dict);
    new.dict = dict;
    Some((new, new_mask))
}

/// `Dictionary::extend` would keep the old values as well.
fn set_all(dict: &mut Dictionary, new: Dictionary) {
    new.into_iter().for_each(|(key, value)| dict.set(key, value));
}

fn has_filter(file: &Document, dict: &Dictionary, name: &[u8]) -> bool {
    let is_it = |filter: &Object| filter.as_name().is_ok_and(|filter| filter == name);
    match get(file, dict, b"Filter") {
        Some(Object::Array(filters)) => filters.iter().any(is_it),
        Some(filter) => is_it(filter),
        None => false,
    }
}

/// How many colours each pixel has, if they're the usual ones.
fn plain_channels(file: &Document, dict: &Dictionary) -> Option<usize> {
    let (kind, profile) = match get(file, dict, b"ColorSpace")? {
        Object::Array(parts) => (get_item(file, parts, 0)?, get_item(file, parts, 1)),
        kind => (kind, None),
    };
    match kind.as_name().ok()? {
        b"DeviceGray" | b"G" | b"CalGray" => Some(1),
        b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(3),
        b"ICCBased" => {
            let channels = get(file, &profile?.as_stream().ok()?.dict, b"N")?.as_i64().ok()?;
            matches!(channels, 1 | 3).then_some(channels as usize)
        }
        _ => None,
    }
}

fn get_item<'a>(file: &'a Document, items: &'a [Object], index: usize) -> Option<&'a Object> {
    items.get(index).map(|item| crate::objects::resolve(file, item))
}

/// The colours as they are in the file, if they take a byte each.
fn plain_pixels(picture: &PdfStream<'_>, channels: usize) -> Option<Pixels> {
    let dict = picture.dict();
    let (width, height) = (dict.get::<u32>("Width")?, dict.get::<u32>("Height")?);
    let bits = dict.get::<u8>("BitsPerComponent");
    let wanted =
        ImageDecodeParams { bpc: bits, num_components: Some(channels as u8), width, height, ..Default::default() };
    let decoded = picture.decoded_image(&wanted).ok()?;
    let length = width as usize * height as usize * channels;
    let is_whole = match &decoded.image_data {
        Some(it) => {
            it.bits_per_component == 8 && (it.width, it.height) == (width, height) && decoded.data.len() == length
        }
        None => bits == Some(8) && decoded.data.len() >= length,
    };
    let mut data = is_whole.then(|| decoded.data.into_owned())?;
    data.truncate(length);
    Some(Pixels { data, width: width as usize, height: height as usize, channels })
}

/// The colours as they look on screen, and how opaque they are.
fn seen_pixels(picture: &RasterImage<'_>) -> Option<(Pixels, Option<Pixels>)> {
    let pixels = |data, width: u32, height: u32, channels| {
        let (width, height) = (width as usize, height as usize);
        Pixels { data, width, height, channels }
    };
    let mut seen = None;
    let read = |image: ImageData, opacity: Option<LumaData>| {
        let colors = match image {
            ImageData::Rgb(it) => pixels(it.data, it.width, it.height, 3),
            ImageData::Luma(it) => pixels(it.data, it.width, it.height, 1),
        };
        seen = Some((colors, opacity.map(|it| pixels(it.data, it.width, it.height, 1))));
    };
    picture.with_rgba(read, None);
    // Damaged ones end early.
    seen.filter(|(it, _)| (it.width, it.height) == (picture.width() as usize, picture.height() as usize))
}

fn as_photo(pixels: &Pixels, goal: &Goal) -> Option<Stream> {
    let (width, height) = (u16::try_from(pixels.width).ok()?, u16::try_from(pixels.height).ok()?);
    let mut data = vec![];
    let mut encoder = Encoder::new(&mut data, goal.quality);
    encoder.set_sampling_factor(goal.colors);
    encoder.set_optimized_huffman_tables(true);
    let kind = if pixels.channels == 1 { ColorType::Luma } else { ColorType::Rgb };
    encoder.encode(&pixels.data, width, height, kind).ok()?;
    Some(Stream::new(dictionary! { "Filter" => "DCTDecode" }, data))
}

/// Without losing anything.
fn as_rows(pixels: &Pixels) -> Option<Stream> {
    let color = if pixels.channels == 1 { ExtendedColorType::L8 } else { ExtendedColorType::Rgb8 };
    pack_rows(&pixels.data, pixels.width as u32, pixels.height as u32, color, CompressionType::Default)
}

/// Names each picture that a page shows, with the way from its pixels to the page.
fn each_picture(page: &Page<'_>, found: impl FnMut(&RasterImage<'_>, Affine)) {
    let area = page.intersected_crop_box();
    let area = Rect::new(area.x0, area.y0, area.x1, area.y1);
    let mut context =
        Context::new(Affine::IDENTITY, area, &InterpreterCache::new(), page.xref(), interpreter_settings());
    let mut finder = Finder { found, seen: HashSet::new() };
    // What comes after something damaged isn't shown.
    let _ = guarded(|| interpret_page(page, &mut context, &mut finder));
}

struct Finder<F> {
    found: F,
    /// Patterns and masks that were looked at.
    seen: HashSet<u128>,
}

impl<F: FnMut(&RasterImage<'_>, Affine)> Finder<F> {
    fn paint(&mut self, paint: &Paint<'_>) {
        if let Paint::Pattern(pattern) = paint
            && let Pattern::Tiling(tiling) = &**pattern
            && self.seen.insert(tiling.cache_key())
        {
            tiling.interpret(self, tiling.matrix);
        }
    }

    fn mask(&mut self, mask: Option<&SoftMask<'_>>) {
        if let Some(mask) = mask.filter(|mask| self.seen.insert(mask.cache_key())) {
            mask.interpret(self);
        }
    }
}

impl<'a, F: FnMut(&RasterImage<'_>, Affine)> Device<'a> for Finder<F> {
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        if let Image::Raster(picture) = &image {
            (self.found)(picture, props.transform);
        }
    }

    fn draw_path(&mut self, _: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.paint(&props.paint);
        self.mask(props.soft_mask.as_ref());
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.paint(&props.paint);
        self.mask(props.soft_mask.as_ref());
        for glyph in run.glyphs() {
            if let Glyph::Type3(drawn) = &**glyph {
                drawn.interpret(self, props.transform, glyph.transform(), &props.paint);
            }
        }
    }

    fn push_transparency_group(&mut self, _: f32, mask: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {
        self.mask(mask.as_ref());
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
