//! Turning pages into pictures.

use crate::{Document, Page, installed, to_bytes};
use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{InterpreterSettings, font::FontQuery},
    hayro_syntax::{
        Pdf,
        page::{Page as PdfPage, Rotation},
    },
    render_into,
    vello_cpu::{
        Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit,
        color::{
            AlphaColor, Srgb,
            palette::css::{TRANSPARENT, WHITE},
        },
        kurbo::Affine,
    },
};
use std::{
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

/// The largest picture the graphics chip takes, in pixels per side.
const LARGEST: u32 = 16_384;

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Blue, green, red, alpha. Pages are drawn on white, so alpha is always full for them.
    pub bgra: Vec<u8>,
}

/// A piece of a page, in pixels of the whole page at the scale being drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Part {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawError {
    /// The picture would be empty or too large.
    Size,
    /// The drawing engine gave up on this page.
    Failed,
}

impl fmt::Display for DrawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Size => "This page can't be shown at this size.",
            Self::Failed => "This page is damaged and can't be shown.",
        })
    }
}

impl std::error::Error for DrawError {}

impl Page {
    pub(crate) fn original(&self) -> &PdfPage<'_> {
        &self.source.pdf.pages()[self.index]
    }

    /// A file with just this page as it looks now, or `None` if it looks like in its own file. It's made in
    /// the same way as a saved file, so both always look the same.
    fn changed(&self) -> Result<Option<&Pdf>, DrawError> {
        if self.delta().map_err(|_| DrawError::Failed)?.is_none() {
            return Ok(None);
        }
        let make = || {
            let bytes = to_bytes(&Document { pages: vec![Arc::new(self.clone())], is_excerpt: true })
                .map_err(|_| DrawError::Failed)?;
            let file = Pdf::new(Arc::new(bytes)).map_err(|_| DrawError::Failed)?;
            Some(file).filter(|f| f.pages().len() == 1).map(Arc::new).ok_or(DrawError::Failed)
        };
        self.known.file.get_or_init(make).as_ref().map(|file| Some(&**file)).map_err(|e| *e)
    }

    /// Clockwise quarter turns, counting the page's own rotation.
    pub(crate) fn total_turns(&self) -> u8 {
        let own = match self.original().rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 1,
            Rotation::Flipped => 2,
            Rotation::FlippedHorizontal => 3,
        };
        (own + self.turns) % 4
    }

    /// Width and height as shown on screen, in points.
    pub fn size(&self) -> (f64, f64) {
        let (w, h) = self.original().base_dimensions();
        let (w, h) = (w as f64, h as f64);
        if self.total_turns() % 2 == 0 { (w, h) } else { (h, w) }
    }

    /// Takes a position in the PDF to its position on screen: in points from the top left, y down.
    pub fn to_view(&self) -> Affine {
        let b = self.original().intersected_crop_box();
        match self.total_turns() {
            0 => Affine::new([1.0, 0.0, 0.0, -1.0, -b.x0, b.y1]),
            1 => Affine::new([0.0, 1.0, 1.0, 0.0, -b.y0, -b.x0]),
            2 => Affine::new([-1.0, 0.0, 0.0, 1.0, b.x1, -b.y0]),
            _ => Affine::new([0.0, -1.0, -1.0, 0.0, b.y1, b.x1]),
        }
    }
}

/// Draws a page, or part of it, at `scale` pixels per point.
pub fn draw(page: &Page, scale: f32, part: Option<Part>) -> Result<Bitmap, DrawError> {
    let scale = scale as f64;
    let (w, h) = page.size();
    let all = Part { x: 0, y: 0, width: (w * scale).round() as u32, height: (h * scale).round() as u32 };
    draw_on(WHITE, page, scale, part.unwrap_or(all))
}

/// The same, but without the white paper.
pub(crate) fn draw_clear(page: &Page, scale: f64, part: Part) -> Result<Bitmap, DrawError> {
    let mut picture = draw_on(TRANSPARENT, page, scale, part)?;
    // Colours come out as dark as they are transparent, and are wanted as they are.
    for [b, g, r, a] in picture.bgra.as_chunks_mut::<4>().0 {
        if *a > 0 {
            let full = |c: u8| ((c as u32 * 255 + *a as u32 / 2) / *a as u32).min(255) as u8;
            (*b, *g, *r) = (full(*b), full(*g), full(*r));
        }
    }
    Ok(picture)
}

fn draw_on(paper: AlphaColor<Srgb>, page: &Page, scale: f64, part: Part) -> Result<Bitmap, DrawError> {
    let fits = |side: u32| (1..=LARGEST).contains(&side);
    if !(scale.is_finite() && scale > 0.0 && fits(part.width) && fits(part.height)) {
        return Err(DrawError::Size);
    }
    let to_part = Affine::translate((-(part.x as f64), -(part.y as f64))) * Affine::scale(scale) * page.to_view();
    let changed = page.changed()?;
    guarded(|| {
        let page = changed.map_or(page.original(), |file| &file.pages()[0]);
        let mut context = RenderContext::new(part.width as u16, part.height as u16);
        // macOS never adjusts letter shapes to the pixel grid, so neither does this.
        let settings = RenderSettings { hinting: false, ..Default::default() };
        render_into(page, &RenderCache::new(), &interpreter_settings(), &settings, &mut context, to_part);
        context.flush();
        let mut picture = Pixmap::new(context.width(), context.height());
        let raster = RasterizerSettings { target_init: TargetInit::Clear(paper), ..Default::default() };
        context.render_with(&mut picture, &mut Resources::default(), raster);
        let mut bgra = picture.data_as_u8_slice().to_vec();
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        Bitmap { width: part.width, height: part.height, bgra }
    })
}

/// A damaged file must not take the app down with it.
pub(crate) fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, DrawError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| DrawError::Failed)
}

pub(crate) fn interpreter_settings() -> InterpreterSettings {
    let base = InterpreterSettings::default();
    let built_in = base.font_resolver.clone();
    InterpreterSettings {
        font_resolver: Arc::new(move |query| {
            let fonts = installed();
            let standard =
                |f: hayro::hayro_interpret::font::StandardFont| fonts.by_name(f.postscript_name(), false, false);
            let face = match query {
                FontQuery::Standard(f) => standard(*f),
                FontQuery::Fallback(q) => [&q.post_script_name, &q.font_name, &q.font_family]
                    .into_iter()
                    .flatten()
                    .find_map(|name| fonts.by_name(name, q.is_bold, q.is_italic))
                    .or_else(|| standard(q.pick_standard_font())),
            };
            face.and_then(|f| fonts.data(f)).or_else(|| built_in(query))
        }),
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_in_the_engine_becomes_an_error() {
        assert_eq!(guarded(|| panic!("this message is part of the test")).map(|()| 0), Err(DrawError::Failed));
        assert_eq!(guarded(|| 1), Ok(1));
    }
}
