//! How to save a copy: the dialog with the size of every choice, and with the password.

use crate::{Workspace, look::Look};
use futures::channel::oneshot;
use gpui::*;
use gpui_base::actions::Confirm;
use gpui_component::{
    Disableable, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    dialog::DialogFooter,
    input::{Input, InputEvent, InputState},
    radio::{Radio, RadioGroup},
};
use pdf_core::{Document, SaveOptions, Shrink, is_password, sizes};
use std::{cell::Cell, rc::Rc};

/// The choices, from the largest file to the smallest.
const LEVELS: [(Shrink, &str, &str); 4] = [
    (Shrink::None, "Original quality", "Pictures stay exactly as they are"),
    (Shrink::Light, "Light", "Pictures look the same, also when printed"),
    (Shrink::Medium, "Medium", "Pictures are sharp on a screen"),
    (Shrink::Strong, "Strong", "Pictures get blurry when you zoom in"),
];

/// What the dialog starts with.
pub(crate) struct Start {
    pub shrink: Shrink,
    /// The file gets a password.
    pub is_locked: bool,
    /// The one it had, or the one from the last time.
    pub password: Option<String>,
    /// You came to type one.
    pub is_typing: bool,
    /// Says what happens next.
    pub button: &'static str,
}

pub struct SaveHow {
    shrink: Shrink,
    is_locked: bool,
    /// Some of the pages needed a password.
    was_locked: bool,
    /// The password, twice.
    typed: [Entity<InputState>; 2],
    /// It's still the one from the start.
    is_old: bool,
    /// For the list of levels as a whole, so that the arrow keys work as soon as the dialog is there.
    list: FocusHandle,
    /// How large the file would be with each choice, without and with a password, as soon as that's known.
    sizes: [Option<[usize; 2]>; LEVELS.len()],
    _measuring: Task<()>,
    _typing: [Subscription; 2],
}

/// Why there's no password yet.
enum NotYet {
    Typing,
    Different,
    Impossible,
}

impl SaveHow {
    fn new(document: Document, start: &Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let typed = ["Password", "The same again"].map(|hint| {
            let password = start.password.clone().unwrap_or_default();
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(hint).default_value(password))
        });
        let typing = [0, 1].map(|n| {
            cx.subscribe_in(&typed[n], window, move |how: &mut Self, _, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                // The old one below its dots would only be in the way of a new one.
                if std::mem::take(&mut how.is_old) && n == 0 {
                    how.typed[1].update(cx, |again, cx| again.set_value("", window, cx));
                }
                cx.notify();
            })
        });
        let was_locked = document.pages.iter().any(|page| page.source.password.is_some());
        let measuring = cx.spawn(async move |this, cx| {
            for (n, (shrink, ..)) in LEVELS.into_iter().enumerate() {
                let document = document.clone();
                let size = cx.background_spawn(async move { sizes(&document, shrink).ok() }).await;
                let _ = this.update(cx, |how, cx| {
                    how.sizes[n] = size;
                    cx.notify();
                });
            }
        });
        Self {
            shrink: start.shrink,
            is_locked: start.is_locked,
            was_locked,
            typed,
            is_old: true,
            list: cx.focus_handle(),
            sizes: Default::default(),
            _measuring: measuring,
            _typing: typing,
        }
    }

    fn type_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.typed[0].update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn password(&self, cx: &App) -> Result<Option<String>, NotYet> {
        if !self.is_locked {
            return Ok(None);
        }
        let [password, again] = self.typed.each_ref().map(|input| input.read(cx).value());
        match password.strip_prefix(&*again) {
            None => Err(NotYet::Different),
            Some("") if is_password(&password) => Ok(Some(password.into())),
            Some("") if !password.is_empty() => Err(NotYet::Impossible),
            Some(_) => Err(NotYet::Typing),
        }
    }

    /// What you chose, unless something is missing.
    pub fn chosen(&self, cx: &App) -> Option<SaveOptions> {
        Some(SaveOptions { shrink: self.shrink, password: self.password(cx).ok()? })
    }

    /// How large the file gets with each choice.
    pub fn sizes(&self) -> [Option<usize>; LEVELS.len()] {
        self.sizes.map(|size| Some(size?[self.is_locked as usize]))
    }

    /// Whether none of the choices would help much.
    pub fn is_small_already(&self) -> bool {
        let [Some(now), .., Some(smallest)] = self.sizes() else { return false };
        smallest * 20 > now * 19
    }

    fn levels(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = |((_, name, what), size): ((Shrink, &'static str, &'static str), Option<usize>)| {
            let what = div().text_size(px(12.)).text_color(look.faint).child(what);
            let size = size.map_or("…".into(), in_words);
            Radio::new(name)
                .accessibility_label(name)
                .child(div().flex().items_center().gap_3().child(div().flex_1().child(name).child(what)).child(size))
        };
        let chosen = LEVELS.iter().position(|level| level.0 == self.shrink);
        let step = cx.listener(move |how: &mut Self, event: &KeyDownEvent, _, cx| {
            let by = match &*event.keystroke.key {
                "up" => LEVELS.len() - 1,
                "down" => 1,
                _ => return,
            };
            how.shrink = LEVELS[(chosen.unwrap_or(0) + by) % LEVELS.len()].0;
            cx.notify();
        });
        let choose = cx.listener(|how: &mut Self, n: &usize, _, cx| {
            how.shrink = LEVELS[*n].0;
            cx.notify();
        });
        let list = RadioGroup::vertical("levels").selected_index(chosen).on_change(choose);
        let list = list.children(LEVELS.into_iter().zip(self.sizes()).map(row));
        div().track_focus(&self.list).on_key_down(step).child(list)
    }

    fn lock(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let switch = Checkbox::new("lock")
            .label(if self.was_locked { "Keep the password" } else { "Ask for a password" })
            .checked(self.is_locked)
            .on_change(cx.listener(|how: &mut Self, is_locked, window, cx| {
                how.is_locked = *is_locked;
                if *is_locked {
                    how.type_password(window, cx);
                }
                cx.notify();
            }));
        let (color, text) = match self.password(cx) {
            Err(NotYet::Different) => (look.warning_text, "The two aren't the same."),
            Err(NotYet::Impossible) => (look.warning_text, "PDF files can't have this password. Try a shorter one."),
            _ => (look.faint, "Nobody can open the file without it, not even you."),
        };
        let field = |input| div().flex_1().child(Input::new(input).mask_toggle());
        let fields = div().flex().gap_2().children(self.typed.each_ref().map(field));
        let fields = [fields, div().text_size(px(12.)).text_color(color).child(text)];
        div().flex().flex_col().gap_2().child(switch).children(fields.into_iter().filter(|_| self.is_locked))
    }
}

impl Render for SaveHow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let hint = (self.shrink != Shrink::None && self.is_small_already()).then(|| {
            let text = "This file hardly gets smaller. Only pictures can shrink.";
            div().text_size(px(12.)).text_color(look.faint).child(text)
        });
        // Otherwise Enter would only choose what has the focus.
        let enter = |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            if event.keystroke.key == "enter" {
                cx.stop_propagation();
                window.dispatch_action(Box::new(Confirm { secondary: false }), cx);
            }
        };
        div()
            .capture_key_down(enter)
            .flex()
            .flex_col()
            .gap_3()
            .pt_1()
            .child(self.levels(&look, cx))
            .children(hint)
            .child(div().h_px().bg(look.line))
            .child(self.lock(&look, cx))
    }
}

/// A file's size, counted like the Mac does it.
fn in_words(bytes: usize) -> String {
    match bytes {
        0..999_500 => format!("{} KB", ((bytes + 500) / 1000).max(1)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// Asks how to save a document. `None` means that you'd rather not.
pub(crate) async fn ask(
    workspace: &WeakEntity<Workspace>,
    document: Document,
    start: Start,
    cx: &mut AsyncWindowContext,
) -> Option<SaveOptions> {
    let (answer, answered) = oneshot::channel();
    let answer = Rc::new(Cell::new(Some(answer)));
    let show = |w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
        // One is enough.
        if w.asking_how.upgrade().is_some() {
            return;
        }
        let how = cx.new(|cx| SaveHow::new(document, &start, window, cx));
        w.asking_how = how.downgrade();
        let is_new = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if is_new.replace(false) {
                how.update(cx, |how, cx| {
                    if start.is_typing { how.type_password(window, cx) } else { how.list.focus(window, cx) }
                });
            }
            let is_ready = how.read(cx).chosen(cx).is_some();
            let send = {
                let (answer, how) = (answer.clone(), how.clone());
                move |cx: &App| {
                    let chosen = how.read(cx).chosen(cx);
                    let Some((chosen, answer)) = chosen.and_then(|chosen| Some((chosen, answer.take()?))) else {
                        return false;
                    };
                    answer.send(chosen).is_ok()
                }
            };
            let confirm = send.clone();
            let cancel = Button::new("cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx));
            let save = Button::new("save-now").primary().label(start.button).disabled(!is_ready);
            let save = save.on_click(move |_, window, cx| {
                if send(cx) {
                    window.close_dialog(cx);
                }
            });
            dialog
                .title("Save options")
                .w(px(440.))
                .overlay_closable(false)
                .child(how.clone())
                .footer(DialogFooter::new().child(cancel).child(save))
                .on_ok(move |_, _, cx| confirm(cx))
        });
    };
    workspace.update_in(cx, show).ok()?;
    // Closing the dialog in any other way drops the question.
    answered.await.ok()
}

#[cfg(test)]
mod tests {
    use super::in_words;

    #[test]
    fn sizes_in_words() {
        let words = [1, 999, 1499, 1500, 391_000, 999_499, 999_500, 2_063_000, 16_707_000].map(in_words);
        assert_eq!(words, ["1 KB", "1 KB", "1 KB", "2 KB", "391 KB", "999 KB", "1.0 MB", "2.1 MB", "16.7 MB"]);
    }
}
