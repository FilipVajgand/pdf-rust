//! Reads PNG and JPEG files, and gets them ready for PDFs.

use crate::draw::guarded;
use hayro::vello_cpu::kurbo::Affine;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
    codecs::png::{CompressionType, FilterType, PngEncoder},
    metadata::Orientation,
};
use lopdf::{Dictionary, Object, Stream, dictionary};
use std::{
    fmt,
    io::Cursor,
    sync::atomic::{AtomicU64, Ordering},
};

/// A picture that can be put on pages. Reading it does the slow work, so using it is quick.
#[derive(Debug)]
pub struct Picture {
    /// Tells pictures apart. Comparing all of their pixels would be slow.
    pub(crate) id: u64,
    /// Its size in pixels, the right way up.
    pub width: u32,
    pub height: u32,
    turned: Orientation,
    pub(crate) image: Stream,
    /// How opaque each pixel is, if some aren't.
    pub(crate) mask: Option<Stream>,
    /// What its colours mean.
    pub(crate) profile: Option<Stream>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// Why a file can't be used as a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAPicture {
    /// It's neither a PNG nor a JPEG, but another picture, such as a photo from a phone.
    OtherKind,
    /// It's something else, or damaged.
    Unreadable,
}

impl NotAPicture {
    pub(crate) fn because_of(file: &[u8]) -> Self {
        if Picture::is_other_kind(file) { Self::OtherKind } else { Self::Unreadable }
    }
}

impl fmt::Display for NotAPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OtherKind => {
                "This kind of picture can't be added. Open it in Preview and export it as PNG or JPEG first."
            }
            Self::Unreadable => "This isn't a PNG or JPEG picture, or it's damaged.",
        })
    }
}

impl std::error::Error for NotAPicture {}

impl Picture {
    /// Whether a file says that it's a PNG or JPEG. It can still be damaged.
    pub fn is_picture(file: &[u8]) -> bool {
        file.starts_with(b"\x89PNG\r\n\x1a\n") || file.starts_with(&[0xff, 0xd8, 0xff])
    }

    /// Whether a file says that it's a picture that can't be read here: HEIC, AVIF, TIFF, GIF, WebP or BMP.
    pub fn is_other_kind(file: &[u8]) -> bool {
        let says = |at: usize, word: &[u8]| file.get(at..).is_some_and(|rest| rest.starts_with(word));
        let is_photo = [&b"hei"[..], b"hev", b"mif1", b"msf1", b"avi"].iter().any(|kind| says(8, kind));
        (says(4, b"ftyp") && is_photo)
            || [&b"II*\0"[..], b"MM\0*", b"GIF8"].iter().any(|kind| says(0, kind))
            || (says(0, b"RIFF") && says(8, b"WEBP"))
            || (says(0, b"BM") && says(6, &[0; 4]))
    }

    /// Reads a PNG or JPEG file.
    pub fn read(file: &[u8]) -> Result<Self, NotAPicture> {
        guarded(|| read(file)).ok().flatten().ok_or_else(|| NotAPicture::because_of(file))
    }

    /// From the square that PDFs draw pictures in to an area as large as this one, running downwards.
    pub(crate) fn way(&self) -> Affine {
        // From the picture as it's stored to the right way up, both running downwards.
        let turned = match self.turned {
            Orientation::NoTransforms => [1., 0., 0., 1., 0., 0.],
            Orientation::FlipHorizontal => [-1., 0., 0., 1., 1., 0.],
            Orientation::Rotate180 => [-1., 0., 0., -1., 1., 1.],
            Orientation::FlipVertical => [1., 0., 0., -1., 0., 1.],
            Orientation::Rotate90FlipH => [0., 1., 1., 0., 0., 0.],
            Orientation::Rotate90 => [0., 1., -1., 0., 1., 0.],
            Orientation::Rotate270FlipH => [0., -1., -1., 0., 1., 1.],
            Orientation::Rotate270 => [0., -1., 1., 0., 0., 1.],
        };
        let size = Affine::scale_non_uniform(self.width as f64, self.height as f64);
        size * Affine::new(turned) * Affine::new([1., 0., 0., -1., 0., 1.])
    }
}

fn read(file: &[u8]) -> Option<Picture> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let reader = ImageReader::new(Cursor::new(file)).with_guessed_format().ok()?;
    let format = reader.format().filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg))?;
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    // This also finds out whether the file is damaged.
    let pixels = DynamicImage::from_decoder(decoder).ok()?;

    // Most files can stay as they are, which is quick and loses nothing.
    let kept = match format {
        ImageFormat::Jpeg => bare_photo(file).filter(|photo| photo.1 != 4).map(|(data, colors)| {
            let image = Stream::new(dictionary! { "Filter" => "DCTDecode" }, data);
            (image, colors, None)
        }),
        _ => plain_channels(file, &pixels)
            .and_then(|colors| Some((take_rows(file, colors, pixels.width())?, colors, None))),
    };
    let (mut image, colors, mask) = kept.or_else(|| pack(&pixels))?;
    let (base, name) = if colors == 1 { ("DeviceGray", b"GRAY") } else { ("DeviceRGB", b"RGB ") };
    let profile = profile.filter(|p| p.get(16..20) == Some(name)).map(|profile| {
        let mut stream = Stream::new(dictionary! { "N" => colors as i64, "Alternate" => base }, profile);
        let _ = stream.compress();
        stream
    });
    describe(&mut image.dict, &pixels, base);
    let (mut width, mut height) = (pixels.width(), pixels.height());
    let is_on_its_side = matches!(
        turned,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    );
    if is_on_its_side {
        (width, height) = (height, width);
    }
    let id = LAST.fetch_add(1, Ordering::Relaxed);
    Some(Picture { id, width, height, turned, image, mask, profile })
}

/// The pixels of a PNG or JPEG file, the right way up.
pub fn decode(file: &[u8]) -> Option<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(file)).with_guessed_format().ok()?;
    reader.format().filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg))?;
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut pixels = DynamicImage::from_decoder(decoder).ok()?;
    pixels.apply_orientation(turned);
    Some(pixels)
}

fn describe(dict: &mut Dictionary, pixels: &DynamicImage, colors: &str) {
    dict.set("Type", "XObject");
    dict.set("Subtype", "Image");
    dict.set("Width", pixels.width());
    dict.set("Height", pixels.height());
    dict.set("ColorSpace", colors);
    dict.set("BitsPerComponent", 8);
    // Some programs show enlarged pictures as squares otherwise.
    dict.set("Interpolate", true);
}

/// The colours of a picture, how many there are for each pixel, and how opaque the pixels are.
fn pack(pixels: &DynamicImage) -> Option<(Stream, u8, Option<Stream>)> {
    let color = pixels.color();
    let mask = color.has_alpha().then(|| pixels.to_rgba8().pixels().map(|p| p.0[3]).collect::<Vec<u8>>());
    let pack = |data: &[u8], color| pack_rows(data, pixels.width(), pixels.height(), color, CompressionType::Fast);
    let mask = match mask.filter(|mask| mask.iter().any(|a| *a != 255)) {
        Some(mask) => {
            let mut mask = pack(&mask, ExtendedColorType::L8)?;
            describe(&mut mask.dict, pixels, "DeviceGray");
            Some(mask)
        }
        None => None,
    };
    if color.has_color() {
        Some((pack(&pixels.to_rgb8(), ExtendedColorType::Rgb8)?, 3, mask))
    } else {
        Some((pack(&pixels.to_luma8(), ExtendedColorType::L8)?, 1, mask))
    }
}

/// Packs pixels without losing anything.
pub(crate) fn pack_rows(
    data: &[u8],
    width: u32,
    height: u32,
    color: ExtendedColorType,
    how: CompressionType,
) -> Option<Stream> {
    let mut file = vec![];
    let encoder = PngEncoder::new_with_quality(&mut file, how, FilterType::Adaptive);
    encoder.write_image(data, width, height, color).ok()?;
    take_rows(&file, color.channel_count(), width)
}

/// How many colours a PNG has, if it has 8 bits for each, all rows are in order and nothing is transparent.
fn plain_channels(file: &[u8], pixels: &DynamicImage) -> Option<u8> {
    match file.get(24..29).filter(|_| !pixels.color().has_alpha())? {
        [8, 0, _, _, 0] => Some(1),
        [8, 2, _, _, 0] => Some(3),
        _ => None,
    }
}

/// PDFs can hold pixels in the same form as PNG files, so this takes them out of one.
fn take_rows(file: &[u8], colors: u8, width: u32) -> Option<Stream> {
    let (mut packed, mut rest) = (vec![], &file[8..]);
    while let Some((length, after)) = rest.split_first_chunk() {
        let (kind, after) = after.split_first_chunk::<4>()?;
        let (data, after) = after.split_at_checked(u32::from_be_bytes(*length) as usize)?;
        match kind {
            b"IDAT" => packed.extend(data),
            b"IEND" => break,
            _ => {}
        }
        // Each part ends with a checksum.
        rest = after.get(4..)?;
    }
    let row: Object = dictionary! { "Predictor" => 15, "Colors" => colors as i64, "Columns" => width }.into();
    Some(Stream::new(dictionary! { "Filter" => "FlateDecode", "DecodeParms" => row }, packed))
}

/// A JPEG without anything that isn't part of the picture, such as where it was taken, and how many colours
/// it has. `None` if PDFs can't hold this kind.
fn bare_photo(file: &[u8]) -> Option<(Vec<u8>, u8)> {
    let (mut photo, mut colors) = (file.get(..2)?.to_vec(), None);
    let mut at = 2;
    loop {
        while *file.get(at)? == 0xff && *file.get(at + 1)? == 0xff {
            at += 1;
        }
        let [0xff, kind] = *file.get(at..at + 2)? else { return None };
        if kind == 0xd9 {
            photo.extend([0xff, kind]);
            return colors.map(|colors| (photo, colors));
        }
        let length = u16::from_be_bytes(file.get(at + 2..at + 4)?.try_into().ok()?) as usize;
        let mut end = at + 2 + length;
        match kind {
            0xc0..=0xc2 if file.get(at + 4) == Some(&8) => colors = file.get(at + 9).copied(),
            // Tables that are needed for reading it.
            0xc4 | 0xcc => {}
            0xc0..=0xcf => return None,
            // The picture itself. In it, this byte only starts something new if it's followed by certain others.
            0xda => {
                let is_over = |two: &[u8]| two[0] == 0xff && !matches!(two[1], 0 | 0xd0..=0xd7);
                end += file.get(end..)?.windows(2).position(is_over)?;
            }
            _ => {}
        }
        // Notes, but not the ones about its colours.
        if !matches!(kind, 0xe1..=0xed | 0xef | 0xfe) {
            photo.extend(file.get(at..end)?);
        }
        at = end;
    }
}
