//! Signing a page: the list of signatures, and the dialog for a new one.

use crate::{
    Workspace,
    dialogs::{self, ask},
    look::Look,
    shapes::{paint_line, to_hsla},
    signatures::{self, IN_LIST, Signature},
    workspace::say_refused,
};
use gpui::*;
use gpui_component::{
    Disableable, Icon, IconName, Sizable, WindowExt, button::*, dialog::DialogFooter, popover::Popover,
};
use pdf_core::{
    Picture,
    kurbo::{self, Affine},
    off_paper, smooth,
};
use std::{cell::Cell, path::Path, sync::Arc};

/// The paper in the dialog.
const PAPER: Pixels = px(180.);
const PEN: f64 = 2.5;
const INK: [u8; 3] = [0; 3];

/// Paper that's drawn on with the mouse.
struct Pad {
    strokes: Vec<Vec<[f32; 2]>>,
    is_drawing: bool,
    /// While the paper has the keyboard, Enter is for the dialog and not for one of its buttons.
    focus: FocusHandle,
}

impl Pad {
    fn draw_to(&mut self, at: Point<Pixels>, paper: Bounds<Pixels>, cx: &mut Context<Self>) {
        let at = at.clamp(&paper.origin, &paper.bottom_right()) - paper.origin;
        if let Some(stroke) = self.strokes.last_mut() {
            stroke.push([at.x.into(), at.y.into()]);
            cx.notify();
        }
    }

    fn paint(&self, paper: Bounds<Pixels>, window: &mut Window) {
        let line = |y: Pixels| {
            let (from, to) = (paper.origin + point(px(28.), y), paper.origin + point(paper.size.width - px(28.), y));
            Bounds::from_corners(from, to + point(px(0.), px(1.)))
        };
        window.paint_quad(fill(line(PAPER * 0.75), rgb(0xC9CCD2)));
        let to_window = Affine::translate((f32::from(paper.left()) as f64, f32::from(paper.top()) as f64));
        for stroke in &self.strokes {
            let points: Vec<_> = stroke.iter().map(|[x, y]| kurbo::Point::new(*x as f64, *y as f64)).collect();
            paint_line(&smooth(&points), to_window, PEN, to_hsla(INK), window);
        }
    }
}

impl Render for Pad {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let paint = move |paper: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, cx: &mut App| {
            window.set_cursor_style(CursorStyle::Crosshair, &hitbox);
            window.with_content_mask(Some(ContentMask { bounds: paper }), |window| this.read(cx).paint(paper, window));
            window.on_mouse_event({
                let this = this.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                        this.update(cx, |pad, cx| {
                            pad.strokes.push(vec![]);
                            pad.is_drawing = true;
                            pad.draw_to(event.position, paper, cx);
                        });
                    }
                }
            });
            window.on_mouse_event({
                let this = this.clone();
                move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && this.read(cx).is_drawing {
                        this.update(cx, |pad, cx| match event.pressed_button {
                            Some(MouseButton::Left) => pad.draw_to(event.position, paper, cx),
                            // It was released somewhere else.
                            _ => pad.is_drawing = false,
                        });
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase.capture() {
                    this.update(cx, |pad, _| pad.is_drawing = false);
                }
            });
        };
        let look = Look::of(cx);
        let hint = self.strokes.is_empty().then(|| {
            let text = div().text_size(px(14.)).text_color(rgb(0x6A6F78)).child("Draw your signature here");
            div().absolute().inset_0().flex().items_center().justify_center().child(text)
        });
        div()
            .track_focus(&self.focus)
            .relative()
            .h(PAPER)
            .w_full()
            .rounded(px(6.))
            .border_1()
            .border_color(look.line)
            .bg(white())
            .children(hint)
            .child(
                canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), paint)
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
    }
}

impl Workspace {
    /// The button for signing, with the list that it opens.
    pub(crate) fn sign_button(&self, button: Button, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        Popover::new("signatures")
            .trigger(button)
            .open(self.is_signing)
            .on_open_change({
                let this = this.clone();
                move |open, window, cx| this.update(cx, |w, cx| w.sign(*open, window, cx))
            })
            .content(move |_, window, cx| {
                // Below the button, with some room to the edge of the window.
                let room = window.viewport_size().height - px(120.);
                let list = this.update(cx, |w, cx| w.signatures(cx).into_any_element());
                div().id("signatures").max_h(room).overflow_y_scroll().child(list)
            })
    }

    /// Shows the signatures, or asks for one if there are none yet.
    pub(crate) fn sign(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_signing = show && !self.project.read(cx).document().pages.is_empty();
        if self.is_signing && signatures::all(cx).is_empty() {
            self.is_signing = false;
            self.new_signature(window, cx);
        }
        cx.notify();
    }

    fn signatures(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (look, known) = (Look::of(cx), signatures::all(cx).clone());
        let row = |(n, signature): (usize, Signature)| {
            let trash = Icon::default().path("icons/trash.svg");
            let delete = Button::new(("forget", n)).ghost().small().icon(trash).tooltip("Delete");
            let id = signature.id;
            let picture = div()
                .id(("signature", n))
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(look.line)
                .bg(white())
                .hover(|s| s.border_color(look.accent))
                .child(
                    div()
                        .w(px(IN_LIST.width))
                        .h(px(IN_LIST.height))
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(signature.preview.clone().map(|p| img(p).max_w_full().max_h_full())),
                )
                .on_click(cx.listener(move |w, _, window, cx| w.use_signature(&signature, window, cx)));
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(picture)
                .child(delete.on_click(cx.listener(move |w, _, window, cx| w.forget_signature(id, window, cx))))
        };
        let new = Button::new("new-signature").ghost().small().icon(IconName::Plus).label("New signature…");
        div().flex().flex_col().gap(px(6.)).children(known.into_iter().enumerate().map(row).collect::<Vec<_>>()).child(
            new.on_click(cx.listener(|w, _, window, cx| {
                w.is_signing = false;
                w.new_signature(window, cx);
            })),
        )
    }

    /// Puts a signature on the page that you're looking at.
    fn use_signature(&mut self, signature: &Signature, window: &mut Window, cx: &mut Context<Self>) {
        self.is_signing = false;
        self.view.update(cx, |view, cx| {
            if let Some(place) = view.place_in_sight(cx) {
                view.put(vec![(signature.item.clone(), signature.scale_on_page())], place, window, cx);
            }
        });
        cx.notify();
    }

    fn forget_signature(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let answers = [PromptButton::ok("Delete"), PromptButton::cancel("Cancel")];
            let detail = "PDFs that have it on a page keep it.";
            if ask(PromptLevel::Warning, "Delete this signature?", detail, &answers, cx).await == Some(0) {
                let _ = this.update(cx, |w, cx| {
                    signatures::forget(id, cx);
                    w.is_signing &= !signatures::all(cx).is_empty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn new_signature(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        let pad = cx.new(|cx| Pad { strokes: vec![], is_drawing: false, focus: cx.focus_handle() });
        let is_new = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if is_new.replace(false) {
                pad.read(cx).focus.clone().focus(window, cx);
            }
            let is_empty = pad.read(cx).strokes.is_empty();
            let done = {
                let (this, pad) = (this.clone(), pad.clone());
                move |window: &mut Window, cx: &mut App| {
                    let strokes = pad.update(cx, |pad, _| std::mem::take(&mut pad.strokes));
                    if let Some(signature) = signatures::keep_drawing(strokes, PEN, INK, cx) {
                        this.update(cx, |w, cx| w.use_signature(&signature, window, cx));
                    }
                }
            };
            let (confirm, this, pad_to_clear) = (done.clone(), this.clone(), pad.clone());
            let import = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                this.update(cx, |w, cx| w.import_signature(window, cx));
            };
            let clear = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                pad_to_clear.update(cx, |pad, cx| {
                    pad.strokes.clear();
                    cx.notify();
                });
            };
            let footer = DialogFooter::new()
                .child(Button::new("import").label("Import a picture…").on_click(import))
                .child(div().flex_1())
                .child(Button::new("clear").ghost().label("Clear").disabled(is_empty).on_click(clear))
                .child(Button::new("cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("use").primary().label("Use").disabled(is_empty).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    done(window, cx);
                }));
            let is_ready = !is_empty;
            let dialog = dialog.title("New signature").w(px(520.)).overlay_closable(false);
            dialog.child(pad.clone()).footer(footer).on_ok(move |_, window, cx| {
                if is_ready {
                    confirm(window, cx);
                }
                is_ready
            })
        });
    }

    /// Asks for a picture of a signature, and uses it without its paper.
    fn import_signature(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = dialogs::choose_files("Import", false, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = choosing.await.into_iter().next() else { return };
            let reading = cx.background_spawn({
                let path = path.clone();
                async move { read(&path) }
            });
            match reading.await {
                Ok((file, picture)) => {
                    let _ = this.update_in(cx, |w, window, cx| {
                        window.close_dialog(cx);
                        let signature = signatures::keep_picture(&file, picture, cx);
                        w.use_signature(&signature, window, cx);
                    });
                }
                Err(why) => say_refused(&[(path, why)], cx).await,
            }
        })
        .detach();
    }
}

/// A signature without its paper, as a file and ready to be used.
fn read(path: &Path) -> Result<(Vec<u8>, Arc<Picture>), String> {
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
    let ink = off_paper(&file).map_err(|e| e.to_string())?;
    let picture = Picture::read(&ink).map_err(|e| e.to_string())?;
    Ok((ink, Arc::new(picture)))
}
