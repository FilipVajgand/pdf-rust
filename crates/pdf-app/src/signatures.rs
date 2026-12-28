//! Signatures that stay on this Mac, to be used again.

use crate::{kept::folder, raster::to_image};
use gpui::*;
use pdf_core::{
    Item, Picture, draw_item,
    kurbo::{self, Affine},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// How large a signature starts out on a page, in points.
const ON_PAGE: kurbo::Size = kurbo::Size::new(160., 60.);
/// How large it is in the list.
pub const IN_LIST: Size<f32> = Size { width: 180., height: 56. };

#[derive(Clone)]
pub struct Signature {
    /// Stays the same while the app is running.
    pub id: usize,
    pub item: Item,
    /// What it looks like in the list.
    pub preview: Option<Arc<RenderImage>>,
    file: Option<PathBuf>,
}

/// One that was drawn is written down like this. The others are PNG files.
#[derive(Serialize, Deserialize)]
struct Drawing {
    strokes: Vec<Vec<[f32; 2]>>,
    width: f64,
    color: [u8; 3],
}

/// Oldest first. They're read when they're needed for the first time.
#[derive(Default)]
struct All(Option<Vec<Signature>>);

impl Global for All {}

impl Drawing {
    fn item(&self) -> Option<Item> {
        let point = |[x, y]: &[f32; 2]| kurbo::Point::new(*x as f64, *y as f64);
        let strokes: Vec<Vec<_>> = self.strokes.iter().map(|s| s.iter().map(point).collect()).collect();
        let item = Item::ink(&strokes, self.width, self.color);
        let is_fine = |side: f64| (0.1..10_000.).contains(&side);
        (strokes.iter().any(|s| !s.is_empty()) && is_fine(item.size.width) && is_fine(item.size.height)).then_some(item)
    }
}

impl Signature {
    fn new(item: Item, file: Option<PathBuf>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let room = kurbo::Size::new(IN_LIST.width as f64, IN_LIST.height as f64);
        // Twice as many pixels, for sharp displays.
        let preview = draw_item(&item, Affine::scale(fit(&item, room)), 2.).ok().and_then(to_image);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), item, preview, file }
    }

    /// How many points one of its units is on a page, to begin with.
    pub fn scale_on_page(&self) -> f64 {
        fit(&self.item, ON_PAGE)
    }
}

fn fit(item: &Item, room: kurbo::Size) -> f64 {
    (room.width / item.size.width).min(room.height / item.size.height)
}

/// Where they are, if anything is kept.
fn place(cx: &App) -> Option<PathBuf> {
    Some(folder(cx)?.join("signatures"))
}

/// Each file's name is its number.
fn number(file: &Path) -> Option<u32> {
    file.file_stem()?.to_str()?.parse().ok()
}

pub fn all(cx: &mut App) -> &mut Vec<Signature> {
    if cx.default_global::<All>().0.is_none() {
        let read = place(cx).map(|place| read_all(&place)).unwrap_or_default();
        cx.global_mut::<All>().0 = Some(read);
    }
    cx.global_mut::<All>().0.get_or_insert_default()
}

fn read_all(place: &Path) -> Vec<Signature> {
    let files = fs::read_dir(place).into_iter().flatten().filter_map(|entry| Some(entry.ok()?.path()));
    let mut files: Vec<(u32, PathBuf)> = files.filter_map(|file| Some((number(&file)?, file))).collect();
    files.sort();
    let read = |file: PathBuf| {
        let data = fs::read(&file).ok()?;
        let item = match file.extension()?.to_str()? {
            "json" => serde_json::from_slice::<Drawing>(&data).ok()?.item()?,
            "png" => Item::picture(&Arc::new(Picture::read(&data).ok()?)),
            _ => return None,
        };
        Some(Signature::new(item, Some(file)))
    };
    files.into_iter().filter_map(|(_, file)| read(file)).collect()
}

/// Keeps one that was drawn.
pub fn keep_drawing(strokes: Vec<Vec<[f32; 2]>>, width: f64, color: [u8; 3], cx: &mut App) -> Option<Signature> {
    let drawing = Drawing { strokes, width, color };
    let data = serde_json::to_vec(&drawing).ok()?;
    Some(keep(drawing.item()?, "json", &data, cx))
}

/// Keeps one from a PNG file.
pub fn keep_picture(file: &[u8], picture: Arc<Picture>, cx: &mut App) -> Signature {
    keep(Item::picture(&picture), "png", file, cx)
}

fn keep(item: Item, kind: &str, data: &[u8], cx: &mut App) -> Signature {
    let last = all(cx).iter().filter_map(|s| number(s.file.as_deref()?)).max();
    let file = place(cx).and_then(|place| {
        let file = place.join(format!("{}.{kind}", last.unwrap_or(0) + 1));
        // If this fails, it's only kept until the app is closed.
        fs::create_dir_all(&place).and_then(|()| fs::write(&file, data)).ok()?;
        Some(file)
    });
    let signature = Signature::new(item, file);
    all(cx).push(signature.clone());
    signature
}

/// Forgets one for good.
pub fn forget(id: usize, cx: &mut App) {
    let known = all(cx);
    if let Some(n) = known.iter().position(|signature| signature.id == id)
        && let Some(file) = known.remove(n).file
    {
        let _ = fs::remove_file(file);
    }
}
