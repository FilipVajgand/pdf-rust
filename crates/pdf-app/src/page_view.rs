//! The pages in the middle of the window, one below the other.

mod add;
mod choose;
mod items;
mod pen_bar;
mod pens;
mod text;

pub use add::Tool;

use crate::{
    Project, TextEditor,
    actions::PAGES,
    format_bar::FormatBar,
    look::Look,
    project::ProjectEvent,
    raster::Picture,
    shapes::{paint_frame, to_gpui, to_kurbo},
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::menu::ContextMenuExt;
use pdf_core::{
    Edit, Page, PageId,
    kurbo::{self, Affine},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Space around the pages.
const MARGIN: f32 = 28.;
/// Space between two pages.
const GAP: f32 = 20.;
const SMALLEST: f32 = 0.1;
const LARGEST: f32 = 8.;
/// A page isn't shown larger than this until you zoom in.
const LARGEST_FIT: f32 = 1.6;
const STEPS: [f32; 14] = [0.1, 0.25, 0.33, 0.5, 0.67, 0.8, 1., 1.25, 1.5, 2., 3., 4., 6., 8.];

pub struct PageView {
    project: Entity<Project>,
    pub focus: FocusHandle,
    /// Screen points per PDF point, or `None` to fit the window's width.
    zoom: Option<f32>,
    scroll: Point<Pixels>,
    bounds: Bounds<Pixels>,
    middle: Option<Middle>,
    /// Pixels per screen point.
    density: f32,
    /// The text box that's being edited, and the bar that changes how it looks.
    editor: Option<Entity<TextEditor>>,
    bar: Entity<FormatBar>,
    boxes: HashMap<PageId, text::Boxes>,
    /// The box below the pointer, and what the pointer looks like.
    hover: Option<text::BoxAt>,
    cursor: Option<CursorStyle>,
    /// What the mouse does, and the new text box that's being dragged out.
    tool: Tool,
    stretch: Option<add::Stretch>,
    /// Boxes that were chosen with Shift.
    chosen: Option<choose::Chosen>,
    /// The picture, drawing or marker that's picked up.
    held: Option<items::Held>,
    /// What the highlighter or the pen is doing, and lines that their page's picture doesn't show yet.
    stroke: Option<pens::Stroke>,
    fresh: Vec<(PageId, Arc<Edit>)>,
    /// Where the last right click was.
    asked_at: Option<(PageId, kurbo::Point)>,
    /// Pages of which you know why some text can't be changed.
    explained: HashSet<(PageId, bool)>,
}

/// What's in the middle of the view. It stays there when the window or any page gets another size.
struct Middle {
    page: PageId,
    /// In the PDF's own coordinates, so it's right for a turned page, too.
    at: kurbo::Point,
    /// Where everything was then.
    area: Bounds<Pixels>,
    view: Bounds<Pixels>,
    scroll: Point<Pixels>,
}

/// A page and where it is in the window.
struct Spot {
    page: Arc<Page>,
    area: Bounds<Pixels>,
}

/// Everything needed to paint one page.
struct Drawn {
    area: Bounds<Pixels>,
    picture: Picture,
    zoom: f32,
}

/// Everything on screen but the text that's being edited.
struct Scene {
    pages: Vec<Drawn>,
    lines: Vec<pens::LineScene>,
    /// The outline of the box below the pointer, and the way to the window.
    hover: Option<(kurbo::Rect, Affine)>,
    /// The same for boxes that are chosen, and for a new one that's being dragged out.
    chosen: Vec<(kurbo::Rect, Affine)>,
    held: Option<items::HeldScene>,
    hitbox: Hitbox,
}

impl PageView {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&project, |view: &mut Self, _, cx| {
            view.follow_item(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&project, |view, _, event, cx| match event {
            ProjectEvent::ShowPage(page) => view.show_page(*page, cx),
            ProjectEvent::ShowChange(was) => view.show_change(was, cx),
            ProjectEvent::PageInView(_) => {}
        })
        .detach();
        Self {
            project,
            focus: cx.focus_handle(),
            zoom: None,
            scroll: Point::default(),
            bounds: Bounds::default(),
            middle: None,
            density: 2.,
            editor: None,
            bar: cx.new(|cx| FormatBar::new(window, cx)),
            boxes: HashMap::new(),
            hover: None,
            cursor: None,
            tool: Tool::default(),
            stretch: None,
            chosen: None,
            held: None,
            stroke: None,
            fresh: vec![],
            asked_at: None,
            explained: HashSet::new(),
        }
    }

    pub fn zoom(&self, cx: &App) -> f32 {
        self.zoom.unwrap_or_else(|| {
            let widest = self.project.read(cx).document().pages.iter().map(|p| p.size().0).fold(1.0, f64::max);
            let fit = (f32::from(self.bounds.size.width) - 2. * MARGIN) / widest as f32;
            fit.clamp(SMALLEST, LARGEST_FIT)
        })
    }

    /// Moves a position to the nearest pixel, so that pictures stay sharp.
    fn snap(&self, v: f32) -> Pixels {
        px((v * self.density).round() / self.density)
    }

    /// Where every page is at the current zoom, measured from the top left of all of them together.
    fn layout(&self, cx: &App) -> (Vec<Spot>, Size<Pixels>) {
        let (zoom, pages) = (self.zoom(cx), &self.project.read(cx).document().pages);
        let side = |points: f64| self.snap(points as f32 * zoom);
        let sizes: Vec<_> = pages.iter().map(|p| size(side(p.size().0), side(p.size().1))).collect();
        let widest = sizes.iter().map(|s| f32::from(s.width)).fold(0., f32::max);
        let mut y = MARGIN;
        let spots = pages.iter().zip(sizes).map(|(page, size)| {
            let x = MARGIN + (widest - f32::from(size.width)) / 2.;
            let area = Bounds { origin: point(px(x), px(y)), size };
            y += f32::from(size.height) + GAP;
            Spot { page: page.clone(), area }
        });
        let spots = spots.collect();
        (spots, size(px(widest + 2. * MARGIN), px(y - GAP + MARGIN)))
    }

    /// Where every page is in the window right now.
    fn spots(&self, cx: &App) -> Vec<Spot> {
        let (mut spots, all) = self.layout(cx);
        let start = |view: Pixels, content: Pixels| f32::from((view - content) / 2.).max(0.);
        let x = f32::from(self.bounds.origin.x - self.scroll.x) + start(self.bounds.size.width, all.width);
        let y = f32::from(self.bounds.origin.y - self.scroll.y) + start(self.bounds.size.height, all.height);
        for spot in &mut spots {
            let o = spot.area.origin;
            spot.area.origin = point(self.snap(x + f32::from(o.x)), self.snap(y + f32::from(o.y)));
        }
        spots
    }

    fn spot(&self, page: PageId, cx: &App) -> Option<Spot> {
        self.spots(cx).into_iter().find(|s| s.page.id == page)
    }

    fn spot_at(&self, at: Point<Pixels>, cx: &App) -> Option<Spot> {
        self.spots(cx).into_iter().find(|s| s.area.contains(&at))
    }

    /// Where a page is in the window. It may be scrolled out of sight.
    pub fn page_bounds(&self, page: PageId, cx: &App) -> Option<Bounds<Pixels>> {
        self.spot(page, cx).map(|s| s.area)
    }

    /// The page at a position in the window, and that position in the PDF's own coordinates.
    pub fn page_at(&self, at: Point<Pixels>, cx: &App) -> Option<(PageId, kurbo::Point)> {
        let spot = self.spot_at(at, cx)?;
        Some((spot.page.id, self.to_window(&spot, cx).inverse() * to_kurbo(at)))
    }

    /// Where a position on a page is in the window.
    pub fn position_of(&self, page: PageId, at: kurbo::Point, cx: &App) -> Option<Point<Pixels>> {
        Some(to_gpui(self.to_window(&self.spot(page, cx)?, cx) * at))
    }

    /// Zooms so that whatever is at `around` stays there.
    pub fn zoom_to(&mut self, zoom: f32, around: Point<Pixels>, cx: &mut Context<Self>) {
        let (before, old) = (nearest(self.spots(cx), around), self.zoom(cx));
        self.zoom = Some(zoom.clamp(SMALLEST, LARGEST));
        if let Some(before) = before
            && let Some(now) = self.spot(before.page.id, cx)
        {
            let on_page = (around - before.area.origin) * (self.zoom(cx) / old);
            self.scroll += now.area.origin + on_page - around;
        }
        self.keep_in_reach(cx);
        cx.notify();
    }

    /// Zooms to the next larger or smaller step around the middle of the view.
    pub fn zoom_step(&mut self, larger: bool, cx: &mut Context<Self>) {
        let now = self.zoom(cx);
        let next = if larger {
            STEPS.into_iter().find(|s| *s > now * 1.01)
        } else {
            STEPS.into_iter().rfind(|s| *s < now * 0.99)
        };
        if let Some(next) = next {
            self.zoom_to(next, self.bounds.center(), cx);
        }
    }

    pub fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        let around = self.bounds.center();
        self.zoom = None;
        let fit = self.zoom(cx);
        self.zoom_to(fit, around, cx);
        self.zoom = None;
    }

    /// Brings what was in the middle back there, if the window or a page has another size now.
    fn hold_still(&mut self, cx: &mut Context<Self>) {
        // After scrolling, it's something else.
        let Some(middle) = self.middle.as_ref().filter(|middle| middle.scroll == self.scroll) else { return };
        let (page, spots) = (middle.page, self.spots(cx));
        let Some(spot) = spots.iter().find(|spot| spot.page.id == page) else { return };
        if (spot.area, self.bounds) == (middle.area, middle.view) {
            return;
        }
        let by = to_gpui(self.to_window(spot, cx) * middle.at) - self.bounds.center();
        // Whoever sees the start of the document still wants to see it.
        let is_at_start = self.scroll.y <= px(0.) && spots[0].page.id == page;
        self.scroll += point(by.x, if is_at_start { px(0.) } else { by.y });
        self.keep_in_reach(cx);
        let area = self.page_bounds(page, cx);
        if let Some((middle, area)) = self.middle.as_mut().zip(area) {
            (middle.area, middle.view, middle.scroll) = (area, self.bounds, self.scroll);
        }
    }

    /// Remembers what's in the middle now, unless it only came back there.
    fn look_at_middle(&mut self, cx: &App) {
        let is_known = |middle: &Middle| middle.scroll == self.scroll && self.spot(middle.page, cx).is_some();
        if self.middle.as_ref().is_some_and(is_known) {
            return;
        }
        let (view, scroll) = (self.bounds, self.scroll);
        self.middle = nearest(self.spots(cx), view.center()).map(|spot| {
            let at = self.to_window(&spot, cx).inverse() * to_kurbo(view.center());
            Middle { page: spot.page.id, at, area: spot.area, view, scroll }
        });
    }

    /// Applies what you typed into the bar, for when something happens without a click.
    pub(crate) fn use_typed(&self, cx: &mut App) {
        self.bar.update(cx, |bar, cx| bar.use_typed(cx));
    }

    /// Scrolls so that a page starts at the top, unless all of it is in sight already.
    pub fn show_page(&mut self, page: PageId, cx: &mut Context<Self>) {
        self.hold_still(cx);
        let Some(now) = self.page_bounds(page, cx) else { return };
        if now.top() < self.bounds.top() || now.bottom() > self.bounds.bottom() {
            self.scroll.y += now.top() - self.bounds.top() - px(MARGIN);
            self.keep_in_reach(cx);
            cx.notify();
        }
    }

    /// The page in the middle of the view.
    fn spot_in_middle(&self, cx: &App) -> Option<Spot> {
        let middle = self.bounds.center().y;
        let distance = |s: &Spot| f32::from((s.area.top() - middle).max(middle - s.area.bottom())).max(0.);
        self.spots(cx).into_iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    /// Tells the project which page is in the middle of the view.
    fn follow(&self, cx: &mut Context<Self>) {
        if let Some(spot) = self.spot_in_middle(cx) {
            self.project.update(cx, |p, cx| p.look_at(spot.page.id, cx));
        }
    }

    fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        if event.modifiers.platform {
            self.zoom_to(self.zoom(cx) * (f32::from(delta.y) * 0.006).exp(), event.position, cx);
        } else {
            self.scroll -= delta;
            self.keep_in_reach(cx);
            self.follow(cx);
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn pinched(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_to(self.zoom(cx) * (1. + event.delta), event.position, cx);
    }

    /// Works out what to paint, and asks for the pictures that are missing.
    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Scene {
        self.bounds = bounds;
        self.density = window.scale_factor();
        self.hold_still(cx);
        self.keep_in_reach(cx);
        self.follow_caret(cx);
        self.look_at_middle(cx);
        let zoom = self.zoom(cx);
        // Also draw half a screen above and below, so that scrolling shows finished pages.
        let ahead = bounds.dilate_y(bounds.size.height / 2.);
        let near: Vec<Spot> = self.spots(cx).into_iter().filter(|s| s.area.intersects(&ahead)).collect();
        self.find_boxes(&near, cx);
        (self.hover, self.cursor) = self.look_under(window.mouse_position(), cx);
        let pages: Vec<Drawn> = self.project.clone().update(cx, |project, cx| {
            project.rasters.keep_only(&near.iter().map(|s| s.page.id).collect::<Vec<_>>());
            let drawn = near.iter().map(|spot| {
                let on_page = |part: Bounds<Pixels>| {
                    let part = part.intersect(&spot.area);
                    let from = part.origin - spot.area.origin;
                    let points = |v: Pixels| f32::from(v) as f64 / zoom as f64;
                    kurbo::Rect::new(
                        points(from.x),
                        points(from.y),
                        points(from.x + part.size.width),
                        points(from.y + part.size.height),
                    )
                };
                let scale = zoom * self.density;
                let version = self.version(&spot.page);
                let picture = project.rasters.page(version, scale, on_page(bounds), on_page(ahead), cx);
                Drawn { area: spot.area, picture, zoom }
            });
            drawn.collect()
        });
        let shown: Vec<_> = near.iter().zip(&pages).map(|(spot, drawn)| (spot.page.id, &drawn.picture)).collect();
        let lines = self.lines(&near, &shown, cx);
        let held = self.held_scene(&shown, cx);
        let hover = self.hover.and_then(|hover| self.outline_of(hover, cx));
        let chosen = self.chosen_boxes(cx).into_iter().filter_map(|b| self.outline_of(b, cx));
        let chosen = chosen.chain(self.stretched(cx)).collect();
        Scene { pages, lines, hover, chosen, held, hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal) }
    }
}

/// The page that's closest to a position.
fn nearest(spots: Vec<Spot>, at: Point<Pixels>) -> Option<Spot> {
    let distance = |s: &Spot| {
        let off = |at: Pixels, from: Pixels, to: Pixels| f32::from((from - at).max(at - to)).max(0.);
        off(at.y, s.area.top(), s.area.bottom()) + off(at.x, s.area.left(), s.area.right())
    };
    spots.into_iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

/// `Bounds::dilate` grows all sides. Pages only scroll up and down.
trait DilateY {
    fn dilate_y(&self, by: Pixels) -> Self;
}

impl DilateY for Bounds<Pixels> {
    fn dilate_y(&self, by: Pixels) -> Self {
        Self { origin: self.origin - point(px(0.), by), size: size(self.size.width, self.size.height + by * 2.) }
    }
}

fn paint(bounds: Bounds<Pixels>, scene: Scene, window: &mut Window, cx: &mut App) {
    let look = Look::of(cx);
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        window.paint_quad(fill(bounds, look.desk));
        for page in scene.pages {
            let shadow = BoxShadow {
                color: hsla(0., 0., 0., 0.22),
                offset: point(px(0.), px(1.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            };
            window.paint_drop_shadows(page.area, Corners::default(), &[shadow]);
            page.picture.paint(page.area, page.zoom, window);
            if page.picture.failed {
                let text = SharedString::from("This page can't be drawn.");
                let run =
                    TextRun { len: text.len(), font: window.text_style().font(), color: black(), ..Default::default() };
                let line = window.text_system().shape_line(text, px(14.), &[run], None);
                let at = page.area.origin + point((page.area.size.width - line.width) / 2., px(40.));
                let _ = line.paint(at, px(20.), TextAlign::Left, None, window, cx);
            }
        }
        for line in scene.lines {
            line.paint(window);
        }
        if let Some((outline, to_window)) = scene.hover
            && scene.hitbox.is_hovered(window)
        {
            paint_frame(outline, to_window, 1., look.accent.opacity(0.6), window);
        }
        for (outline, to_window) in scene.chosen {
            paint_frame(outline, to_window, 1.5, look.accent, window);
        }
        if let Some(held) = scene.held {
            held.paint(bounds, window, cx);
        }
    });
}

impl Render for PageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let prepare = {
            let this = this.clone();
            move |bounds, window: &mut Window, cx: &mut App| {
                this.update(cx, |view, cx| view.prepare(bounds, window, cx))
            }
        };
        div()
            .relative()
            .size_full()
            .key_context(PAGES)
            .track_focus(&self.focus)
            .on_scroll(cx.listener(Self::scrolled))
            .on_pinch(cx.listener(Self::pinched))
            .on_action(cx.listener(Self::split_box))
            .on_action(cx.listener(Self::join_boxes))
            .on_action(cx.listener(Self::delete_boxes))
            .on_action(cx.listener(Self::add_text_here))
            .child(canvas(prepare, paint).size_full())
            .children(self.editor.clone())
            .child(text::pointer(this.clone()))
            .when(self.editor.is_some(), |d| d.child(self.bar.clone()))
            .children(self.pen_bar(cx))
            .context_menu(move |menu, _, cx| this.read(cx).menu(menu, cx))
    }
}
