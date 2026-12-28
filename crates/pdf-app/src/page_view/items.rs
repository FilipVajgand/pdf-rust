//! Pictures and drawings on the pages: putting them there, moving them and changing their size.

use super::{PageView, Spot, nearest};
use crate::{
    look::Look,
    raster::{Picture, to_image},
    shapes::{paint_dot, paint_frame, scale_of, to_bounds, to_gpui, to_kurbo},
};
use gpui::*;
use pdf_core::{
    Edit, Item, Page, PageId, What, draw_item,
    kurbo::{self, Affine, Rect, Size, Vec2},
};
use std::sync::Arc;

/// How far beside an item a click still counts, in screen points.
const REACH: f64 = 3.;
/// Between a drawing and its outline, in screen points. Pictures end where their outline is.
const ROOM: f64 = 5.;
/// Handles are circles this large, and can be clicked a bit further out.
const HANDLE: f64 = 4.5;
const HANDLE_REACH: f64 = 9.;
/// A drag starts after this many screen points, so that a click doesn't move anything.
pub(super) const DRAG: f64 = 3.;
/// Between the middles of several pictures that are added at once, in points on the page.
const APART: f64 = 16.;
/// A picture that's painted while it moves isn't larger than this.
const LARGEST: f64 = 4096.;
const CORNERS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

/// The picture or drawing that you clicked on. It has an outline with a handle at each corner.
pub(super) struct Held {
    page: PageId,
    /// Its place among the changes of its page.
    slot: usize,
    /// What it looks like right now. The document only hears of a move when the mouse is released.
    item: Item,
    drag: Option<Drag>,
    /// While it moves, the page is shown without it and a picture of it is painted on top. With a large photo,
    /// drawing the page again for each step would take too long.
    lifted: Option<Lifted>,
    /// Marker mixes with what's below it, so while that moves, the page is drawn with it at its new place.
    moved: Option<Arc<Page>>,
}

struct Drag {
    part: Part,
    /// Where the mouse was pressed, on the page.
    from: kurbo::Point,
    before: Item,
    /// The mouse went far enough that it isn't a click.
    is_moving: bool,
    /// It was picked up by an earlier click.
    was_held: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Inside,
    /// Left or right, and top or bottom, in the item's own space.
    Corner(bool, bool),
}

struct Lifted {
    /// The page without it.
    below: Arc<Page>,
    /// It alone. This takes a moment to draw.
    image: Option<Arc<RenderImage>>,
    _drawing: Task<()>,
}

/// What to paint for the item that's picked up.
pub(super) struct HeldScene {
    outline: Rect,
    to_window: Affine,
    lifted: Option<(Bounds<Pixels>, Arc<RenderImage>)>,
}

impl PageView {
    /// The picture or drawing that's picked up, as it looks right now.
    pub fn held(&self) -> Option<&Item> {
        self.held.as_ref().map(|held| &held.item)
    }

    // Putting something on a page

    /// The place on a page that's closest to a position in the window, in points from the page's top left.
    pub fn place_at(&self, at: Point<Pixels>, cx: &App) -> Option<(PageId, kurbo::Point)> {
        if !self.bounds.contains(&at) {
            return self.place_in_sight(cx);
        }
        let spot = nearest(self.spots(cx), at)?;
        Some((spot.page.id, self.within(&spot, at, cx)))
    }

    /// The middle of what you see of the page you're looking at.
    pub fn place_in_sight(&self, cx: &App) -> Option<(PageId, kurbo::Point)> {
        let spot = self.spot_in_middle(cx)?;
        let middle = spot.area.intersect(&self.bounds).center();
        Some((spot.page.id, self.within(&spot, middle, cx)))
    }

    /// Puts items on a page and picks up the last one. Next to each item is how many points one of its units
    /// should be. It gets smaller if it's larger than half the page.
    pub fn put(
        &mut self,
        items: Vec<(Item, f64)>,
        (page, at): (PageId, kurbo::Point),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.project.read(cx).page(page).cloned() else { return };
        if !self.can_change(&page, cx) {
            return;
        }
        self.put_tool_away(cx);
        let (width, height) = page.size();
        // When zoomed in, all of it should be in sight.
        let seen = |side: Pixels| f32::from(side) as f64 / self.zoom(cx) as f64 * 0.8;
        let largest =
            Size::new(seen(self.bounds.size.width).min(width * 0.5), seen(self.bounds.size.height).min(height * 0.5));
        let step = self.project.update(cx, |p, _| p.new_step());
        for (n, (item, scale)) in items.into_iter().enumerate() {
            let scale = scale.min(largest.width / item.size.width).min(largest.height / item.size.height);
            let middle = at + Vec2::new(1., 1.) * (n as f64 * APART);
            let area = Rect::from_center_size(middle, item.size * scale);
            let edit = Edit::Item(item.placed(&page, area));
            let slot = self.project.update(cx, |p, cx| p.set_edit(page.id, None, Some(edit), step, cx));
            self.hold(page.id, slot, window, cx);
        }
    }

    // Picking up

    /// The topmost item at a position in the window.
    fn item_at(&self, at: Point<Pixels>, cx: &App) -> Option<(PageId, usize)> {
        let spot = self.spot_at(at, cx)?;
        let to_window = self.to_window(&spot, cx);
        let (on_page, reach) = (to_window.inverse() * to_kurbo(at), REACH / scale_of(to_window));
        let is_hit = |edit: &Edit| matches!(edit, Edit::Item(item) if item.is_at(on_page, reach));
        let slot = spot.page.edits().iter().rposition(|edit| is_hit(edit))?;
        // Text that was added later is on top of it.
        let is_covered = self.box_at(at, cx).is_some_and(|(page, n)| {
            let b = &self.boxes_of(page).1[n];
            b.text.from.is_none() && b.slot > Some(slot)
        });
        (!is_covered).then_some((spot.page.id, slot))
    }

    fn hold(&mut self, page: PageId, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(window, cx);
        window.focus(&self.focus, cx);
        let edit = self.project.read(cx).page(page).and_then(|page| page.edits().get(slot).cloned());
        if let Some(Edit::Item(item)) = edit.as_deref() {
            self.held = Some(Held { page, slot, item: item.clone(), drag: None, lifted: None, moved: None });
        }
        cx.notify();
    }

    /// The outline of what's held in its own space, and the way from there to the window.
    fn frame_of_held(&self, cx: &App) -> Option<(Rect, Affine)> {
        let held = self.held.as_ref()?;
        let to_window = self.to_window(&self.spot(held.page, cx)?, cx) * held.item.frame;
        let room = if matches!(held.item.what, What::Picture(_)) { 0. } else { ROOM / scale_of(to_window) };
        Some((held.item.area().inflate(room, room), to_window))
    }

    /// The part of what's held at a position in the window.
    fn part_at(&self, at: Point<Pixels>, cx: &App) -> Option<Part> {
        let (outline, to_window) = self.frame_of_held(cx)?;
        let distance = |(right, bottom)| (to_window * corner(outline, right, bottom) - to_kurbo(at)).hypot();
        let nearest = CORNERS.into_iter().min_by(|a, b| distance(*a).total_cmp(&distance(*b)))?;
        // Something small still has a middle where it can be moved.
        let reach = HANDLE_REACH.min(outline.size().min_side() * scale_of(to_window) * 0.4);
        if distance(nearest) <= reach {
            return Some(Part::Corner(nearest.0, nearest.1));
        }
        outline.contains(to_window.inverse() * to_kurbo(at)).then_some(Part::Inside)
    }

    pub(super) fn is_on_held(&self, at: Point<Pixels>, cx: &App) -> bool {
        self.part_at(at, cx).is_some()
    }

    /// What's held, by its page and slot.
    pub(super) fn held_place(&self) -> Option<(PageId, usize)> {
        self.held.as_ref().map(|held| (held.page, held.slot))
    }

    /// Picks up what's at a position, or lets go of what's held. Whether something is held now.
    pub(super) fn pick_up(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.part_at(at, cx).is_some() {
            return true;
        }
        self.held = None;
        self.find_boxes_at(at, cx);
        if let Some((page, slot)) = self.item_at(at, cx) {
            self.hold(page, slot, window, cx);
        }
        self.held.is_some()
    }

    /// The document has changed. What's held follows, or is let go when it's gone.
    pub(super) fn follow_item(&mut self, cx: &App) {
        let Some(held) = &mut self.held else { return };
        let page = self.project.read(cx).page(held.page);
        let Some(Edit::Item(now)) = page.and_then(|page| page.edits().get(held.slot)).map(|edit| &**edit) else {
            self.held = None;
            return;
        };
        if held.drag.as_ref().map_or(&held.item, |drag| &drag.before) != now {
            (held.item, held.drag, held.lifted, held.moved) = (now.clone(), None, None, None);
        }
    }

    /// Takes what's held off its page. Whether there was something.
    pub(super) fn delete_held(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(held) = self.held.take() else { return false };
        self.project.update(cx, |p, cx| {
            let step = p.new_step();
            p.set_edit(held.page, Some(held.slot), None, step, cx)
        });
        true
    }

    // Moving

    pub(super) fn is_dragging_item(&self) -> bool {
        self.held.as_ref().is_some_and(|held| held.drag.is_some())
    }

    /// A press on something that can be picked up. Whether there's anything.
    pub(super) fn press_item(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_held = self.is_on_held(event.position, cx);
        if was_held && event.click_count > 1 && self.press_below(event, window, cx) {
            return true;
        }
        if !self.pick_up(event.position, window, cx) {
            return false;
        }
        self.grab(event.position, cx);
        if let Some(drag) = self.held.as_mut().and_then(|held| held.drag.as_mut()) {
            drag.was_held = was_held;
        }
        true
    }

    /// Marker and drawings don't hide the text below them, so a second click is for that. Whether there's any.
    fn press_below(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.find_boxes_at(event.position, cx);
        let is_picture = self.held().is_none_or(|item| matches!(item.what, What::Picture(_)));
        !is_picture && self.box_at(event.position, cx).is_some() && self.press_text(event, window, cx)
    }

    /// The mouse was pressed on what's held.
    pub(super) fn grab(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(part), Some(held)) = (self.part_at(at, cx), &self.held) else { return };
        let Some(from) = self.on_page(held.page, at, cx) else { return };
        let Some(page) = self.project.read(cx).page(held.page).cloned() else { return };
        let (slot, scale) = (held.slot, self.zoom(cx) * self.density);
        let Some(held) = &mut self.held else { return };
        held.drag = Some(Drag { part, from, before: held.item.clone(), is_moving: false, was_held: true });
        cx.notify();
        if matches!(held.item.what, What::Highlight(_)) {
            return;
        }
        // The last move may still be on its way to the page.
        held.lifted.get_or_insert_with(|| {
            let (item, to_view) = (held.item.clone(), page.to_view());
            let seen = (to_view * item.frame).transform_rect_bbox(item.area());
            let scale = scale.min((LARGEST / seen.width().max(seen.height())) as f32);
            let drawing = cx.background_spawn(async move { to_image(draw_item(&item, to_view, scale).ok()?) });
            let _drawing = cx.spawn(async move |this, cx| {
                let image = drawing.await;
                let _ = this.update(cx, |view, cx| {
                    if let Some(lifted) = view.held.as_mut().and_then(|held| held.lifted.as_mut()) {
                        lifted.image = image;
                        cx.notify();
                    }
                });
            });
            Lifted { below: Arc::new(page.without(slot)), image: None, _drawing }
        });
    }

    /// A position in the window as one on this page, in the PDF's own coordinates. It can be beside the page.
    fn on_page(&self, page: PageId, at: Point<Pixels>, cx: &App) -> Option<kurbo::Point> {
        Some(self.to_window(&self.spot(page, cx)?, cx).inverse() * to_kurbo(at))
    }

    pub(super) fn drag_item(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(at) = self.held.as_ref().and_then(|held| self.on_page(held.page, to, cx)) else { return };
        let zoom = self.zoom(cx) as f64;
        let page = self.held_place().and_then(|(page, _)| self.project.read(cx).page(page).cloned());
        let Some(Held { slot, item, drag: Some(drag), moved, .. }) = &mut self.held else { return };
        let way = at - drag.from;
        drag.is_moving |= way.hypot() * zoom >= DRAG;
        if drag.is_moving {
            *item = match drag.part {
                Part::Inside => Item { frame: Affine::translate(way) * drag.before.frame, ..drag.before.clone() },
                Part::Corner(right, bottom) => {
                    let from = drag.before.frame * corner(drag.before.area(), right, bottom);
                    drag.before.resized(right, bottom, from + way)
                }
            };
            let page = page.filter(|_| matches!(item.what, What::Highlight(_)));
            *moved = page.map(|page| Arc::new(page.with(Some(*slot), Edit::Item(item.clone()))));
            cx.notify();
        }
    }

    /// The mouse was released.
    pub(super) fn release_item(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.drag_item(at, cx);
        let drag = self.held.as_ref().and_then(|held| held.drag.as_ref());
        let is_second_click = drag.is_some_and(|d| d.was_held && !d.is_moving && d.part == Part::Inside);
        self.drop_item(at, cx);
        if is_second_click && !self.tool.is_pen() {
            let (button, modifiers) = (MouseButton::Left, Modifiers::default());
            let press = MouseDownEvent { button, position: at, modifiers, click_count: 1, first_mouse: false };
            self.press_below(&press, window, cx);
            if let Some(editor) = &self.editor {
                editor.update(cx, |e, cx| e.release(cx));
            }
        }
    }

    /// A drag is over, so the document hears of it.
    pub(super) fn drop_item(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(held) = &mut self.held else { return };
        held.moved = None;
        let Some(drag) = held.drag.take() else { return };
        cx.notify();
        let Some(held) = self.held.as_ref().filter(|held| held.item != drag.before) else { return };
        let (id, slot) = (held.page, held.slot);
        let Some(old) = self.spot(id, cx) else { return };
        // It can be dragged to another page, but not off all of them.
        let over = nearest(self.spots(cx), at).filter(|_| drag.part == Part::Inside);
        let over = over.filter(|over| self.can_change(&over.page, cx));
        let new = over.unwrap_or(Spot { page: old.page.clone(), area: old.area });
        let to_view = self.view_to_window(&new, cx).inverse() * self.to_window(&old, cx) * held.item.frame;
        let middle = to_view * held.item.area().center();
        let (width, height) = new.page.size();
        let back = kurbo::Point::new(middle.x.clamp(0., width), middle.y.clamp(0., height)) - middle;
        let item =
            Item { frame: new.page.to_view().inverse() * Affine::translate(back) * to_view, ..held.item.clone() };

        let (to, edit) = (new.page.id, Some(Edit::Item(item.clone())));
        let slot = self.project.update(cx, |p, cx| {
            let step = p.new_step();
            if to == id {
                return p.set_edit(id, Some(slot), edit, step, cx);
            }
            p.set_edit(id, Some(slot), None, step, cx);
            p.set_edit(to, None, edit, step, cx)
        });
        let Some(held) = &mut self.held else { return };
        (held.page, held.slot, held.item) = (to, slot, item);
        if let Some(lifted) = held.lifted.as_mut().filter(|_| to != id) {
            // That page doesn't show it yet.
            lifted.below = new.page;
        }
    }

    // What it looks like

    /// What the pointer looks like over an item.
    pub(super) fn item_cursor(&self, at: Point<Pixels>, cx: &App) -> Option<CursorStyle> {
        self.held_cursor(at, cx).or_else(|| self.item_at(at, cx).map(|_| CursorStyle::OpenHand))
    }

    /// The same, but only for what's held.
    pub(super) fn held_cursor(&self, at: Point<Pixels>, cx: &App) -> Option<CursorStyle> {
        let drag = self.held.as_ref().and_then(|held| held.drag.as_ref());
        match drag.map(|drag| drag.part).or_else(|| self.part_at(at, cx))? {
            Part::Corner(right, bottom) => {
                let (outline, to_window) = self.frame_of_held(cx)?;
                let way = to_window * corner(outline, right, bottom) - to_window * outline.center();
                let is_down = way.x * way.y > 0.;
                Some(if is_down { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft })
            }
            Part::Inside if drag.is_some() => Some(CursorStyle::ClosedHand),
            Part::Inside => Some(CursorStyle::OpenHand),
        }
    }

    /// The version of a page to show. While something is marked or moves, that isn't the one in the document.
    pub(super) fn version<'a>(&'a self, page: &'a Arc<Page>) -> &'a Arc<Page> {
        let held = self.held.as_ref().filter(|held| held.page == page.id);
        if let Some(page) = self.marked(page).or_else(|| held?.moved.as_ref()) {
            return page;
        }
        let is_moving = |held: &&Held| held.drag.as_ref().is_some_and(|drag| drag.is_moving);
        let lifted = held.filter(is_moving).and_then(|held| held.lifted.as_ref());
        lifted.filter(|lifted| lifted.image.is_some()).map_or(page, |lifted| &lifted.below)
    }

    /// What to paint above the pages. This needs to know which versions of them are on screen.
    pub(super) fn held_scene(&mut self, pages: &[(PageId, &Picture)], cx: &App) -> Option<HeldScene> {
        let (outline, to_window) = self.frame_of_held(cx)?;
        let held = self.held.as_mut()?;
        let shown = pages.iter().find(|(id, _)| *id == held.page).and_then(|(_, picture)| picture.version.as_ref());
        let is_below = |lifted: &&mut Lifted| shown.is_some_and(|shown| Arc::ptr_eq(shown, &lifted.below));
        let image = held.lifted.as_mut().filter(is_below).and_then(|lifted| lifted.image.clone());
        if image.is_none() && held.drag.is_none() {
            // It's part of the page again.
            held.lifted = None;
        }
        let lifted = image.map(|image| (to_bounds(held.item.area(), to_window), image));
        Some(HeldScene { outline, to_window, lifted })
    }
}

/// A corner of an area: left or right, and top or bottom.
fn corner(area: Rect, right: bool, bottom: bool) -> kurbo::Point {
    kurbo::Point::new(if right { area.x1 } else { area.x0 }, if bottom { area.y1 } else { area.y0 })
}

impl HeldScene {
    pub fn paint(self, view: Bounds<Pixels>, window: &mut Window, cx: &App) {
        if let Some((area, image)) = self.lifted {
            // This only fails when the graphics memory is full.
            let _ = window.paint_image(view, area, Corners::default(), image, 0, false);
        }
        let color = Look::of(cx).accent;
        paint_frame(self.outline, self.to_window, 1.5, color, window);
        for (right, bottom) in CORNERS {
            paint_dot(to_gpui(self.to_window * corner(self.outline, right, bottom)), HANDLE, color, window);
        }
    }
}
