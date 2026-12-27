//! The highlighter and the pen.

use super::{PageView, Spot, Tool, items::DRAG};
use crate::{
    kept,
    raster::Picture,
    shapes::{paint_line, scale_of, text_cursor, to_hsla, to_kurbo},
};
use gpui::*;
use pdf_core::{
    Edit, Ink, Item, Page, PageBox, PageId, What,
    kurbo::{self, Affine, BezPath, Rect},
    letters_between, smooth, word_at,
};
use std::sync::Arc;

/// The pen remembers a place when it's this far from the last one, in screen points. The mouse only knows whole
/// ones, so a line that's drawn slowly would have tiny steps otherwise.
const STEP: f64 = 1.5;
/// Where there's no text, marker is at least this large, in points. It's as tall as a line of text.
const SMALLEST: kurbo::Size = kurbo::Size::new(4., 12.);

/// What's being marked or drawn.
pub(super) enum Stroke {
    /// Where the pen was on a page.
    Line(PageId, Vec<kurbo::Point>),
    Marker(Marker),
}

pub(super) struct Marker {
    page: Arc<Page>,
    boxes: Vec<PageBox>,
    /// Where the mouse was pressed: on the page and in the window.
    from: kurbo::Point,
    pressed: Point<Pixels>,
    /// The mouse went far enough that it isn't a click.
    is_moving: bool,
    areas: Vec<[kurbo::Point; 4]>,
    /// The page with these areas.
    marked: Option<Arc<Page>>,
}

/// A line that's painted above its page.
pub(super) struct LineScene {
    line: BezPath,
    to_window: Affine,
    width: f64,
    color: Hsla,
    page: Bounds<Pixels>,
}

impl Marker {
    fn cover(&mut self, areas: Vec<[kurbo::Point; 4]>, color: [u8; 3]) {
        if areas != self.areas {
            let marked = |areas| self.page.with(None, Edit::Item(Item::highlight(areas, color)));
            self.marked = (!areas.is_empty()).then(|| Arc::new(marked(&areas)));
            self.areas = areas;
        }
    }

    /// The letters on the way to a place, or if there are none, everything. Next to the place on the page is the
    /// closest one that you can see, in points from the page's top left.
    fn on_the_way(&self, to: kurbo::Point, seen: kurbo::Point) -> Vec<[kurbo::Point; 4]> {
        letters_between(&self.boxes, self.from, to).unwrap_or_else(|| {
            let to_view = self.page.to_view();
            let r = Rect::from_points(to_view * self.from, seen);
            let size = kurbo::Size::new(r.width().max(SMALLEST.width), r.height().max(SMALLEST.height));
            let r = Rect::from_center_size(r.center(), size);
            let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
            vec![corners.map(|corner| to_view.inverse() * kurbo::Point::from(corner))]
        })
    }
}

impl PageView {
    /// A press with the highlighter or the pen.
    pub(super) fn start_stroke(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
        let pressed = event.position;
        let Some(spot) = self.spot_at(pressed, cx) else { return };
        let from = self.to_window(&spot, cx).inverse() * to_kurbo(pressed);
        if self.tool == Tool::Draw {
            self.stroke = Some(Stroke::Line(spot.page.id, vec![from]));
            return;
        }
        self.find_boxes_at(pressed, cx);
        let (page, boxes) = self.boxes_of(spot.page.id);
        // A double click marks a word.
        let word = word_at(boxes, from).filter(|_| event.click_count > 1);
        let boxes = boxes.to_vec();
        let mut marker = Marker { page, boxes, from, pressed, is_moving: false, areas: vec![], marked: None };
        marker.cover(word.unwrap_or_default(), kept::pens(cx).marker);
        self.stroke = Some(Stroke::Marker(marker));
    }

    pub(super) fn stroke_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut stroke) = self.stroke.take() else { return };
        let page = match &stroke {
            Stroke::Line(page, _) => *page,
            Stroke::Marker(marker) => marker.page.id,
        };
        // Without its page, there's nothing left to do.
        let Some(spot) = self.spot(page, cx) else { return };
        let to = self.to_window(&spot, cx).inverse() * to_kurbo(at);
        match &mut stroke {
            Stroke::Line(_, points) => {
                let step = STEP / self.zoom(cx) as f64;
                if points.last().is_none_or(|last| last.distance(to) >= step) {
                    points.push(to);
                }
            }
            Stroke::Marker(marker) => {
                marker.is_moving |= to_kurbo(marker.pressed).distance(to_kurbo(at)) >= DRAG;
                if marker.is_moving {
                    let areas = marker.on_the_way(to, self.within(&spot, at, cx));
                    marker.cover(areas, kept::pens(cx).marker);
                }
            }
        }
        self.stroke = Some(stroke);
        cx.notify();
    }

    /// The mouse was released, so it's part of the page now.
    pub(super) fn finish_stroke(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pens = kept::pens(cx);
        let (page, item) = match self.stroke.take() {
            Some(Stroke::Line(page, points)) => (page, Item::ink(&[points], pens.width, pens.ink)),
            Some(Stroke::Marker(marker)) if !marker.areas.is_empty() => {
                (marker.page.id, Item::highlight(&marker.areas, pens.marker))
            }
            Some(Stroke::Marker(marker)) if !marker.is_moving => {
                self.pick_up(marker.pressed, window, cx);
                return;
            }
            _ => return,
        };
        cx.notify();
        if self.project.read(cx).page(page).is_none() {
            return;
        }
        let is_line = matches!(item.what, What::Ink(_));
        let slot = self.project.update(cx, |p, cx| {
            let step = p.new_step();
            p.set_edit(page, None, Some(Edit::Item(item)), step, cx)
        });
        let edit = self.project.read(cx).page(page).and_then(|page| page.edits().get(slot));
        self.fresh.extend(edit.filter(|_| is_line).map(|edit| (page, edit.clone())));
    }

    /// The page with what's being marked on it right now.
    pub(super) fn marked(&self, page: &Arc<Page>) -> Option<&Arc<Page>> {
        let Some(Stroke::Marker(marker)) = &self.stroke else { return None };
        marker.marked.as_ref().filter(|_| Arc::ptr_eq(&marker.page, page))
    }

    /// The line that's being drawn, and those that aren't part of their page's picture yet.
    pub(super) fn lines(&mut self, near: &[Spot], shown: &[(PageId, &Picture)], cx: &App) -> Vec<LineScene> {
        let has = |page: &Page, edit: &Arc<Edit>| page.edits().iter().any(|e| Arc::ptr_eq(e, edit));
        let project = self.project.read(cx);
        self.fresh.retain(|(id, edit)| {
            let versions =
                shown.iter().filter(|(page, _)| page == id).filter_map(|(_, picture)| picture.version.as_ref());
            !versions.into_iter().any(|page| has(page, edit)) && project.page(*id).is_some_and(|page| has(page, edit))
        });
        let line = |page: PageId, frame: Affine, Ink { strokes, width, color }: &Ink| {
            let spot = near.iter().find(|spot| spot.page.id == page)?;
            let to_window = self.to_window(spot, cx) * frame;
            let (width, color, page) = (width * scale_of(to_window), to_hsla(*color), spot.area);
            let line = |points: &Vec<_>| LineScene { line: smooth(points), to_window, width, color, page };
            Some(strokes.iter().map(line).collect::<Vec<_>>())
        };
        let fresh = self.fresh.iter().filter_map(|(page, edit)| match &**edit {
            Edit::Item(Item { frame, what: What::Ink(ink), .. }) => line(*page, *frame, ink),
            _ => None,
        });
        let mut lines: Vec<LineScene> = fresh.flatten().collect();
        if let Some(Stroke::Line(page, points)) = &self.stroke {
            let pens = kept::pens(cx);
            let now = Ink { strokes: vec![points.clone()], width: pens.width, color: pens.ink };
            lines.extend(line(*page, Affine::IDENTITY, &now).into_iter().flatten());
        }
        lines
    }

    /// What the pointer looks like with one of these tools.
    pub(super) fn pen_cursor(&self, at: Point<Pixels>, cx: &App) -> Option<CursorStyle> {
        if self.stroke.is_none() {
            // What's picked up can be moved.
            if let Some(cursor) = self.held_cursor(at, cx) {
                return Some(cursor);
            }
            self.spot_at(at, cx)?;
        }
        let text = if self.tool == Tool::Highlight { self.box_at(at, cx) } else { None };
        let text = text.and_then(|text| self.outline_of(text, cx));
        Some(text.map_or(CursorStyle::Crosshair, |(_, to_window)| text_cursor(to_window)))
    }
}

impl LineScene {
    pub fn paint(self, window: &mut Window) {
        window.with_content_mask(Some(ContentMask { bounds: self.page }), |window| {
            paint_line(&self.line, self.to_window, self.width, self.color, window);
        });
    }
}
