//! How to save a copy: the dialog with the size of every choice.

use crate::{Workspace, look::Look, workspace::Saving};
use gpui::*;
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    radio::{Radio, RadioGroup},
};
use pdf_core::{Document, SaveOptions, Shrink, to_bytes_with};
use std::cell::Cell;

/// The choices, from the largest file to the smallest.
const LEVELS: [(Shrink, &str, &str); 4] = [
    (Shrink::None, "Original quality", "Pictures stay exactly as they are"),
    (Shrink::Light, "Light", "Pictures look the same, also when printed"),
    (Shrink::Medium, "Medium", "Pictures are sharp on a screen"),
    (Shrink::Strong, "Strong", "Pictures get blurry when you zoom in"),
];

pub struct SaveHow {
    chosen: SaveOptions,
    /// How large the file would be with each choice, in bytes, as soon as that's known.
    sizes: [Option<usize>; LEVELS.len()],
    /// The list has the keyboard as a whole. A single radio button would keep Enter for itself.
    focus: FocusHandle,
    _measuring: Task<()>,
}

impl SaveHow {
    fn new(document: Document, chosen: SaveOptions, cx: &mut Context<Self>) -> Self {
        let measuring = cx.spawn(async move |this, cx| {
            for (n, (shrink, ..)) in LEVELS.into_iter().enumerate() {
                let document = document.clone();
                let measure =
                    async move { to_bytes_with(&document, &SaveOptions { shrink }).ok().map(|file| file.len()) };
                let size = cx.background_spawn(measure).await;
                let _ = this.update(cx, |how, cx| {
                    how.sizes[n] = size;
                    cx.notify();
                });
            }
        });
        Self { chosen, sizes: Default::default(), focus: cx.focus_handle().tab_stop(true), _measuring: measuring }
    }

    /// The number of the chosen level.
    fn level(&self) -> usize {
        LEVELS.iter().position(|level| level.0 == self.chosen.shrink).unwrap_or(0)
    }

    fn choose(&mut self, level: usize, cx: &mut Context<Self>) {
        if let Some((shrink, ..)) = LEVELS.get(level) {
            self.chosen.shrink = *shrink;
            cx.notify();
        }
    }

    pub fn chosen(&self) -> &SaveOptions {
        &self.chosen
    }

    pub fn sizes(&self) -> [Option<usize>; LEVELS.len()] {
        self.sizes
    }

    /// Whether none of the choices would help much.
    pub fn is_small_already(&self) -> bool {
        let [Some(now), .., Some(smallest)] = self.sizes else { return false };
        smallest * 20 > now * 19
    }
}

impl Render for SaveHow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let row = |((_, name, what), size): ((Shrink, &'static str, &'static str), Option<usize>)| {
            let what = div().text_size(px(12.)).text_color(look.faint).child(what);
            let size = size.map_or("…".into(), in_words);
            Radio::new(name)
                .accessibility_label(name)
                .tab_stop(false)
                .child(div().flex().items_center().gap_3().child(div().flex_1().child(name).child(what)).child(size))
        };
        let levels = RadioGroup::vertical("levels")
            .selected_index(Some(self.level()))
            .on_change(cx.listener(|how: &mut Self, n: &usize, _, cx| how.choose(*n, cx)))
            .children(LEVELS.into_iter().zip(self.sizes).map(row));
        let hint = self.is_small_already().then(|| {
            let text = "This file hardly gets smaller. Only pictures can shrink.";
            div().text_size(px(12.)).text_color(look.faint).child(text)
        });
        let step = cx.listener(|how: &mut Self, event: &KeyDownEvent, _, cx| match &*event.keystroke.key {
            "up" => how.choose(how.level().saturating_sub(1), cx),
            "down" => how.choose(how.level() + 1, cx),
            _ => {}
        });
        let levels = div().track_focus(&self.focus).on_key_down(step).child(levels);
        div().flex().flex_col().gap_3().pt_1().child(levels).children(hint)
    }
}

/// A file's size, counted like the Mac does it.
fn in_words(bytes: usize) -> String {
    match bytes {
        0..999_500 => format!("{} KB", ((bytes + 500) / 1000).max(1)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

impl Workspace {
    /// Asks how to save a copy, and then where.
    pub(crate) fn save_smaller(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        if self.asking_how.upgrade().is_some() || project.document().pages.is_empty() {
            return;
        }
        let (document, mut chosen) = (project.document().clone(), project.how().clone());
        if chosen.shrink == Shrink::None {
            chosen.shrink = Shrink::Medium;
        }
        let how = cx.new(|cx| SaveHow::new(document, chosen, cx));
        self.asking_how = how.downgrade();
        let (this, is_new) = (cx.entity(), Cell::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if is_new.replace(false) {
                how.read(cx).focus.clone().focus(window, cx);
            }
            let save = {
                let (this, how) = (this.clone(), how.clone());
                move |window: &mut Window, cx: &mut App| {
                    let how = how.read(cx).chosen.clone();
                    this.update(cx, |w, cx| w.save(Saving::As(how), window, cx).detach());
                }
            };
            let confirm = save.clone();
            dialog
                .title("Smaller file")
                .w(px(440.))
                .overlay_closable(false)
                .child(how.clone())
                .footer(
                    DialogFooter::new()
                        .child(Button::new("cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("save-as").primary().label("Save as…").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            save(window, cx);
                        })),
                )
                .on_ok(move |_, window, cx| {
                    confirm(window, cx);
                    true
                })
        });
    }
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
