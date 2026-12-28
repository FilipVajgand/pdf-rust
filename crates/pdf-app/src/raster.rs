//! Pictures of pages. They're drawn in the background and kept while they're near the screen.

use crate::Project;
use futures::channel::oneshot;
use gpui::{AppContext, Bounds, Context, Corners, Pixels, RenderImage, Task, Window, fill, point, px, size, white};
use pdf_core::{Bitmap, Page, PageId, Part, kurbo::Rect};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

/// Pages are drawn in squares of this many pixels, so that several processor cores can share the
/// work, and so that a page magnified a lot only needs the squares on screen.
const TILE: u32 = 1024;

/// How long drawing may take before the app gives up on the page. It never ends for some damaged files.
const PATIENCE: Duration = Duration::from_secs(10);

/// A picture and the area of the page it covers, in points from the page's top left.
pub struct Piece {
    pub area: Rect,
    pub image: Arc<RenderImage>,
}

/// What to show for a page right now.
#[derive(Default)]
pub struct Picture {
    pub pieces: Vec<Piece>,
    pub failed: bool,
    /// The version of the page that's shown, once everything in sight is there.
    pub version: Option<Arc<Page>>,
}

impl Picture {
    /// Paints the page at `page`, where it's `zoom` times its size in points.
    pub fn paint(&self, page: Bounds<Pixels>, zoom: f32, window: &mut Window) {
        window.paint_quad(fill(page, white()));
        for Piece { area, image } in &self.pieces {
            let at = |v: f64| px(v as f32 * zoom);
            let area = Bounds {
                origin: page.origin + point(at(area.x0), at(area.y0)),
                size: size(at(area.width()), at(area.height())),
            };
            // This only fails when the graphics memory is full. The page then stays white.
            let _ = window.paint_image(page, area, Corners::default(), image.clone(), 0, false);
        }
    }
}

#[derive(Default)]
pub struct Rasters {
    pages: HashMap<PageId, Vec<Layer>>,
    thumbnails: HashMap<PageId, Vec<Layer>>,
    /// Pages that took too long. Each try could keep a processor core busy for good, so there's only one.
    stuck: HashSet<PageId>,
    last_layer: u64,
}

/// One version of a page at one size.
struct Layer {
    id: u64,
    page: Arc<Page>,
    /// Pixels per point.
    scale: f32,
    tiles: HashMap<(u32, u32), Tile>,
}

enum Tile {
    /// Being drawn. Dropping the tasks stops the work, if it hasn't begun.
    Waiting {
        _tasks: [Task<()>; 2],
    },
    Ready(Arc<RenderImage>),
    Failed,
}

impl Rasters {
    /// A page's picture at `scale` pixels per point. Whatever is missing in `wanted` gets drawn, and
    /// the project is notified when it's there. Both areas are in points from the page's top left.
    pub fn page(
        &mut self,
        page: &Arc<Page>,
        scale: f32,
        visible: Rect,
        wanted: Rect,
        cx: &mut Context<Project>,
    ) -> Picture {
        if self.stuck.contains(&page.id) {
            return Picture { failed: true, ..Default::default() };
        }
        let layers = self.pages.entry(page.id).or_default();
        let mut picture = show(layers, &mut self.last_layer, page, scale, visible, wanted, cx);
        if !layers[0].covers(visible)
            && let Some(small) =
                self.thumbnails.get(&page.id).and_then(|t| t.first()).filter(|t| t.page.turns == page.turns)
        {
            picture.pieces.splice(0..0, small.pieces());
        }
        picture
    }

    pub fn thumbnail(&mut self, page: &Arc<Page>, scale: f32, cx: &mut Context<Project>) -> Picture {
        if self.stuck.contains(&page.id) {
            return Picture { failed: true, ..Default::default() };
        }
        let (w, h) = page.size();
        let all = Rect::new(0.0, 0.0, w, h);
        show(self.thumbnails.entry(page.id).or_default(), &mut self.last_layer, page, scale, all, all, cx)
    }

    /// Whether a page took too long.
    pub fn has_given_up(&self, page: PageId) -> bool {
        self.stuck.contains(&page)
    }

    /// Stops trying to draw a page that takes too long.
    pub fn give_up(&mut self, page: PageId) {
        self.stuck.insert(page);
        self.pages.remove(&page);
        self.thumbnails.remove(&page);
    }

    /// Forgets the large pictures of all other pages.
    pub fn keep_only(&mut self, near: &[PageId]) {
        self.pages.retain(|id, _| near.contains(id));
    }

    fn finish(&mut self, layer: u64, at: (u32, u32), image: Option<Arc<RenderImage>>) {
        let mut layers = self.pages.values_mut().chain(self.thumbnails.values_mut()).flatten();
        if let Some(layer) = layers.find(|l| l.id == layer) {
            layer.tiles.insert(at, image.map_or(Tile::Failed, Tile::Ready));
        }
    }
}

fn show(
    layers: &mut Vec<Layer>,
    last: &mut u64,
    page: &Arc<Page>,
    scale: f32,
    visible: Rect,
    wanted: Rect,
    cx: &mut Context<Project>,
) -> Picture {
    // A turned page has a different shape, so older pictures don't fit it.
    layers.retain(|l| l.page.turns == page.turns);
    // Only one version or size is drawn at a time. While typing or zooming fast this skips the
    // steps in between instead of falling behind.
    if layers.is_empty() || !layers.iter().any(|l| l.is(page, scale) || l.is_busy()) {
        *last += 1;
        layers.push(Layer { id: *last, page: page.clone(), scale, tiles: HashMap::new() });
    }
    if let Some(layer) = layers.iter_mut().find(|l| l.is(page, scale)) {
        for at in [layer.tiles_in(visible), layer.tiles_in(wanted)].concat() {
            if !layer.tiles.contains_key(&at) {
                layer.tiles.insert(at, layer.start(at, cx));
            }
        }
    }
    // Show the newest version that covers what's visible, stretched if its size is different.
    if let Some(best) = layers.iter().rposition(|l| l.covers(visible)) {
        layers.drain(..best);
    }
    let shown = &layers[0];
    let mut pieces: Vec<Piece> = shown.pieces().collect();
    let is_complete = shown.covers(visible);
    if !is_complete {
        pieces.extend(layers[1..].iter().filter(|l| Arc::ptr_eq(&l.page, &shown.page)).flat_map(Layer::pieces));
    }
    let failed = shown.tiles.values().any(|t| matches!(t, Tile::Failed));
    Picture { pieces, failed, version: is_complete.then(|| shown.page.clone()) }
}

/// Gets a picture ready for the graphics chip.
pub fn to_image(b: Bitmap) -> Option<Arc<RenderImage>> {
    let picture = image::RgbaImage::from_raw(b.width, b.height, b.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

impl Layer {
    fn is(&self, page: &Arc<Page>, scale: f32) -> bool {
        Arc::ptr_eq(&self.page, page) && self.scale == scale
    }

    fn is_busy(&self) -> bool {
        self.tiles.values().any(|t| matches!(t, Tile::Waiting { .. }))
    }

    fn start(&self, at: (u32, u32), cx: &mut Context<Project>) -> Tile {
        let (page, scale, part) = (self.page.clone(), self.scale, self.part(at));
        self.start_with(at, async move { to_image(pdf_core::draw(&page, scale, Some(part)).ok()?) }, cx)
    }

    fn start_with(
        &self,
        at: (u32, u32),
        draw: impl Future<Output = Option<Arc<RenderImage>>> + Send + 'static,
        cx: &mut Context<Project>,
    ) -> Tile {
        let (id, page) = (self.id, self.page.id);
        let (begin, has_begun) = oneshot::channel();
        let drawing = cx.background_spawn(async move {
            let _ = begin.send(());
            draw.await
        });
        let drawing = cx.spawn(async move |project, cx| {
            let image = drawing.await;
            let _ = project.update(cx, |p, cx| {
                p.rasters.finish(id, at, image);
                cx.notify();
            });
        });
        let patience = cx.spawn(async move |project, cx| {
            // Waiting for a free processor core doesn't count.
            let _ = has_begun.await;
            cx.background_executor().timer(PATIENCE).await;
            let _ = project.update(cx, |p, cx| {
                p.rasters.give_up(page);
                cx.notify();
            });
        });
        Tile::Waiting { _tasks: [drawing, patience] }
    }

    /// Width and height in pixels.
    fn size(&self) -> (u32, u32) {
        let (w, h) = self.page.size();
        let pixels = |side: f64| ((side * self.scale as f64).round() as u32).max(1);
        (pixels(w), pixels(h))
    }

    /// The tiles that cover an area given in points.
    fn tiles_in(&self, area: Rect) -> Vec<(u32, u32)> {
        let (w, h) = self.size();
        let range = |from: f64, to: f64, side: u32| {
            let tile = |v: f64| ((v * self.scale as f64 / TILE as f64).max(0.0) as u32).min((side - 1) / TILE);
            tile(from)..=tile(to)
        };
        range(area.y0, area.y1, h).flat_map(|y| range(area.x0, area.x1, w).map(move |x| (x, y))).collect()
    }

    fn part(&self, (x, y): (u32, u32)) -> Part {
        let ((w, h), x, y) = (self.size(), x * TILE, y * TILE);
        Part { x, y, width: (w - x).min(TILE), height: (h - y).min(TILE) }
    }

    fn covers(&self, area: Rect) -> bool {
        self.tiles_in(area).iter().all(|t| matches!(self.tiles.get(t), Some(Tile::Ready(_) | Tile::Failed)))
    }

    fn pieces(&self) -> impl Iterator<Item = Piece> {
        self.tiles.iter().filter_map(|(&at, tile)| {
            let Tile::Ready(image) = tile else { return None };
            let (p, s) = (self.part(at), self.scale as f64);
            let (x, y) = (p.x as f64 / s, p.y as f64 / s);
            Some(Piece { area: Rect::new(x, y, x + p.width as f64 / s, y + p.height as f64 / s), image: image.clone() })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use pdf_core::{Document, Source};

    const PAGE: &[u8] = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
        2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
        3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]>>endobj\ntrailer<</Root 1 0 R>>";

    #[gpui::test]
    fn drawing_can_not_take_forever(cx: &mut TestAppContext) {
        let mut document = Document::default();
        document.insert(0, &Source::from_bytes("a.pdf", PAGE.to_vec(), None).ok().unwrap());
        let page = document.pages[0].clone();
        let project = cx.new(|_| Project::default());
        for seconds in [9, 11] {
            let layer = Layer { id: 1, page: page.clone(), scale: 1., tiles: HashMap::new() };
            let _tile = project.update(cx, |_, cx| layer.start_with((0, 0), std::future::pending(), cx));
            cx.executor().advance_clock(Duration::from_secs(seconds));
            assert_eq!(project.read_with(cx, |p, _| p.rasters.has_given_up(page.id)), seconds > 10, "{seconds}");
        }
    }
}
