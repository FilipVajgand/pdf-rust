//! Adding text: the tool for it, and where a new box goes.

use super::{PageView, Spot};
use crate::{
    actions::AddTextHere,
    editor::ROOM,
    kept::{self, TextLook},
    shapes::to_kurbo,
};
use gpui::*;
use pdf_core::{
    Color, FontUse, PageFonts, PageId, Style, TextBox, installed,
    kurbo::{self, Affine, Rect},
    layout,
};

/// What the mouse does on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Edits the text that's there.
    #[default]
    EditText,
    AddText,
    /// Marks the words that it's dragged over.
    Highlight,
    /// Draws lines by hand.
    Draw,
}

impl Tool {
    /// It stays in your hand until you put it away.
    pub(super) fn is_pen(self) -> bool {
        matches!(self, Tool::Highlight | Tool::Draw)
    }
}

/// A new box while it's dragged out. Its corners are in points from the page's top left.
pub(super) struct Stretch {
    page: PageId,
    from: kurbo::Point,
    to: kurbo::Point,
}

impl PageView {
    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// Picks a tool. The same one again puts it away.
    pub fn pick(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.use_typed(cx);
        let is_new = tool != self.tool && !self.project.read(cx).document().pages.is_empty();
        self.put_tool_away(cx);
        if is_new && tool != Tool::EditText {
            self.finish(window, cx);
            window.focus(&self.focus, cx);
            self.tool = tool;
        }
    }

    pub(super) fn put_tool_away(&mut self, cx: &mut Context<Self>) {
        (self.tool, self.stretch, self.stroke) = (Tool::EditText, None, None);
        cx.notify();
    }

    // Dragging out a new box

    /// A press with the tool. A new box starts here.
    pub(super) fn start_box(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if let Some(spot) = self.spot_at(at, cx) {
            let at = self.within(&spot, at, cx);
            self.stretch = Some(Stretch { page: spot.page.id, from: at, to: at });
            cx.notify();
        }
    }

    /// A position in the window as one on the page, or the closest one that is.
    pub(super) fn within(&self, spot: &Spot, at: Point<Pixels>, cx: &App) -> kurbo::Point {
        let at = self.view_to_window(spot, cx).inverse() * to_kurbo(at);
        let (width, height) = spot.page.size();
        kurbo::Point::new(at.x.clamp(0., width), at.y.clamp(0., height))
    }

    pub(super) fn stretch_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(page) = self.stretch.as_ref().map(|s| s.page) else { return };
        let to = self.spot(page, cx).map(|spot| self.within(&spot, at, cx));
        self.stretch = self.stretch.take().zip(to).map(|(stretch, to)| Stretch { to, ..stretch });
        cx.notify();
    }

    /// The mouse was released, so the new box is as wide as it was dragged. After a click, it widens with
    /// its text.
    pub(super) fn finish_stretch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Stretch { page, from, to }) = self.stretch.take() else { return };
        self.put_tool_away(cx);
        let Some(to_page) = self.project.read(cx).page(page).map(|page| page.to_view().inverse()) else { return };
        // The outline is where you dragged. There's some room between it and the text.
        let zoom = self.zoom(cx) as f64;
        let area = Rect::from_points(from, to).inflate(-ROOM.0 / zoom, -ROOM.1 / zoom);
        let has_room = area.width() >= kept::new_text(cx).size;
        let (at, width) = if has_room { (area.origin(), Some(area.width())) } else { (from, None) };
        self.add_text(page, to_page * at, width, window, cx);
    }

    /// The outline of the new box that's being dragged out, and the way to the window.
    pub(super) fn stretched(&self, cx: &App) -> Option<(Rect, Affine)> {
        let stretch = self.stretch.as_ref()?;
        let spot = self.spot(stretch.page, cx)?;
        Some((Rect::from_points(stretch.from, stretch.to), self.view_to_window(&spot, cx)))
    }

    // The new box

    /// Puts a new text box on a page. The caret is where `at` is, or if there's a width, the top left corner.
    pub fn add_text(
        &mut self,
        page: PageId,
        at: kurbo::Point,
        width: Option<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.project.read(cx).page(page).cloned() else { return };
        let fonts = PageFonts::new(&page.source, page.index);
        // Upright for whoever looks at the page, also when it's turned.
        let [a, b, c, d, ..] = page.to_view().inverse().as_coeffs();
        let frame = Affine::translate(at.to_vec2()) * Affine::new([a, b, c, d, 0., 0.]);
        let Some(mut text) = new_box(frame, width, &kept::new_text(cx), &fonts) else { return };
        let (arranged, caret) = (layout(&text, &fonts), 0.into());
        let caret = arranged.caret(&text, caret);
        let held = if width.is_some() { arranged.bounds.union(caret).origin() } else { caret.center() };
        text.frame *= Affine::translate(-held.to_vec2());
        self.finish(window, cx);
        self.edit(&page, None, text, window, cx);
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, _| e.reveal = true);
        }
    }

    /// "Add text" in the menu that a right click opened.
    pub(super) fn add_text_here(&mut self, _: &AddTextHere, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, at)) = self.asked_at.take() {
            self.add_text(page, at, None, window, cx);
        }
    }
}

/// An empty box that looks like this.
fn new_box(frame: Affine, width: Option<f64>, look: &TextLook, fonts: &PageFonts) -> Option<TextBox> {
    let on_mac = |family: &str| installed().in_family(family, look.bold, look.italic);
    let known = on_mac(&look.family);
    let font = known.or_else(|| on_mac("Arial")).or_else(|| on_mac("Helvetica"))?;
    let style = Style {
        font: FontUse::Installed(font),
        size: look.size,
        stretch: 1.,
        slant: 0.,
        rise: 0.,
        spacing: 0.,
        color: Color::Rgb(look.color),
        copies: vec![],
        marks: vec![],
    };
    let mut text = TextBox::new(frame, style, width);
    if known.is_none() {
        // It could be one that only this PDF has.
        fonts.set_family(&mut text, 0..0, &look.family);
    }
    Some(text)
}
