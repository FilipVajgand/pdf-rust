//! The bar above the pages for the highlighter and the pen, and for what was drawn with them.

use super::{PageView, Tool};
use crate::{
    format_bar::{bar, swatch},
    kept::{self, Pens},
    look::Look,
};
use gpui::*;
use gpui_component::{Selectable, Sizable, button::*};
use pdf_core::{Edit, Item, What};

const MARKERS: [[u8; 3]; 5] = [[255, 235, 59], [170, 240, 140], [150, 215, 255], [255, 175, 210], [255, 205, 120]];
const INKS: [[u8; 3]; 6] =
    [[0xD9, 0x2D, 0x20], [0x16, 0x68, 0xDC], [0, 0, 0], [0x2B, 0x93, 0x48], [0xF2, 0xA9, 0], [0x67, 0x41, 0xD9]];
/// How thick the pen can be, in points.
const WIDTHS: [f64; 4] = [1., 2., 4., 8.];

/// What the bar shows right now.
struct Shown {
    colors: &'static [[u8; 3]],
    color: [u8; 3],
    width: Option<f64>,
}

impl PageView {
    /// The drawing or marker that's picked up.
    fn held_stroke(&self) -> Option<&Item> {
        self.held().filter(|item| !matches!(item.what, What::Picture(_)))
    }

    fn shown_pen(&self, cx: &App) -> Option<Shown> {
        if let Some(item) = self.held_stroke() {
            let width = item.line_width();
            let colors: &[_] = if width.is_some() { &INKS } else { &MARKERS };
            return Some(Shown { colors, color: item.color()?, width });
        }
        let pens = kept::pens(cx);
        match self.tool {
            Tool::Highlight => Some(Shown { colors: &MARKERS, color: pens.marker, width: None }),
            Tool::Draw => Some(Shown { colors: &INKS, color: pens.ink, width: Some(pens.width) }),
            _ => None,
        }
    }

    pub(super) fn has_pen_bar(&self, cx: &App) -> bool {
        self.shown_pen(cx).is_some()
    }

    /// Changes what's picked up, or if nothing is, what the tool draws from now on.
    fn change_pen(
        &mut self,
        item: impl Fn(&Item) -> Item,
        pen: impl Fn(&mut Pens),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press on a button takes the keyboard away.
        window.focus(&self.focus, cx);
        cx.notify();
        if let Some(new) = self.held_stroke().map(item) {
            self.change_held(new, cx);
        } else {
            let mut pens = kept::pens(cx);
            pen(&mut pens);
            // Which of the two was changed can be seen from the tool.
            kept::keep_pens(pens, cx);
        }
    }

    pub(super) fn pen_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let shown = self.shown_pen(cx)?;
        let (look, is_ink) = (Look::of(cx), shown.width.is_some());
        let color = |(n, &color): (usize, &[u8; 3])| {
            let choose = move |view: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
                let pen = |pens: &mut Pens| if is_ink { pens.ink = color } else { pens.marker = color };
                view.change_pen(|item| item.with_color(color), pen, window, cx);
            };
            swatch(("pen-color", n), color, shown.color == color, cx).on_click(cx.listener(choose))
        };
        let colors: Vec<_> = shown.colors.iter().enumerate().map(color).collect();
        let width = |(n, width): (usize, f64)| {
            let line = div().w(px(16.)).h(px(width as f32)).rounded(px(width as f32 / 2.)).bg(look.text);
            let is_chosen = shown.width.is_some_and(|now| (now - width).abs() < 0.05);
            let button = Button::new(("pen-width", n)).ghost().small().w(px(28.)).child(line).selected(is_chosen);
            button.on_click(cx.listener(move |view, _, window, cx| {
                view.change_pen(|item| item.with_line_width(width), |pens| pens.width = width, window, cx);
            }))
        };
        let widths = WIDTHS.into_iter().enumerate().filter(|_| is_ink).map(width).collect::<Vec<_>>();
        Some(bar(cx).children(colors).child(div().flex().gap(px(4.)).ml(px(8.)).children(widths)))
    }

    /// Changes how what's picked up looks. Each time is a step of its own.
    fn change_held(&mut self, new: Item, cx: &mut Context<Self>) {
        let Some((page, slot)) = self.held_place().filter(|_| self.held() != Some(&new)) else { return };
        self.project.update(cx, |p, cx| {
            let step = p.new_step();
            p.set_edit(page, Some(slot), Some(Edit::Item(new)), step, cx)
        });
    }
}
