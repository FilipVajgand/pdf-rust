//! The text box that's being edited: its caret and selection, typing, and dragging its sides.

use crate::{
    Project, actions,
    kept::{self, TextLook},
    look::Look,
    shapes::{is_sideways, paint_area, paint_dot, paint_frame, scale_of, text_cursor, to_bounds, to_gpui, to_kurbo},
};
use gpui::{prelude::FluentBuilder, *};
use gpui_base::actions::{SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_component::input;
use pdf_core::{
    Align, Caret, Color, Edit, Layout, Page, PageBox, PageFonts, PageId, Style, Swap, TextBox,
    kurbo::{self, Affine, Rect, Vec2},
    layout,
};
use std::{collections::HashSet, ops::Range, sync::Arc, time::Duration};

/// Between the letters and the outline, in screen points.
pub const ROOM: (f64, f64) = (7., 3.);
/// Handles are circles this large.
const HANDLE: f64 = 4.5;
/// A drag starts after this many screen points, so that a click doesn't move anything.
const DRAG: f64 = 3.;
const BLINK: Duration = Duration::from_millis(530);

/// Something you should know about what you just did.
#[derive(Clone)]
pub struct Notice {
    pub text: SharedString,
    /// Where text can be added instead.
    pub add_text_at: Option<(PageId, kurbo::Point)>,
}

pub enum EditorEvent {
    Notice(Notice),
    /// The box is gone, or you're done with it.
    Close,
}

impl EventEmitter<EditorEvent> for TextEditor {}

/// What's below the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Text,
    Left,
    Right,
    Outline,
}

/// Changes of the same kind in a row are undone together.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Typing,
    Deleting,
    Dragging,
    Once,
}

enum Drag {
    /// Selects letters, words or lines (after 1, 2 or 3 clicks), starting with what the click selected.
    Select {
        clicks: usize,
        from: Range<usize>,
    },
    /// Moves one side. `off` is where it was picked up.
    Side {
        right: bool,
        off: f64,
    },
    Move {
        from: kurbo::Point,
        frame: Affine,
        is_moving: bool,
    },
}

/// What the selected text looks like. `None` if it's not all the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub family: Option<String>,
    pub size: Option<f64>,
    pub color: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub align: Align,
}

pub struct TextEditor {
    project: Entity<Project>,
    pub focus: FocusHandle,
    pub page: PageId,
    /// Which of the page's edits it is, once something has changed.
    slot: Option<usize>,
    fonts: PageFonts,
    text: TextBox,
    arranged: Layout,
    caret: Caret,
    /// Where the selection starts. It ends at the caret.
    anchor: usize,
    /// Where the caret wants to be on the next line.
    column: Option<f64>,
    /// Text that isn't finished yet, such as an accent that waits for its letter.
    marked: Option<Range<usize>>,
    /// The style of text that was just deleted. What's typed next gets it.
    style: Option<Style>,
    is_box_selected: bool,
    in_the_way: bool,
    step: Option<(Kind, u64)>,
    drag: Option<Drag>,
    /// The page as it was when this last looked.
    seen: Arc<Page>,
    /// From the page to the window.
    pub to_window: Affine,
    /// The caret has moved, so it should be in sight.
    pub reveal: bool,
    is_caret_shown: bool,
    blinking: Task<()>,
    /// The window is in front, so what you type goes there.
    is_in_front: bool,
}

impl TextEditor {
    pub fn new(
        project: Entity<Project>,
        page: &Arc<Page>,
        slot: Option<usize>,
        text: TextBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&project, |e, _, cx| e.follow(cx)).detach();
        cx.observe_window_activation(window, |e, window, cx| {
            e.is_in_front = window.is_window_active();
            e.blink(cx);
            cx.notify();
        })
        .detach();
        let fonts = PageFonts::new(&page.source, page.index);
        let mut new = Self {
            project,
            focus: cx.focus_handle(),
            page: page.id,
            slot,
            arranged: layout(&text, &fonts),
            fonts,
            text,
            caret: Caret::default(),
            anchor: 0,
            column: None,
            marked: None,
            style: None,
            is_box_selected: false,
            in_the_way: false,
            step: None,
            drag: None,
            seen: page.clone(),
            to_window: Affine::IDENTITY,
            reveal: false,
            is_caret_shown: true,
            blinking: Task::ready(()),
            is_in_front: true,
        };
        new.look_around();
        new.blink(cx);
        new
    }

    pub fn text(&self) -> &TextBox {
        &self.text
    }

    pub fn slot(&self) -> Option<usize> {
        self.slot
    }

    pub fn caret(&self) -> Caret {
        self.caret
    }

    pub fn selected(&self) -> Range<usize> {
        self.anchor.min(self.caret.index)..self.anchor.max(self.caret.index)
    }

    pub fn is_box_selected(&self) -> bool {
        self.is_box_selected
    }

    /// It covers other text, or isn't all on the page.
    pub fn is_in_the_way(&self) -> bool {
        self.in_the_way
    }

    /// Whether this is the box that's being edited.
    pub fn is(&self, b: &PageBox) -> bool {
        match (&b.text.from, &self.text.from) {
            (Some(a), Some(b)) => a.letters == b.letters,
            (None, None) => b.slot == self.slot,
            _ => false,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// What changes to the look apply to: the selected words, or everything.
    fn target(&self) -> Range<usize> {
        let selected = self.selected();
        if selected.is_empty() || self.is_box_selected { 0..self.text.chars.len() } else { selected }
    }

    // Changing the text

    /// Works out the lines again, and whether they're in the way.
    fn arrange(&mut self) {
        self.arranged = layout(&self.text, &self.fonts);
        self.look_around();
    }

    fn look_around(&mut self) {
        let others: Vec<PageBox> = self.seen.boxes().into_iter().filter(|b| !self.is(b)).collect();
        self.in_the_way = self.seen.is_in_the_way(&self.text, &self.arranged, &others);
    }

    /// Changes the box, and the document along with it.
    fn change<R>(&mut self, kind: Kind, cx: &mut Context<Self>, f: impl FnOnce(&mut TextBox, &PageFonts) -> R) -> R {
        let before = self.text.clone();
        let result = f(&mut self.text, &self.fonts);
        if self.text != before {
            self.arrange();
            // A new box becomes part of the document once there's something in it.
            if self.slot.is_none() && self.text.from.is_none() && self.text.chars.is_empty() {
                return result;
            }
            let known = self.step.filter(|(last, _)| *last == kind && kind != Kind::Once);
            let (page, slot, edit) = (self.page, self.slot, Edit::Text(self.text.clone()));
            let (step, slot, now) = self.project.update(cx, |p, cx| {
                let step = known.map_or_else(|| p.new_step(), |(_, step)| step);
                let slot = p.set_edit(page, slot, Some(edit), step, cx);
                (step, slot, p.page(page).cloned())
            });
            (self.step, self.slot) = (Some((kind, step)), Some(slot));
            self.seen = now.unwrap_or(self.seen.clone());
            self.reveal = kind != Kind::Dragging;
            self.blink(cx);
        }
        result
    }

    /// Puts something else in the place of some characters.
    fn put(&mut self, range: Range<usize>, text: &str, kind: Kind, cx: &mut Context<Self>) {
        let style = self.style.take().filter(|_| range.is_empty());
        let deleted = self.text.chars.get(range.start).filter(|_| text.is_empty() && !range.is_empty());
        let deleted = deleted.map(|c| self.text.styles[c.style].clone());
        let (end, swaps) = self.change(kind, cx, |b, fonts| fonts.type_in(b, range, text, style));
        (self.caret, self.anchor, self.column, self.style) = (end.into(), end, None, deleted);
        self.tell(swaps, cx);
        cx.notify();
    }

    /// Says which fonts were switched, unless that's known already.
    fn tell(&mut self, swaps: Vec<Swap>, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        for swap in swaps {
            if self.project.update(cx, |p, _| p.is_news(&swap)) {
                let text = swap.to_string().into();
                cx.emit(EditorEvent::Notice(Notice { text, add_text_at: None }));
            }
        }
    }

    /// Deletes what's selected, or else everything up to a place.
    fn delete(&mut self, to: impl Fn(&Self) -> usize, cx: &mut Context<Self>) {
        if self.is_box_selected {
            return self.delete_box(cx);
        }
        let mut range = self.selected();
        if range.is_empty() {
            let to = to(self);
            range = range.start.min(to)..range.end.max(to);
        }
        if !range.is_empty() {
            self.marked = None;
            self.put(range, "", Kind::Deleting, cx);
        }
    }

    fn delete_box(&mut self, cx: &mut Context<Self>) {
        if self.text.from.is_some() {
            self.change(Kind::Once, cx, |b, _| b.chars.clear());
        } else if let Some(slot) = self.slot.take() {
            let page = self.page;
            self.project.update(cx, |p, cx| {
                let step = p.new_step();
                p.set_edit(page, Some(slot), None, step, cx)
            });
        }
        cx.emit(EditorEvent::Close);
    }

    /// The document has changed. If that wasn't done here, it was undo or something like it.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.project.read(cx).page(self.page).cloned() else { return cx.emit(EditorEvent::Close) };
        if Arc::ptr_eq(&page, &self.seen) {
            return;
        }
        let (before, edits) = (self.seen.edits(), page.edits());
        let text_at = |slot: usize| match edits.get(slot).map(|edit| &**edit) {
            Some(Edit::Text(b)) => Some((Some(slot), b.clone())),
            _ => None,
        };
        let mine = if let Some(from) = &self.text.from {
            let is_mine = |b: &TextBox| b.from.as_ref().is_some_and(|other| other.letters == from.letters);
            (0..edits.len()).filter_map(text_at).find(|(_, b)| is_mine(b))
        } else {
            // Undo can move it to another slot. If it's changed instead, there's something new in the same one.
            let last = self.slot.and_then(|slot| before.get(slot));
            let moved = last.and_then(|last| edits.iter().position(|edit| Arc::ptr_eq(edit, last)));
            let is_new = |slot: &usize| before.iter().all(|old| edits.get(*slot).is_none_or(|e| !Arc::ptr_eq(old, e)));
            moved.or(self.slot.filter(is_new)).and_then(text_at)
        };
        let now = mine.or_else(|| Some((None, (*page.original_box(&self.text)?).clone())));
        let Some((slot, text)) = now else { return cx.emit(EditorEvent::Close) };
        let is_same = text == self.text;
        let end = end_of_change(&self.text, &text);
        (self.slot, self.text, self.seen) = (slot, text, page);
        self.arrange();
        if !is_same {
            let end = end.unwrap_or(self.caret.index);
            (self.caret, self.anchor, self.marked, self.style, self.step) = (end.into(), end, None, None, None);
            self.reveal = true;
        }
        cx.notify();
    }

    // Moving the caret

    fn go(&mut self, to: impl Into<Caret>, keep_selection: bool, cx: &mut Context<Self>) {
        self.caret = to.into();
        if !keep_selection {
            self.anchor = self.caret.index;
        }
        (self.column, self.marked, self.style, self.step) = (None, None, None, None);
        (self.is_box_selected, self.reveal) = (false, true);
        self.blink(cx);
        cx.notify();
    }

    fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.anchor = range.start;
        self.go(range.end, true, cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.select(0..self.text.chars.len(), cx);
    }

    /// One character on or back. Without Shift, a selection ends there first.
    fn step(&mut self, on: bool, select: bool, cx: &mut Context<Self>) {
        let (selected, at) = (self.selected(), self.caret.index);
        let to = match (selected.is_empty() || select, on) {
            (true, true) => self.text.after(at),
            (true, false) => self.text.before(at),
            (false, true) => selected.end,
            (false, false) => selected.start,
        };
        self.go(to, select, cx);
    }

    fn line_step(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let selected = self.selected();
        let from = match (select || selected.is_empty(), down) {
            (true, _) => self.caret,
            (false, true) => selected.end.into(),
            (false, false) => selected.start.into(),
        };
        let x = self.column.unwrap_or_else(|| self.arranged.caret(&self.text, from).x0);
        let (line, last) = (self.arranged.line_of(from), self.arranged.lines.len() - 1);
        let to = match down {
            true if line == last => self.text.chars.len().into(),
            false if line == 0 => Caret::default(),
            true => self.arranged.nearest_on(&self.text, line + 1, x),
            false => self.arranged.nearest_on(&self.text, line - 1, x),
        };
        self.go(to, select, cx);
        self.column = Some(x);
    }

    fn line_start(&self) -> usize {
        self.arranged.lines[self.arranged.line_of(self.caret)].chars.start
    }

    fn line_end(&self) -> Caret {
        self.arranged.nearest_on(&self.text, self.arranged.line_of(self.caret), 1e9)
    }

    // How the text looks

    /// What the bar shows.
    pub fn shown(&self) -> Shown {
        let b = &self.text;
        let mut used: Vec<usize> = b.chars[self.target()].iter().map(|c| c.style).collect();
        used.sort_unstable();
        used.dedup();
        if used.is_empty() {
            used.push(b.style);
        }
        let styles = || used.iter().map(|&i| &b.styles[i]);
        fn common<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
            let first = all.next()?;
            all.all(|other| other == first).then_some(first)
        }
        let seen = |s: &Style| match s.color {
            Color::Rgb(rgb) => Some(rgb),
            Color::File { seen, .. } => seen.map(|[r, g, b, _]| [r, g, b]),
        };
        Shown {
            family: common(styles().map(|s| self.fonts.family(s.font))),
            size: common(styles().map(|s| (s.size * 10.).round() / 10.)),
            color: common(styles().map(seen)).flatten(),
            bold: styles().all(|s| self.fonts.look(s.font).bold),
            italic: styles().all(|s| self.fonts.look(s.font).italic),
            align: b.align,
        }
    }

    /// The families that the page uses.
    pub fn families(&self) -> Vec<String> {
        self.fonts.families()
    }

    /// The colours that text on the page has.
    pub fn colors(&self) -> Vec<[u8; 3]> {
        let mut known = HashSet::new();
        let letters = self.fonts.text().letters.iter().filter(|l| l.visible);
        letters.filter_map(|l| l.color).map(|[r, g, b, _]| [r, g, b]).filter(|c| known.insert(*c)).collect()
    }

    fn change_look(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TextBox, &PageFonts, Range<usize>) -> Vec<Swap>,
    ) {
        let range = self.target();
        let is_all_new = self.text.from.is_none() && range.len() == self.text.chars.len();
        let swaps = self.change(Kind::Once, cx, |b, fonts| f(b, fonts, range));
        if is_all_new {
            self.keep_look(cx);
        }
        self.tell(swaps, cx);
        cx.notify();
    }

    /// The next new text starts out like this one.
    fn keep_look(&self, cx: &mut App) {
        let (now, last) = (self.shown(), kept::new_text(cx));
        let look = TextLook {
            family: now.family.unwrap_or(last.family),
            size: now.size.unwrap_or(last.size),
            color: now.color.unwrap_or(last.color),
            bold: now.bold,
            italic: now.italic,
        };
        kept::keep_new_text(look, cx);
    }

    pub fn toggle_bold(&mut self, cx: &mut Context<Self>) {
        let bold = !self.shown().bold;
        self.change_look(cx, |b, fonts, range| fonts.set_look(b, range, Some(bold), None));
        self.say_if_missing(self.shown().bold == bold, "bold", cx);
    }

    pub fn toggle_italic(&mut self, cx: &mut Context<Self>) {
        let italic = !self.shown().italic;
        self.change_look(cx, |b, fonts, range| fonts.set_look(b, range, None, Some(italic)));
        self.say_if_missing(self.shown().italic == italic, "italic", cx);
    }

    fn say_if_missing(&self, is_done: bool, look: &str, cx: &mut Context<Self>) {
        if !is_done {
            let text = format!("No font on this Mac has these letters in {look}.").into();
            cx.emit(EditorEvent::Notice(Notice { text, add_text_at: None }));
        }
    }

    pub fn set_family(&mut self, family: &str, cx: &mut Context<Self>) {
        self.change_look(cx, |b, fonts, range| fonts.set_family(b, range, family));
    }

    /// Changes the size of the letters. `f` gets the size they have now.
    pub fn resize(&mut self, f: impl Fn(f64) -> f64, cx: &mut Context<Self>) {
        self.change_look(cx, |b, _, range| {
            b.restyle(range, |s| s.set_size(f(s.size).clamp(1., 999.)));
            vec![]
        });
    }

    pub fn set_color(&mut self, color: [u8; 3], cx: &mut Context<Self>) {
        self.change_look(cx, |b, _, range| {
            b.restyle(range, |s| s.set_color(Color::Rgb(color)));
            vec![]
        });
    }

    pub fn set_align(&mut self, align: Align, cx: &mut Context<Self>) {
        self.change_look(cx, |b, fonts, _| {
            b.set_align(align, fonts);
            vec![]
        });
    }

    // Where it is on screen

    /// From the box's own space to the window.
    fn to_screen(&self) -> Affine {
        self.to_window * self.text.frame
    }

    /// The outline in the box's own space.
    fn outline(&self) -> Rect {
        let mut area = self.arranged.bounds;
        if !self.is_box_selected {
            area = area.union(self.arranged.caret(&self.text, self.caret));
        }
        let zoom = scale_of(self.to_screen());
        area.inflate(ROOM.0 / zoom, ROOM.1 / zoom)
    }

    pub fn box_bounds(&self) -> Bounds<Pixels> {
        to_bounds(self.outline(), self.to_screen())
    }

    pub fn caret_bounds(&self) -> Bounds<Pixels> {
        to_bounds(self.arranged.caret(&self.text, self.caret), self.to_screen())
    }

    /// The middle of the handle on one side.
    pub fn handle(&self, right: bool) -> Point<Pixels> {
        let area = self.outline();
        to_gpui(self.to_screen() * kurbo::Point::new(if right { area.x1 } else { area.x0 }, area.center().y))
    }

    /// What a press at this position in the window would get hold of.
    pub fn part_at(&self, at: Point<Pixels>) -> Option<Part> {
        let (to_screen, area) = (self.to_screen(), self.outline());
        let zoom = scale_of(to_screen);
        // In screen points, but along the sides of the box.
        let (at, area) = ((to_screen.inverse() * to_kurbo(at)).to_vec2() * zoom, area.scale_from_origin(zoom));
        let is_on =
            |side: f64, out: f64| (-3.0..=9.).contains(&((at.x - side) * out)) && (at.y - area.center().y).abs() <= 9.;
        if is_on(area.x1, 1.) {
            Some(Part::Right)
        } else if is_on(area.x0, -1.) {
            Some(Part::Left)
        } else if area.inflate(-1.5, -1.5).contains(at.to_point()) {
            Some(Part::Text)
        } else {
            area.inflate(4.5, 4.5).contains(at.to_point()).then_some(Part::Outline)
        }
    }

    pub fn cursor(&self, at: Point<Pixels>) -> Option<CursorStyle> {
        let part = match &self.drag {
            Some(Drag::Side { .. }) => Part::Right,
            Some(Drag::Move { .. }) => Part::Outline,
            Some(Drag::Select { .. }) => Part::Text,
            None => self.part_at(at)?,
        };
        Some(match part {
            Part::Text => text_cursor(self.to_screen()),
            Part::Outline if self.is_dragging() => CursorStyle::ClosedHand,
            Part::Outline => CursorStyle::OpenHand,
            _ if is_sideways(self.to_screen()) => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeLeftRight,
        })
    }

    // The mouse

    pub fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let on_page = self.to_window.inverse() * to_kurbo(event.position);
        let at = self.text.frame.inverse() * on_page;
        self.step = None;
        let part = self.part_at(event.position).unwrap_or(Part::Text);
        match part {
            Part::Left | Part::Right if event.click_count == 2 => self.unwrap(cx),
            Part::Left | Part::Right => {
                let (right, bounds) = (part == Part::Right, self.arranged.bounds);
                self.drag = Some(Drag::Side { right, off: at.x - if right { bounds.x1 } else { bounds.x0 } });
            }
            Part::Outline => {
                self.drag = Some(Drag::Move { from: on_page, frame: self.text.frame, is_moving: false });
            }
            Part::Text => {
                let place = self.arranged.nearest(&self.text, at);
                let clicks = event.click_count.min(3);
                if event.modifiers.shift {
                    self.go(place, true, cx);
                    self.drag = Some(Drag::Select { clicks: 1, from: self.anchor..self.anchor });
                } else {
                    let from = self.unit(clicks, at);
                    if clicks == 1 {
                        self.go(place, false, cx)
                    } else {
                        self.select(from.clone(), cx)
                    }
                    self.drag = Some(Drag::Select { clicks, from });
                }
                // The text must not move away from under the pointer.
                self.reveal = false;
            }
        }
        cx.notify();
    }

    /// A right click. The caret goes there, unless that's on what's selected already.
    pub fn aim(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let at = self.to_screen().inverse() * to_kurbo(at);
        let mut selected = self.arranged.selection(&self.text, self.selected()).into_iter();
        if !self.is_box_selected && !selected.any(|area| area.contains(at)) {
            self.go(self.arranged.nearest(&self.text, at), false, cx);
            self.reveal = false;
        }
    }

    /// What a click, double click or triple click selects.
    fn unit(&self, clicks: usize, at: kurbo::Point) -> Range<usize> {
        let place = self.arranged.nearest(&self.text, at);
        match (clicks, self.arranged.char_at(at)) {
            (2, Some(letter)) => self.text.word_around(letter),
            (3, _) => {
                let line = self.arranged.line_of(place);
                self.arranged.lines[line].chars.start..self.arranged.nearest_on(&self.text, line, 1e9).index
            }
            _ => place.index..place.index,
        }
    }

    pub fn drag_to(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let on_page = self.to_window.inverse() * to_kurbo(to);
        let at = self.text.frame.inverse() * on_page;
        match self.drag.take() {
            Some(Drag::Select { clicks, from }) => {
                let to = self.unit(clicks, at);
                let caret = self.arranged.nearest(&self.text, at);
                (self.anchor, self.caret) = match to.start < from.start {
                    true => (from.end, to.start.into()),
                    false if clicks == 1 => (from.start, caret),
                    false => (from.start, to.end.max(from.end).into()),
                };
                (self.column, self.reveal) = (None, true);
                self.blink(cx);
                self.drag = Some(Drag::Select { clicks, from });
            }
            Some(Drag::Side { right, off }) => {
                self.set_side(right, at.x - off, cx);
                // The box's own space moves along with the side that the text is held at.
                self.drag = Some(Drag::Side { right, off });
            }
            Some(Drag::Move { from, frame, is_moving }) => {
                let by = on_page - from;
                let is_moving = is_moving || by.hypot() * scale_of(self.to_window) >= DRAG;
                if is_moving {
                    let now = self.keep_on_page(Affine::translate(by) * frame, frame);
                    self.change(Kind::Dragging, cx, |b, _| b.frame = now);
                }
                self.drag = Some(Drag::Move { from, frame, is_moving });
            }
            None => {}
        }
        cx.notify();
    }

    /// The page's paper, as it's shown.
    fn paper(&self) -> Rect {
        let (width, height) = self.seen.size();
        Rect::new(0., 0., width, height)
    }

    /// Moves a box back so far that its text stays on the page. Nobody would find it anywhere else.
    fn keep_on_page(&self, wanted: Affine, before: Affine) -> Affine {
        let letters = self.arranged.lines.iter().flat_map(|line| &line.at);
        let ends = letters.map(|at| (at.x, at.x + at.width)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let mut text = self.arranged.bounds;
        // The box can be much wider.
        (text.x0, text.x1) = ends.unwrap_or((text.x0, text.x1));
        let to_view = self.seen.to_view();
        let seen = |frame: Affine| (to_view * frame).transform_rect_bbox(text);
        // Some of it may be beyond the edge already. It can stay there, but it doesn't go any further.
        let (now, room) = (seen(wanted), self.paper().union(seen(before)));
        let back = |from: f64, to: f64, start: f64, end: f64| (start - from).max(0.) + (end - to).min(0.);
        let back = Vec2::new(back(now.x0, now.x1, room.x0, room.x1), back(now.y0, now.y1, room.y0, room.y1));
        to_view.inverse() * Affine::translate(back) * to_view * wanted
    }

    /// Puts one side of the box at `x`. The other one stays where it is, and the text wraps.
    fn set_side(&mut self, right: bool, x: f64, cx: &mut Context<Self>) {
        let bounds = self.arranged.bounds;
        // Text at that side would leave the page along with it. Some is beyond the edge already.
        let to_box = (self.seen.to_view() * self.text.frame).inverse();
        let page = to_box.transform_rect_bbox(self.paper()).union(bounds);
        let x = x.clamp(page.x0, page.x1);
        // There has to be room for a letter.
        let least = self.text.usual_size;
        let (x0, x1) =
            if right { (bounds.x0, x.max(bounds.x0 + least)) } else { (x.min(bounds.x1 - least), bounds.x1) };
        let held = |x0: f64, x1: f64| match self.text.align {
            Align::Left | Align::Justify => x0,
            Align::Center => (x0 + x1) / 2.,
            Align::Right => x1,
        };
        let by = Vec2::new(held(x0, x1) - held(bounds.x0, bounds.x1), 0.);
        self.change(Kind::Dragging, cx, |b, _| {
            b.width = Some(x1 - x0);
            b.frame *= Affine::translate(by);
        });
    }

    /// Makes the box as wide as its text again. A paragraph gets the width it had in the file.
    fn unwrap(&mut self, cx: &mut Context<Self>) {
        let width = self.text.from.as_ref().and_then(|from| from.width);
        self.change(Kind::Once, cx, |b, _| b.width = width);
    }

    pub fn release(&mut self, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Move { is_moving: false, .. }) => self.select_box(cx),
            Some(Drag::Select { .. }) => self.reveal = true,
            _ => {}
        }
        self.step = None;
        cx.notify();
    }

    pub fn select_box(&mut self, cx: &mut Context<Self>) {
        (self.is_box_selected, self.anchor, self.marked) = (true, self.caret.index, None);
        cx.notify();
    }

    // The clipboard

    fn copy(&self, cx: &mut Context<Self>) {
        let range = if self.is_box_selected { self.target() } else { self.selected() };
        if !range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text.text_of(range)));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        // Many programs copy a line together with its end.
        let text = text.strip_suffix('\n').map_or(&*text, |t| t.strip_suffix('\r').unwrap_or(t));
        if !self.is_box_selected {
            self.marked = None;
            self.put(self.selected(), text, Kind::Once, cx);
        }
    }

    // Painting

    /// Shows the caret, and lets it blink from now on.
    fn blink(&mut self, cx: &mut Context<Self>) {
        self.is_caret_shown = self.is_in_front;
        if !self.is_in_front {
            self.blinking = Task::ready(());
            return;
        }
        self.blinking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let next = this.update(cx, |e, cx| {
                    e.is_caret_shown = !e.is_caret_shown;
                    cx.notify();
                });
                if next.is_err() {
                    break;
                }
            }
        });
    }

    fn paint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (look, to_screen) = (Look::of(cx), self.to_screen());
        let zoom = scale_of(to_screen);
        let has_focus = self.focus.is_focused(window);
        for area in self.arranged.selection(&self.text, self.selected()) {
            paint_area(area, to_screen, look.accent.opacity(0.28), window);
        }
        let color = if self.in_the_way { look.warning } else { look.accent };
        paint_frame(self.outline(), to_screen, 1.5, color, window);
        for right in [false, true] {
            paint_dot(self.handle(right), HANDLE, color, window);
        }
        if self.is_box_selected {
            return;
        }
        for area in self.marked.clone().into_iter().flat_map(|range| self.arranged.selection(&self.text, range)) {
            let line = Rect::new(area.x0, area.y1 - 1. / zoom, area.x1, area.y1);
            paint_area(line, to_screen, look.accent, window);
        }
        if has_focus && self.is_caret_shown && self.selected().is_empty() {
            let caret = self.arranged.caret(&self.text, self.caret).inflate(0.75 / zoom, 0.);
            paint_area(caret, to_screen, look.accent, window);
        }
    }

    // The Mac counts characters in its own way: "😀" is two.

    fn mac_length(&self, range: Range<usize>) -> usize {
        self.text.text_of(range).encode_utf16().count()
    }

    fn mac_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.mac_length(0..range.start);
        start..start + self.mac_length(range)
    }

    fn own_range(&self, range: Range<usize>) -> Range<usize> {
        let mut ends = vec![0];
        for i in 0..self.text.chars.len() {
            ends.push(ends[i] + self.mac_length(i..i + 1));
        }
        let place = |n: usize| ends.partition_point(|end| *end < n).min(self.text.chars.len());
        place(range.start)..place(range.end)
    }
}

/// Where two texts stop being different, as a place in the new one. `None` if they say the same.
fn end_of_change(old: &TextBox, new: &TextBox) -> Option<usize> {
    let same =
        |(a, b): &(&pdf_core::Char, &pdf_core::Char)| a.text == b.text && old.styles[a.style] == new.styles[b.style];
    let front = old.chars.iter().zip(&new.chars).take_while(same).count();
    let back = old.chars[front..].iter().rev().zip(new.chars[front..].iter().rev()).take_while(same).count();
    (front < old.chars.len().max(new.chars.len())).then_some(new.chars.len() - back)
}

/// Text that the Mac sends: typed letters, and accents and signs that are being put together.
impl EntityInputHandler for TextEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.own_range(range);
        *adjusted = Some(self.mac_range(range.clone()));
        Some(self.text.text_of(range))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.mac_range(self.selected()), reversed: self.caret.index < self.anchor })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.mac_range(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.own_range(range)).or(self.marked.take()).unwrap_or(self.selected());
        self.marked = None;
        self.put(range, text, Kind::Typing, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.own_range(range)).or(self.marked.clone()).unwrap_or(self.selected());
        let start = range.start;
        self.marked = Some(range.clone());
        self.put(range, text, Kind::Typing, cx);
        let end = self.caret.index;
        self.marked = (end > start).then_some(start..end);
        if let Some(selected) = selected {
            let before = self.mac_length(0..start);
            let selected = self.own_range(before + selected.start..before + selected.end);
            (self.anchor, self.caret) = (selected.start.min(end), selected.end.min(end).into());
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.own_range(range);
        let areas = self.arranged.selection(&self.text, range.clone());
        let area = areas.first().copied().unwrap_or(self.arranged.caret(&self.text, range.start.into()));
        Some(to_bounds(area, self.to_screen()))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let at = self.to_screen().inverse() * to_kurbo(at);
        Some(self.mac_length(0..self.arranged.nearest(&self.text, at).index))
    }
}

impl Render for TextEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                this.update(cx, |e, cx| e.paint(window, cx));
            });
            let e = this.read(cx);
            if !e.is_box_selected {
                window.handle_input(&e.focus.clone(), ElementInputHandler::new(bounds, this.clone()), cx);
            }
        };
        // The shortcuts of the standard text fields.
        div()
            .absolute()
            .inset_0()
            .key_context("Input")
            .track_focus(&self.focus)
            .map(|d| moving(d, cx))
            .map(|d| changing(d, cx))
            .child(canvas(|_, _, _| (), paint).size_full())
    }
}

/// Moving the caret and selecting.
fn moving(d: Div, cx: &mut Context<TextEditor>) -> Div {
    type E = TextEditor;
    d.on_action(cx.listener(|e: &mut E, _: &input::MoveLeft, _, cx| e.step(false, false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveRight, _, cx| e.step(true, false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &SelectLeft, _, cx| e.step(false, true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &SelectRight, _, cx| e.step(true, true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveUp, _, cx| e.line_step(false, false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveDown, _, cx| e.line_step(true, false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &SelectUp, _, cx| e.line_step(false, true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &SelectDown, _, cx| e.line_step(true, true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveHome, _, cx| e.go(e.line_start(), false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveEnd, _, cx| e.go(e.line_end(), false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToStartOfLine, _, cx| e.go(e.line_start(), true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToEndOfLine, _, cx| e.go(e.line_end(), true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveToStart, _, cx| e.go(0, false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveToEnd, _, cx| e.go(e.text.chars.len(), false, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToStart, _, cx| e.go(0, true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToEnd, _, cx| e.go(e.text.chars.len(), true, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveToPreviousWord, _, cx| {
            e.go(e.text.word_start(e.caret.index), false, cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::MoveToNextWord, _, cx| {
            e.go(e.text.word_end(e.caret.index), false, cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToPreviousWordStart, _, cx| {
            e.go(e.text.word_start(e.caret.index), true, cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectToNextWordEnd, _, cx| {
            e.go(e.text.word_end(e.caret.index), true, cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::SelectAll, _, cx| e.select_all(cx)))
        .on_action(cx.listener(|e: &mut E, _: &actions::SelectAll, _, cx| e.select_all(cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::Escape, _, cx| {
            // In an empty box, there's nothing to select.
            let is_done = e.is_box_selected || e.text.chars.is_empty();
            if is_done { cx.emit(EditorEvent::Close) } else { e.select_box(cx) }
        }))
}

/// Deleting, the clipboard, undo and the look.
fn changing(d: Div, cx: &mut Context<TextEditor>) -> Div {
    type E = TextEditor;
    d.on_action(cx.listener(|e: &mut E, _: &input::Backspace, _, cx| e.delete(|e| e.text.before(e.caret.index), cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::Delete, _, cx| e.delete(|e| e.text.after(e.caret.index), cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::DeleteToPreviousWordStart, _, cx| {
            e.delete(|e| e.text.word_start(e.caret.index), cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::DeleteToNextWordEnd, _, cx| {
            e.delete(|e| e.text.word_end(e.caret.index), cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::DeleteToBeginningOfLine, _, cx| e.delete(E::line_start, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::DeleteToEndOfLine, _, cx| e.delete(|e| e.line_end().index, cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::Enter, _, cx| {
            if e.is_box_selected { e.select_all(cx) } else { e.put(e.selected(), "\n", Kind::Typing, cx) }
        }))
        // Tab isn't something a PDF can show, and it shouldn't jump out of the text either.
        .on_action(|_: &input::IndentInline, _, _| {})
        .on_action(|_: &input::OutdentInline, _, _| {})
        .on_action(|_: &input::ShowCharacterPalette, window, _| window.show_character_palette())
        .on_action(cx.listener(|e: &mut E, _: &input::Copy, _, cx| e.copy(cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::Cut, _, cx| {
            e.copy(cx);
            e.delete(|e| e.caret.index, cx);
        }))
        .on_action(cx.listener(|e: &mut E, _: &input::Paste, _, cx| e.paste(cx)))
        .on_action(cx.listener(|e: &mut E, _: &input::Undo, _, cx| e.project.update(cx, Project::undo)))
        .on_action(cx.listener(|e: &mut E, _: &input::Redo, _, cx| e.project.update(cx, Project::redo)))
        .on_action(cx.listener(|e: &mut E, _: &actions::Bold, _, cx| e.toggle_bold(cx)))
        .on_action(cx.listener(|e: &mut E, _: &actions::Italic, _, cx| e.toggle_italic(cx)))
        .on_action(cx.listener(|e: &mut E, _: &actions::Larger, _, cx| e.resize(larger, cx)))
        .on_action(cx.listener(|e: &mut E, _: &actions::Smaller, _, cx| e.resize(smaller, cx)))
}

/// The next size, one point up from what the bar shows.
pub fn larger(size: f64) -> f64 {
    (size * 10.).round() / 10. + 1.
}

pub fn smaller(size: f64) -> f64 {
    (size * 10.).round() / 10. - 1.
}
