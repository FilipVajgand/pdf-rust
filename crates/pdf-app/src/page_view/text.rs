//! Text boxes on the pages: pointing at them, clicking into them, and keeping the caret in sight.

use super::{PageView, Spot, Tool};
use crate::{
    TextEditor,
    editor::{EditorEvent, Notice, ROOM},
    look::BAR,
    shapes::{scale_of, text_cursor, to_bounds, to_kurbo},
};
use gpui::*;
use pdf_core::{
    Edit, Page, PageBox, PageFonts, PageId, TextBox,
    kurbo::{Affine, Rect},
    layout,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// Between the caret and the edge of the view.
const NEAR: Pixels = px(24.);
/// A click waits this long for a page's text. On real pages, that takes a few milliseconds.
const A_MOMENT: Duration = Duration::from_millis(100);

/// The text boxes of a page. They're found in the background.
pub struct Boxes {
    page: Arc<Page>,
    found: Vec<PageBox>,
    is_ready: bool,
    _finding: Task<()>,
}

impl Boxes {
    pub fn known(page: &Arc<Page>, found: Vec<PageBox>) -> Self {
        Self { page: page.clone(), found, is_ready: true, _finding: Task::ready(()) }
    }
}

/// A text box: its page, and its place among that page's boxes.
pub type BoxAt = (PageId, usize);

impl EventEmitter<Notice> for PageView {}

impl PageView {
    /// The text box that's being edited.
    pub fn editor(&self) -> Option<&Entity<TextEditor>> {
        self.editor.as_ref()
    }

    /// Starts editing a text box. If it has no slot yet, it gets one with the first change.
    pub(super) fn edit(
        &mut self,
        page: &Arc<Page>,
        slot: Option<usize>,
        text: TextBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| TextEditor::new(self.project.clone(), page, slot, text, window, cx));
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&editor, window, |view, editor, event, window, cx| match event {
            EditorEvent::Notice(notice) => cx.emit(notice.clone()),
            EditorEvent::Close if view.editor.as_ref() == Some(editor) => view.finish(window, cx),
            EditorEvent::Close => {}
        })
        .detach();
        window.focus(&editor.read(cx).focus.clone(), cx);
        self.bar.update(cx, |bar, cx| bar.follow(Some(&editor), cx));
        self.editor = Some(editor);
        self.place_editor(cx);
        cx.notify();
    }

    /// Ends editing. The text stays the way it is now. Nothing is chosen or picked up any more.
    pub fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.chosen, self.held) = (None, None);
        let Some(editor) = self.editor.take() else { return };
        self.bar.update(cx, |bar, cx| bar.follow(None, cx));
        if editor.read(cx).focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    // Where things are

    /// From points from a page's top left to the window.
    pub(super) fn view_to_window(&self, spot: &Spot, cx: &App) -> Affine {
        Affine::translate(to_kurbo(spot.area.origin).to_vec2()) * Affine::scale(self.zoom(cx) as f64)
    }

    /// From a page to the window.
    pub(super) fn to_window(&self, spot: &Spot, cx: &App) -> Affine {
        self.view_to_window(spot, cx) * spot.page.to_view()
    }

    /// Tells the editor where its page is.
    fn place_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else { return };
        if let Some(spot) = self.spot(editor.read(cx).page, cx) {
            let to_window = self.to_window(&spot, cx);
            editor.update(cx, |e, _| e.to_window = to_window);
        }
    }

    /// Keeps the pages in the view. Text that's being edited can reach over their edges, and the bar covers
    /// what's at the top, so there's room to scroll that into sight.
    pub(super) fn keep_in_reach(&mut self, cx: &mut Context<Self>) {
        self.place_editor(cx);
        let (all, view) = (self.layout(cx).1, self.bounds);
        let area = self.editor.as_ref().map(|e| e.read(cx).box_bounds());
        let limit = |content: Pixels, room: Pixels, area: Option<(Pixels, Pixels)>, cover: Pixels| {
            let (least, most) = (px(0.), (content - room).max(px(0.)));
            area.map_or((least, most), |(from, to)| (least.min(from - cover - NEAR), most.max(to + NEAR - room)))
        };
        let from_start = view.origin - self.scroll;
        let x = area.map(|a| (a.left() - from_start.x, a.right() - from_start.x));
        let y = area.map(|a| (a.top() - from_start.y, a.bottom() - from_start.y));
        let (x, y) = (limit(all.width, view.size.width, x, px(0.)), limit(all.height, view.size.height, y, BAR));
        let top = if self.has_pen_bar(cx) { y.0.min(-BAR) } else { y.0 };
        self.scroll = point(self.scroll.x.clamp(x.0, x.1), self.scroll.y.clamp(top, y.1));
        self.place_editor(cx);
    }

    /// Scrolls just far enough to bring an area into sight.
    fn reveal(&mut self, area: Bounds<Pixels>, cx: &mut Context<Self>) {
        let by = |from: Pixels, to: Pixels, low: Pixels, high: Pixels| {
            if from < low && to > high {
                px(0.)
            } else if from < low || to - from > high - low {
                from - low
            } else {
                (to - high).max(px(0.))
            }
        };
        let (view, cover) = (self.bounds, if self.editor.is_some() { BAR } else { px(0.) });
        self.scroll.x += by(area.left(), area.right(), view.left() + NEAR, view.right() - NEAR);
        self.scroll.y += by(area.top(), area.bottom(), view.top() + cover + NEAR, view.bottom() - NEAR);
        self.keep_in_reach(cx);
    }

    /// Follows the caret when it has moved.
    pub(super) fn follow_caret(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.clone()
            && editor.update(cx, |e, _| std::mem::take(&mut e.reveal))
        {
            self.reveal(editor.read(cx).caret_bounds(), cx);
        }
    }

    /// Scrolls to what undo or redo changed on a page, unless it's in sight.
    pub(super) fn show_change(&mut self, was: &Page, cx: &mut Context<Self>) {
        let Some(spot) = self.spot(was.id, cx) else { return };
        let is_new = |edit: &&Arc<Edit>, page: &Page| !page.edits().iter().any(|e| Arc::ptr_eq(e, edit));
        let now = &spot.page;
        let changed = now.edits().iter().find(|e| is_new(e, was));
        let changed = changed.or_else(|| was.edits().iter().find(|e| is_new(e, now)));
        let (area, frame) = match changed.map(|edit| &**edit) {
            Some(Edit::Text(b)) => (layout(b, &PageFonts::new(&now.source, now.index)).bounds, b.frame),
            Some(Edit::Item(item)) => (item.area(), item.frame),
            None => return,
        };
        self.reveal(to_bounds(area, self.to_window(&spot, cx) * frame), cx);
        cx.notify();
    }

    // Finding boxes

    /// Whether anything on a page can be changed. Its text has to be read for that. It nearly always is already,
    /// but for some damaged files that never ends, so the window can't wait for it. Then this says why.
    pub(super) fn can_change(&self, page: &Page, cx: &mut Context<Self>) -> bool {
        let text = if self.project.read(cx).rasters.has_given_up(page.id) {
            "This page can't be drawn, so nothing on it can be changed. It's saved the way it is."
        } else if !is_soon_read(page) {
            "This page is still being read. Try again in a moment."
        } else {
            return true;
        };
        cx.emit(Notice { text: text.into(), add_text_at: None });
        false
    }

    /// Finds the boxes of the pages in sight, and forgets the others.
    pub(super) fn find_boxes(&mut self, near: &[Spot], cx: &mut Context<Self>) {
        let rasters = &self.project.read(cx).rasters;
        let near = near.iter().map(|spot| spot.page.clone()).filter(|page| !rasters.has_given_up(page.id));
        let near: Vec<Arc<Page>> = near.collect();
        self.boxes.retain(|id, _| near.iter().any(|page| page.id == *id));
        for page in near {
            let id = page.id;
            if self.boxes.get(&id).is_some_and(|b| Arc::ptr_eq(&b.page, &page)) {
                continue;
            }
            let finding = cx.background_spawn({
                let page = page.clone();
                async move { page.boxes() }
            });
            let finding = cx.spawn(async move |this, cx| {
                let found = finding.await;
                let _ = this.update(cx, |view, cx| {
                    if let Some(b) = view.boxes.get_mut(&id) {
                        (b.found, b.is_ready) = (found, true);
                        cx.notify();
                    }
                });
            });
            // Until then, the ones from before.
            let found = self.boxes.remove(&id).map(|b| b.found).unwrap_or_default();
            self.boxes.insert(id, Boxes { page, found, is_ready: false, _finding: finding });
        }
    }

    /// Finds the boxes of the page at `at` right now, if they aren't known yet. Its text has been read.
    pub(super) fn find_boxes_at(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(page) = self.spot_at(at, cx).map(|spot| spot.page) else { return };
        if !self.boxes.get(&page.id).is_some_and(|b| b.is_ready && Arc::ptr_eq(&b.page, &page)) {
            self.boxes.insert(page.id, Boxes::known(&page, page.boxes()));
        }
    }

    /// The box at a position in the window. The changed ones are on top. Among the others, the smallest counts.
    pub(super) fn box_at(&self, at: Point<Pixels>, cx: &App) -> Option<BoxAt> {
        let spot = self.spot_at(at, cx)?;
        let to_window = self.to_window(&spot, cx);
        let is_hit = |b: &PageBox| {
            let to_window = to_window * b.text.frame;
            outline(b.bounds, to_window).contains(to_window.inverse() * to_kurbo(at))
        };
        let size = |b: &PageBox| b.bounds.area() * b.text.frame.determinant().abs();
        let boxes = self.boxes.get(&spot.page.id)?.found.iter().enumerate().filter(|(_, b)| is_hit(b));
        let order = |a: &PageBox, b: &PageBox| b.slot.cmp(&a.slot).then(size(a).total_cmp(&size(b)));
        boxes.min_by(|(_, a), (_, b)| order(a, b)).map(|(n, _)| (spot.page.id, n))
    }

    /// The version of a page whose boxes are known, and those.
    pub(super) fn boxes_of(&self, page: PageId) -> (Arc<Page>, &[PageBox]) {
        let boxes = &self.boxes[&page];
        (boxes.page.clone(), &boxes.found)
    }

    /// The box below the pointer, and what the pointer looks like there.
    pub(super) fn look_under(&self, at: Point<Pixels>, cx: &App) -> (Option<BoxAt>, Option<CursorStyle>) {
        if self.tool == Tool::AddText {
            let is_on_page = self.stretch.is_some() || self.spot_at(at, cx).is_some();
            return (None, is_on_page.then_some(CursorStyle::Crosshair));
        }
        if self.tool.is_pen() {
            return (None, self.pen_cursor(at, cx));
        }
        if let Some(cursor) = self.editor.as_ref().and_then(|e| e.read(cx).cursor(at)) {
            return (None, Some(cursor));
        }
        if let Some(cursor) = self.item_cursor(at, cx) {
            return (None, Some(cursor));
        }
        let hover = self.box_at(at, cx);
        let cursor = hover.and_then(|hover| self.outline_of(hover, cx)).map(|(_, to_window)| text_cursor(to_window));
        (hover, cursor)
    }

    /// The outline of a box in its own space, and the way from there to the window.
    pub(super) fn outline_of(&self, (page, n): BoxAt, cx: &App) -> Option<(Rect, Affine)> {
        let b = self.boxes.get(&page)?.found.get(n)?;
        let to_window = self.to_window(&self.spot(page, cx)?, cx) * b.text.frame;
        Some((outline(b.bounds, to_window), to_window))
    }

    // The mouse

    /// What the pointer looks like over the pages, if it isn't an arrow.
    pub fn cursor(&self) -> Option<CursorStyle> {
        self.cursor
    }

    pub(super) fn is_dragging(&self, cx: &App) -> bool {
        self.stretch.is_some()
            || self.stroke.is_some()
            || self.is_dragging_item()
            || self.editor.as_ref().is_some_and(|e| e.read(cx).is_dragging())
    }

    pub(super) fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.first_mouse && self.tool != Tool::EditText {
            // It only brought the window to the front. That shouldn't leave a dot.
            return;
        }
        let at = event.position;
        let page = self.spot_at(at, cx).map(|spot| spot.page);
        let is_in_editor = self.editor.as_ref().is_some_and(|e| e.read(cx).part_at(at).is_some());
        if page.as_ref().is_some_and(|page| !self.can_change(page, cx)) {
            self.finish(window, cx);
            window.focus(&self.focus, cx);
        } else if self.tool == Tool::AddText {
            self.start_box(at, window, cx);
        } else if self.tool.is_pen() {
            if self.is_on_held(at, cx) {
                self.grab(at, cx);
            } else {
                self.start_stroke(event, window, cx);
            }
        } else if !is_in_editor && self.press_item(event, window, cx) {
            // It's picked up, or the text below it is being edited.
        } else if event.modifiers.shift && !is_in_editor && self.choose(at, window, cx) {
            return;
        } else if !self.press_text(event, window, cx) {
            window.focus(&self.focus, cx);
            self.explain(at, cx);
        }
        if let Some(page) = page {
            self.project.update(cx, |p, cx| p.look_at(page.id, cx));
        }
    }

    /// A press on text. Whether there's any.
    pub(super) fn press_text(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.start_editing(event.position, window, cx);
        let Some(editor) = self.editor.clone() else { return false };
        window.focus(&editor.read(cx).focus.clone(), cx);
        editor.update(cx, |e, cx| e.press(event, cx));
        true
    }

    /// Edits the box at a position, or none if there isn't one.
    pub(super) fn start_editing(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(|e| e.read(cx).part_at(at).is_some()) {
            return;
        }
        self.finish(window, cx);
        self.find_boxes_at(at, cx);
        if let Some((page, n)) = self.box_at(at, cx) {
            let (page, found) = self.boxes_of(page);
            let b = found[n].clone();
            self.edit(&page, b.slot, (*b.text).clone(), window, cx);
        }
    }

    pub(super) fn pointed(
        &mut self,
        event: &MouseMoveEvent,
        is_over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stretch.is_some() {
            match event.pressed_button {
                Some(MouseButton::Left) => self.stretch_to(event.position, cx),
                _ => self.finish_stretch(window, cx),
            }
        } else if self.stroke.is_some() {
            match event.pressed_button {
                Some(MouseButton::Left) => self.stroke_to(event.position, cx),
                _ => self.finish_stroke(window, cx),
            }
        } else if self.is_dragging_item() {
            match event.pressed_button {
                Some(MouseButton::Left) => self.drag_item(event.position, cx),
                _ => self.drop_item(event.position, cx),
            }
        } else if let Some(editor) = self.editor.clone()
            && editor.read(cx).is_dragging()
        {
            editor.update(cx, |e, cx| match event.pressed_button {
                Some(MouseButton::Left) => e.drag_to(event.position, cx),
                // It was released somewhere else.
                _ => e.release(cx),
            });
        } else if is_over && self.look_under(event.position, cx) != (self.hover, self.cursor) {
            cx.notify();
        }
    }

    pub(super) fn released(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.stretch.is_some() {
            self.stretch_to(at, cx);
            self.finish_stretch(window, cx);
        } else if self.stroke.is_some() {
            self.stroke_to(at, cx);
            self.finish_stroke(window, cx);
        } else if self.is_dragging_item() {
            self.release_item(at, window, cx);
        } else if let Some(editor) = self.editor.clone().filter(|e| e.read(cx).is_dragging()) {
            editor.update(cx, |e, cx| e.release(cx));
        }
    }

    /// Says why nothing happens when you click on something that isn't text, or on text that can't be changed.
    fn explain(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((id, at)) = self.page_at(at, cx) else { return };
        let Some(page) = self.project.read(cx).page(id) else { return };
        let is_text = page.has_fixed_text_at(at);
        let text = if is_text {
            "This text can't be changed. You can add text on top."
        } else if page.is_picture() && !page.edits().iter().any(|edit| matches!(**edit, Edit::Text(_))) {
            "This page is a picture, so there's no text that can be changed. You can add text on top."
        } else {
            return;
        };
        // Once for each page is enough.
        if self.explained.insert((id, is_text)) {
            cx.emit(Notice { text: text.into(), add_text_at: Some((id, at)) });
        }
    }
}

/// Whether a page's text has been read, or is within a moment. That goes on in the background.
fn is_soon_read(page: &Page) -> bool {
    let end = Instant::now() + A_MOMENT;
    while !page.is_read() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    page.is_read()
}

/// Where the outline of a box is, with some room around its letters.
fn outline(bounds: Rect, to_window: Affine) -> Rect {
    let zoom = scale_of(to_window);
    bounds.inflate(ROOM.0 / zoom, ROOM.1 / zoom)
}

/// Listens to the mouse, above everything but the bar.
pub fn pointer(view: Entity<PageView>) -> impl IntoElement {
    let listen = move |_: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, cx: &mut App| {
        match view.read(cx).cursor {
            Some(style) if view.read(cx).is_dragging(cx) => window.set_window_cursor_style(style),
            Some(style) => window.set_cursor_style(style, &hitbox),
            None => {}
        }
        window.on_mouse_event({
            let (view, hitbox) = (view.clone(), hitbox.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || !hitbox.is_hovered(window) {
                    return;
                }
                match event.button {
                    MouseButton::Left => view.update(cx, |view, cx| view.pressed(event, window, cx)),
                    // The menu itself opens right after this.
                    MouseButton::Right => view.update(cx, |view, cx| view.right_clicked(event.position, window, cx)),
                    _ => return,
                }
                // The keyboard is where it belongs already.
                window.prevent_default();
            }
        });
        window.on_mouse_event({
            let (view, hitbox) = (view.clone(), hitbox.clone());
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() {
                    let is_over = hitbox.is_hovered(window);
                    view.update(cx, |view, cx| view.pointed(event, is_over, window, cx));
                }
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                view.update(cx, |view, cx| view.released(event.position, window, cx));
            }
        });
    };
    canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), listen)
        .absolute()
        .inset_0()
        .size_full()
}
