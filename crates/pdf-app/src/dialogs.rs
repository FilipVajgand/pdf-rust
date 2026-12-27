//! Questions the app asks.

use futures::channel::oneshot;
use gpui::*;
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    input::{Input, InputState},
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

/// How the app asks where to save. That's the Mac's own dialog, unless something else is set here.
/// Tests do that.
pub struct AskWhere(pub Box<WhereToSave>);

/// Takes a folder and a suggested name.
type WhereToSave = dyn Fn(&Path, &str) -> Option<PathBuf>;

impl Global for AskWhere {}

/// How the app asks for files to open, in the same way.
pub struct AskWhich(pub Box<dyn Fn() -> Vec<PathBuf>>);

impl Global for AskWhich {}

/// Asks for one file or several. The button that confirms has this name.
pub fn choose_files(button: &'static str, several: bool, cx: &App) -> impl Future<Output = Vec<PathBuf>> + use<> {
    let answer = cx.try_global::<AskWhich>().map(|ask| ask.0());
    let options = PathPromptOptions { files: true, directories: false, multiple: several, prompt: Some(button.into()) };
    let asking = answer.is_none().then(|| cx.prompt_for_paths(options));
    async move {
        match asking {
            Some(panel) => panel.await.ok().and_then(Result::ok).flatten().unwrap_or_default(),
            None => answer.unwrap_or_default(),
        }
    }
}

/// Asks where to save, and suggests a name.
pub async fn save_where(folder: &Path, name: &str, cx: &mut AsyncWindowContext) -> Option<PathBuf> {
    let asking = cx
        .update(|_, cx| {
            if let Some(ask) = cx.try_global::<AskWhere>() {
                return Err(ask.0(folder, name));
            }
            Ok(cx.prompt_for_new_path(folder, Some(name)))
        })
        .ok()?;
    let mut path = match asking {
        Ok(panel) => panel.await.ok()?.ok()??,
        Err(answer) => answer?,
    };
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        path.as_mut_os_string().push(".pdf");
        // The dialog asked about replacing a file with the name as typed, not about this one.
        if path.exists() {
            let text = format!("“{}” already exists. Do you want to replace it?", file_name(&path));
            let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Replace")];
            if ask(PromptLevel::Warning, &text, "", &answers, cx).await != Some(1) {
                return None;
            }
        }
    }
    Some(path)
}

/// Shows a question and returns the number of the chosen answer.
pub async fn ask(
    level: PromptLevel,
    text: &str,
    detail: &str,
    answers: &[PromptButton],
    cx: &mut AsyncWindowContext,
) -> Option<usize> {
    let detail = (!detail.is_empty()).then_some(detail);
    cx.prompt(level, text, detail, answers).await.ok()
}

pub async fn tell(level: PromptLevel, text: &str, detail: &str, cx: &mut AsyncWindowContext) {
    ask(level, text, detail, &[PromptButton::ok("OK")], cx).await;
}

/// Asks for a file's password. `None` means the file is skipped.
pub async fn password(path: &Path, again: bool, cx: &mut AsyncWindowContext) -> Option<String> {
    let title = SharedString::from(format!("“{}” needs a password", file_name(path)));
    let (answer, answered) = oneshot::channel();
    let answer = Rc::new(Cell::new(Some(answer)));
    cx.update(|window, cx| {
        let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Password"));
        let is_new = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if is_new.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let send = {
                let (answer, input) = (answer.clone(), input.clone());
                move |given: bool, cx: &App| {
                    if let Some(answer) = answer.take() {
                        let _ = answer.send(given.then(|| input.read(cx).value().to_string()));
                    }
                }
            };
            let (open, confirm, close) = (send.clone(), send.clone(), send);
            let hint = if again { "That password doesn't fit. Try again." } else { "Enter it to open the file." };
            dialog
                .title(title.clone())
                .w(px(380.))
                .overlay_closable(false)
                .child(div().flex().flex_col().gap_2().child(hint).child(Input::new(&input).mask_toggle()))
                .footer(
                    DialogFooter::new()
                        .child(Button::new("skip").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("open").primary().label("Open").on_click(move |_, window, cx| {
                            open(true, cx);
                            window.close_dialog(cx);
                        })),
                )
                .on_ok(move |_, _, cx| {
                    confirm(true, cx);
                    true
                })
                .on_close(move |_, _, cx| close(false, cx))
        });
    })
    .ok()?;
    answered.await.ok().flatten()
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
