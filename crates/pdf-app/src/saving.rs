//! Saving, and closing windows without losing anything.
//!
//! A window writes its files one after another, so that the last version ends up on the disk. Questions come before
//! that, and only one at a time.

use crate::{
    Workspace,
    dialogs::{self, ask, file_name, tell},
    mac,
    project::Place,
    save_how::{self, Start},
    workspace::open_windows,
};
use futures::{FutureExt, channel::oneshot, future::Shared};
use gpui::*;
use gpui_component::{WindowExt, notification::Notification};
use pdf_core::{Document, Found, SaveError, SaveOptions, Shrink, Stamp, to_bytes_with, write_file};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Drives that take longer than this are slow enough to say that something is being saved.
const PATIENCE: Duration = Duration::from_millis(300);

/// What to save.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Saving {
    /// The same file as before, in the same way. A new one if there's none yet.
    Again,
    /// A new file with everything as it is.
    Copy,
    /// A new file with smaller pictures.
    Smaller,
    /// A new file with a password.
    Locked,
}

/// The files that a window is writing.
pub(crate) struct Writes {
    /// How many there are, including those that wait for their turn.
    count: usize,
    /// Ends with the last of them.
    last: Shared<oneshot::Receiver<()>>,
    pub is_slow: bool,
    _clock: Option<Task<()>>,
}

impl Default for Writes {
    fn default() -> Self {
        // It has ended already, because nobody holds the other end.
        let (_, last) = oneshot::channel();
        Self { count: 0, last: last.shared(), is_slow: false, _clock: None }
    }
}

/// How writing the document went.
enum Outcome {
    Saved,
    /// Something else changed the file since it was saved here, so it's still as it was.
    Changed(PathBuf),
    Failed(PathBuf, SaveError),
    /// There's no document any more, or no file that it belongs to.
    Nothing,
}

impl Workspace {
    /// Saves the document. Asks for a place if there's none yet. The task says whether it's saved.
    pub(crate) fn save(&mut self, what: Saving, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        self.use_typed(cx);
        let project = self.project.read(cx);
        if self.is_asking || project.document().pages.is_empty() {
            return Task::ready(false);
        }
        let must_ask = what != Saving::Again || project.place().is_none() || project.new_password().is_some();
        self.is_asking = must_ask;
        cx.spawn_in(window, async move |this, cx| {
            // Without an answer, everything is like the last time.
            let (mut path, mut how) = (None, None);
            if must_ask {
                let answer = where_and_how(&this, what, cx).await;
                let _ = this.update(cx, |w, _| w.is_asking = false);
                let Some(answer) = answer else { return false };
                (path, how) = (answer.0, Some(answer.1));
            }
            let mut may_replace = false;
            loop {
                let (path, how) = (path.clone(), how.clone());
                let writing = async |cx: &mut AsyncWindowContext| put(&this, path, how, may_replace, cx).await;
                match in_turn(&this, writing, cx).await {
                    Outcome::Saved => return true,
                    Outcome::Nothing => return false,
                    Outcome::Failed(path, why) => {
                        say_failed(&path, &why, cx).await;
                        return false;
                    }
                    Outcome::Changed(path) => {
                        let text = format!("“{}” has changed since you saved it here.", file_name(&path));
                        let detail = "If you replace it, those changes are lost.";
                        let answers = [
                            PromptButton::ok("Save as…"),
                            PromptButton::new("Replace"),
                            PromptButton::cancel("Cancel"),
                        ];
                        let _ = this.update(cx, |w, _| w.is_asking = true);
                        let answer = ask(PromptLevel::Warning, &text, detail, &answers, cx).await;
                        let _ = this.update(cx, |w, _| w.is_asking = false);
                        match answer {
                            Some(0) => {
                                let copying = this.update_in(cx, |w, window, cx| w.save(Saving::Copy, window, cx));
                                return if let Ok(copying) = copying { copying.await } else { false };
                            }
                            Some(1) => may_replace = true,
                            _ => return false,
                        }
                    }
                }
            }
        })
    }

    /// Saves the selected pages as a file of their own.
    pub(crate) fn save_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        if self.is_asking || project.selected().is_empty() {
            return;
        }
        let document = project.document().only(project.selected());
        let (folder, name) = (project.folder(), project.suggested_name_for_selected());
        self.is_asking = true;
        cx.spawn_in(window, async move |this, cx| {
            let password = document.pages.iter().find_map(|page| page.source.password.clone());
            let last = SaveOptions::default();
            let how = how_to_save(&this, Saving::Copy, false, document.clone(), last, password, cx).await;
            let path = if how.is_some() { dialogs::save_where(&folder, &name, cx).await } else { None };
            let _ = this.update(cx, |w, _| w.is_asking = false);
            let (Some(how), Some(path)) = (how, path) else { return };
            match in_turn(&this, async |cx| write(document, how, &path, cx).await, cx).await {
                // Nothing else in the window changes, so say it.
                Ok(_) => {
                    let text = SharedString::from(format!("Saved “{}”", file_name(&path)));
                    let _ = cx.update(|window, cx| window.push_notification(Notification::success(text), cx));
                }
                Err(why) => say_failed(&path, &why, cx).await,
            }
        })
        .detach();
    }

    // Closing

    /// What's typed into the bar already is part of the document, also when you haven't pressed Enter yet.
    fn use_typed(&self, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| view.use_typed(cx));
    }

    /// Whether nothing would be lost if this window were gone.
    pub(crate) fn is_done(&self, cx: &App) -> bool {
        self.writes.count == 0 && self.project.read(cx).is_saved()
    }

    /// Whether the window can close right now. If not, it closes later, unless you'd rather keep it.
    pub(crate) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.use_typed(cx);
        let is_done = self.is_done(cx);
        if !is_done {
            self.close(window, cx).detach();
        }
        is_done
    }

    /// Closes the window as soon as nothing gets lost, and asks about unsaved changes. The task says whether it did.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if std::mem::replace(&mut self.is_closing, true) {
            return Task::ready(false);
        }
        cx.spawn_in(window, async move |this, cx| {
            let is_closed = close(&this, cx).await;
            let _ = this.update(cx, |w, _| w.is_closing = false);
            is_closed
        })
    }

    // One after another

    fn start_writing(&mut self, end: oneshot::Receiver<()>, cx: &mut Context<Self>) -> Shared<oneshot::Receiver<()>> {
        self.writes.count += 1;
        if self.writes.count == 1 {
            self.writes._clock = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |w, cx| {
                    w.writes.is_slow = true;
                    cx.notify();
                });
            }));
        }
        mac::set_unsaved(self.project.entity_id(), true);
        std::mem::replace(&mut self.writes.last, end.shared())
    }

    fn stop_writing(&mut self, cx: &mut Context<Self>) {
        self.writes.count -= 1;
        if self.writes.count == 0 {
            (self.writes.is_slow, self.writes._clock) = (false, None);
        }
        mac::set_unsaved(self.project.entity_id(), !self.is_done(cx));
        cx.notify();
    }
}

/// Writes something once everything before it is written.
async fn in_turn<T>(
    this: &WeakEntity<Workspace>,
    write: impl AsyncFnOnce(&mut AsyncWindowContext) -> T,
    cx: &mut AsyncWindowContext,
) -> T {
    let (_until_here, end) = oneshot::channel();
    if let Ok(before) = this.update(cx, |w, cx| w.start_writing(end, cx)) {
        let _ = before.await;
    }
    let result = write(cx).await;
    let _ = this.update(cx, |w, cx| w.stop_writing(cx));
    result
}

/// Writes the document as it is now. Without a path, it goes where it was the last time.
async fn put(
    this: &WeakEntity<Workspace>,
    path: Option<PathBuf>,
    how: Option<SaveOptions>,
    may_replace: bool,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    let last = this.read_with(cx, |w, cx| {
        let project = w.project.read(cx);
        (project.place().cloned(), project.is_saved())
    });
    let (path, how) = match (path, last) {
        (Some(path), Ok(_)) => (path, how.unwrap_or_default()),
        (None, Ok((Some(last), is_saved))) => {
            let look = |last: Place| async move { last.stamp.check(&last.path) };
            let found = cx.background_spawn(look(last.clone())).await;
            if is_saved && found != Found::Gone {
                return Outcome::Saved;
            }
            if found == Found::Changed && !may_replace {
                return Outcome::Changed(last.path);
            }
            (last.path, how.unwrap_or(last.how))
        }
        _ => return Outcome::Nothing,
    };
    let Ok((document, at)) = this.update(cx, |w, cx| w.project.update(cx, |p, _| p.to_save())) else {
        return Outcome::Nothing;
    };
    match write(document.clone(), how.clone(), &path, cx).await {
        Ok(stamp) => {
            let place = Place { path, how, stamp };
            let _ = this.update(cx, |w, cx| w.project.update(cx, |p, cx| p.saved(&document, at, place, cx)));
            Outcome::Saved
        }
        Err(why) => Outcome::Failed(path, why),
    }
}

/// Writes a file in the background.
async fn write(
    document: Document,
    how: SaveOptions,
    path: &Path,
    cx: &mut AsyncWindowContext,
) -> Result<Stamp, SaveError> {
    let to = path.to_owned();
    let stamp = cx.background_spawn(async move { write_file(&to, &to_bytes_with(&document, &how)?) }).await?;
    let _ = cx.update(|_, cx| cx.add_recent_document(path));
    Ok(stamp)
}

async fn say_failed(path: &Path, why: &SaveError, cx: &mut AsyncWindowContext) {
    let title = format!("“{}” couldn't be saved.", file_name(path));
    tell(PromptLevel::Warning, &title, &why.to_string(), cx).await;
}

/// Asks how to save the document and where. There's no path if it's the same as the last time.
async fn where_and_how(
    this: &WeakEntity<Workspace>,
    what: Saving,
    cx: &mut AsyncWindowContext,
) -> Option<(Option<PathBuf>, SaveOptions)> {
    let last = this.read_with(cx, |w, cx| {
        let project = w.project.read(cx);
        let last = project.place().map(|place| place.how.clone());
        (project.document().clone(), last, project.new_password())
    });
    let (document, last, new_password) = last.ok()?;
    let is_known = what == Saving::Again && last.is_some();
    let how = how_to_save(this, what, is_known, document, last.unwrap_or_default(), new_password, cx).await?;
    if is_known {
        return Some((None, how));
    }
    let suggested = this.read_with(cx, |w, cx| {
        let project = w.project.read(cx);
        (project.folder(), project.suggested_name(&how))
    });
    let (folder, name) = suggested.ok()?;
    Some((Some(dialogs::save_where(&folder, &name, cx).await?), how))
}

/// How to save a document: like the last time, unless there's something to ask. `None` if you'd rather not.
async fn how_to_save(
    this: &WeakEntity<Workspace>,
    what: Saving,
    is_known: bool,
    document: Document,
    last: SaveOptions,
    new_password: Option<String>,
    cx: &mut AsyncWindowContext,
) -> Option<SaveOptions> {
    let had_password = document.pages.iter().find_map(|page| page.source.password.clone());
    let password = last.password.clone().or(new_password.clone());
    let must_ask = match what {
        Saving::Again if is_known => new_password.is_some(),
        Saving::Again | Saving::Copy => had_password.is_some() || password.is_some(),
        Saving::Smaller | Saving::Locked => true,
    };
    let shrink = match what {
        Saving::Copy => Shrink::None,
        Saving::Smaller if last.shrink == Shrink::None => Shrink::Medium,
        _ => last.shrink,
    };
    if !must_ask {
        return Some(SaveOptions { shrink, password });
    }
    let start = Start {
        shrink,
        is_locked: password.is_some() || what == Saving::Locked,
        password: password.or(had_password),
        is_typing: what == Saving::Locked,
        button: if is_known { "Save" } else { "Save as…" },
    };
    save_how::ask(this, document, start, cx).await
}

/// Closes a window, see [`Workspace::close`].
async fn close(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> bool {
    enum Next {
        Wait(Shared<oneshot::Receiver<()>>),
        Ask(String),
        Closed,
    }
    loop {
        // It looks and closes in one step, so that nothing can change in between.
        let next = this.update_in(cx, |w, window, cx| {
            if w.is_done(cx) {
                window.remove_window();
                return Next::Closed;
            }
            match w.writes.count {
                0 => Next::Ask(w.project.read(cx).name()),
                _ => Next::Wait(w.writes.last.clone()),
            }
        });
        match next {
            Ok(Next::Wait(writes)) => _ = writes.await,
            Ok(Next::Ask(name)) => {
                let text = format!("Save your changes to “{name}”?");
                let answers =
                    [PromptButton::ok("Save"), PromptButton::new("Don't save"), PromptButton::cancel("Cancel")];
                match ask(PromptLevel::Warning, &text, "", &answers, cx).await {
                    Some(0) => {
                        let saving = this.update_in(cx, |w, window, cx| w.save(Saving::Again, window, cx));
                        if let Ok(saving) = saving
                            && !saving.await
                        {
                            return false;
                        }
                    }
                    Some(1) => {
                        let _ = cx.update(|window, _| window.remove_window());
                        return true;
                    }
                    _ => return false,
                }
            }
            Ok(Next::Closed) | Err(_) => return true,
        }
    }
}

/// Ends the app. Windows that aren't done close first, one after another, so that they can ask.
pub fn quit(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            // The app ends in the same step in which it sees that all windows are done.
            let closing = cx.update(|cx| {
                let closing = open_windows(cx).into_iter().find_map(|(window, workspace)| {
                    let close = |w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                        w.use_typed(cx);
                        (!w.is_done(cx)).then(|| {
                            window.activate_window();
                            w.close(window, cx)
                        })
                    };
                    window.update(cx, |_, window, cx| workspace.update(cx, |w, cx| close(w, window, cx))).ok()?
                });
                if closing.is_none() {
                    mac::forget_unsaved();
                    cx.quit();
                }
                closing
            });
            let Some(closing) = closing else { return };
            if !closing.await {
                return;
            }
        }
    })
    .detach();
}
