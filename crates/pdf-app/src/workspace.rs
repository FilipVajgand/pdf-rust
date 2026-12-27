//! One window: tools on top, the page list on the left, the pages in the middle.

use crate::{
    Notice, PageView, Project, SaveHow, Sidebar, Tool,
    actions::*,
    dialogs::{self, ask, file_name, tell},
    look::{Look, SIDEBAR, TOOLBAR},
    mac,
    save_how::{self, Start},
};
use futures::{FutureExt, future::Shared};
use gpui::*;
use gpui_component::{
    Disableable, Icon, IconName, Selectable, Sizable, TitleBar, WindowExt, button::*, notification::Notification,
};
use pdf_core::{
    Document, Item, OpenError, PageId, Picture, SaveOptions, Shrink, Source, kurbo::Point, to_bytes_with, write_file,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Where the document's name starts. The window's own buttons end at 79.
const LEFT: Pixels = px(91.);

pub struct Workspace {
    pub project: Entity<Project>,
    pub view: Entity<PageView>,
    pub sidebar: Entity<Sidebar>,
    focus: FocusHandle,
    /// Files are being opened.
    is_opening: bool,
    /// The question about unsaved changes is on screen.
    is_closing: bool,
    /// The list of signatures is on screen.
    pub(crate) is_signing: bool,
    /// The question how to save a copy, while it's on screen.
    pub asking_how: WeakEntity<SaveHow>,
    /// The save that's running, if any.
    saving: Option<Shared<Task<()>>>,
}

/// What to save.
#[derive(Clone, Copy, PartialEq)]
enum Saving {
    /// The same file as before, in the same way. A new one if there's none yet.
    Again,
    /// A new file with everything as it is.
    Copy,
    /// A new file with smaller pictures.
    Smaller,
    /// A new file with a password.
    Locked,
}

/// Screenshots of the Mac's sharp displays are as large on the page as on the screen.
const POINTS_PER_PIXEL: f64 = 0.5;

/// Every open window.
#[derive(Default)]
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Windows {}

/// Files you were told about, because they're locked or signed. You're told once.
#[derive(Default)]
struct Told(HashSet<PathBuf>);

impl Global for Told {}

impl Workspace {
    /// Opens these files as one document. Without files, the window waits for a drop.
    pub fn open(files: Vec<PathBuf>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let workspace = cx.new(|cx| {
            let project = cx.new(|_| Project::default());
            let view = cx.new(|cx| PageView::new(project.clone(), window, cx));
            cx.subscribe_in(&view, window, |_, view, notice: &Notice, window, cx| say(notice, view, window, cx))
                .detach();
            let this = cx.weak_entity();
            let sidebar = cx.new(|cx| Sidebar::new(project.clone(), this, cx));

            cx.observe_in(&project, window, |_, project, window, cx| {
                let document = project.read(cx);
                window.set_window_title(&document.name());
                window.set_window_edited(!document.is_saved());
                window.set_document_path(document.path());
                mac::set_unsaved(project.entity_id(), !document.is_saved());
                cx.notify();
            })
            .detach();
            cx.on_release(|w: &mut Self, _| mac::set_unsaved(w.project.entity_id(), false)).detach();
            // Pages and lists come and go. Shortcuts keep working when the one with the focus is gone.
            cx.on_focus_lost(window, |w: &mut Self, window, cx| window.focus(&w.focus, cx)).detach();
            Self {
                project,
                view,
                sidebar,
                focus: cx.focus_handle(),
                is_opening: false,
                is_closing: false,
                is_signing: false,
                asking_how: WeakEntity::new_invalid(),
                saving: None,
            }
        });
        let this = workspace.downgrade();
        cx.default_global::<Windows>().0.push((window.window_handle(), this.clone()));
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |w, cx| w.close_or_ask(window, cx)).unwrap_or(true)
        });
        workspace.update(cx, |w, cx| {
            window.focus(&w.focus, cx);
            w.add_files(&files, None, window, cx);
        });
        workspace
    }

    // Opening files

    /// Adds files' pages before position `at`, or at the end.
    pub fn add_files(&mut self, files: &[PathBuf], at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.add(files, at, None, window, cx);
    }

    /// Files were dropped on the pages. PDFs go to the end, and pictures to where they were dropped.
    fn dropped(&mut self, files: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let place = self.view.read(cx).place_at(window.mouse_position(), cx);
        self.add(files, None, place, window, cx);
    }

    fn add(
        &mut self,
        files: &[PathBuf],
        at: Option<usize>,
        for_pictures: Option<(PageId, Point)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() {
            return;
        }
        self.is_opening = true;
        let read = |path: PathBuf, password: Option<String>| async move { Source::open(&path, password.as_deref()) };
        let files: Vec<_> =
            files.iter().map(|path| (path.clone(), cx.background_spawn(read(path.clone(), None)))).collect();
        cx.spawn_in(window, async move |this, cx| {
            let count = files.len();
            let (mut opened, mut pictures, mut refused) = (vec![], vec![], vec![]);
            for (path, reading) in files {
                let mut result = reading.await;
                while let Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword)) = &result {
                    let again = matches!(e, OpenError::WrongPassword);
                    let Some(password) = dialogs::password(&path, again, cx).await else { break };
                    result = cx.background_spawn(read(path.clone(), Some(password))).await;
                }
                match result {
                    Ok(source) => opened.push(source),
                    // You closed the question, so there's nothing to add.
                    Err(OpenError::NeedsPassword | OpenError::WrongPassword) => {}
                    Err(OpenError::Picture) if for_pictures.is_some() => pictures.push(path),
                    Err(e) => refused.push((path, e.to_string())),
                }
            }
            allow_locked(&mut opened, count, cx).await;
            this.update(cx, |w, cx| {
                w.is_opening = false;
                w.project.update(cx, |p, cx| p.insert(at, &opened, cx));
                opened.iter().filter_map(|s| s.path.as_deref()).for_each(|path| cx.add_recent_document(path));
            })?;
            warn_about_signed(&opened, count, cx).await;
            if let Some(place) = for_pictures {
                put_pictures(&this, pictures, place, &mut refused, cx).await;
            }
            say_refused(&refused, cx).await;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Asks for files to add.
    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = dialogs::choose_files("Add", true, cx);
        cx.spawn_in(window, async move |this, cx| {
            let files = choosing.await;
            this.update_in(cx, |w, window, cx| w.add_files(&files, None, window, cx))
        })
        .detach_and_log_err(cx);
    }

    /// Asks for pictures and puts them on the page you're looking at.
    fn add_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.view.read(cx).place_in_sight(cx) else { return };
        let choosing = dialogs::choose_files("Add", true, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut refused = vec![];
            put_pictures(&this, choosing.await, place, &mut refused, cx).await;
            say_refused(&refused, cx).await;
        })
        .detach();
    }

    // Saving

    /// Saves the document. Asks for a place if there's none yet. The task says whether it was saved.
    fn save(&mut self, what: Saving, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        cx.spawn_in(window, async move |this, cx| {
            let known = this.update(cx, |w, cx| {
                let project = w.project.read(cx);
                let path = project.path().filter(|_| what == Saving::Again).map(Path::to_path_buf);
                let document = project.document().clone();
                let last = (project.how().clone(), project.new_password());
                (!document.pages.is_empty()).then_some((path, document, last))
            });
            let Ok(Some((path, document, (last, new_password)))) = known else { return false };
            let how = how_to_save(&this, what, path.is_some(), document, last, new_password, cx).await;
            let Some(how) = how else { return false };
            let path = match path {
                Some(path) => path,
                None => {
                    let suggested = this.update(cx, |w, cx| {
                        let project = w.project.read(cx);
                        (project.folder(), project.suggested_name(&how))
                    });
                    let Ok((folder, name)) = suggested else { return false };
                    match dialogs::save_where(&folder, &name, cx).await {
                        Some(path) => path,
                        None => return false,
                    }
                }
            };
            let Ok((document, at)) = this.update(cx, |w, cx| w.project.update(cx, |p, _| p.to_save())) else {
                return false;
            };
            let writing = write(document.clone(), how.clone(), path.clone(), cx);
            // Closing the window waits for this.
            let (done, wait) = futures::channel::oneshot::channel::<()>();
            let _ = this.update(cx, |w, cx| w.saving = Some(cx.background_spawn(async { _ = wait.await }).shared()));
            let is_saved = writing.await;
            if is_saved {
                let _ = this.update(cx, |w, cx| w.project.update(cx, |p, cx| p.saved(&document, at, path, how, cx)));
            }
            drop(done);
            is_saved
        })
    }

    /// Saves the selected pages as a file of their own.
    fn save_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        if project.selected().is_empty() {
            return;
        }
        let document = project.document().only(project.selected());
        let (folder, name) = (project.folder(), project.suggested_name_for_selected());
        cx.spawn_in(window, async move |this, cx| {
            let password = document.pages.iter().find_map(|page| page.source.password.clone());
            let last = SaveOptions::default();
            if let Some(how) = how_to_save(&this, Saving::Copy, false, document.clone(), last, password, cx).await
                && let Some(path) = dialogs::save_where(&folder, &name, cx).await
                && write(document, how, path.clone(), cx).await
            {
                // Nothing else in the window changes, so say it.
                let text = SharedString::from(format!("Saved “{}”", file_name(&path)));
                let _ = cx.update(|window, cx| window.push_notification(Notification::success(text), cx));
            }
        })
        .detach();
    }

    // Closing

    /// Whether the window can close right now. If not, it asks what to do with the changes.
    fn close_or_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.project.read(cx).is_saved() && self.saving.is_none() {
            return true;
        }
        let closing = self.may_close(window, cx);
        cx.spawn_in(window, async move |_, cx| {
            if closing.await {
                let _ = cx.update(|window, _| window.remove_window());
            }
        })
        .detach();
        false
    }

    /// Asks about unsaved changes. The task says whether the window may close.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if std::mem::replace(&mut self.is_closing, true) {
            return Task::ready(false);
        }
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(saving)) = this.update(cx, |w, _| w.saving.take()) {
                saving.await;
            }
            let unsaved = this.update(cx, |w, cx| {
                let project = w.project.read(cx);
                (!project.is_saved()).then(|| project.name())
            });
            let may_close = if let Ok(Some(name)) = unsaved {
                let text = format!("Save your changes to “{name}”?");
                let answers =
                    [PromptButton::ok("Save"), PromptButton::new("Don't save"), PromptButton::cancel("Cancel")];
                match ask(PromptLevel::Warning, &text, "", &answers, cx).await {
                    Some(0) => match this.update_in(cx, |w, window, cx| w.save(Saving::Again, window, cx)) {
                        Ok(saving) => saving.await,
                        Err(_) => false,
                    },
                    Some(1) => true,
                    _ => false,
                }
            } else {
                true
            };
            let _ = this.update(cx, |w, _| w.is_closing = false);
            may_close
        })
    }

    // What it looks like

    /// The tools, with their names if there's room.
    fn tools(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (now, has_room) = (self.view.read(cx).tool(), window.viewport_size().width >= px(1000.));
        let look = |id: &'static str, name: &'static str, icon: &str, is_on: bool, action: &dyn Action| {
            let icon = Icon::default().path(format!("icons/{icon}.svg"));
            let button = Button::new(id).ghost().small().icon(icon).selected(is_on);
            let button = button.tooltip_with_action(name, action, None);
            if has_room { button.label(name) } else { button.w(px(28.)) }
        };
        let button = |id, name, icon: &str, is_on, action: Box<dyn Action>| {
            let button = look(id, name, icon, is_on, &*action);
            button.on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        div()
            .flex()
            .flex_none()
            .gap_1()
            .child(button("edit-text", "Edit text", "text-cursor", now == Tool::EditText, Box::new(EditText)))
            .child(button("add-text", "Add text", "type", now == Tool::AddText, Box::new(AddText)))
            .child(button("image", "Image", "image", false, Box::new(AddImage)))
            .child(self.sign_button(look("sign", "Sign", "signature", self.is_signing, &Sign), cx))
            .child(button("highlight", "Highlight", "highlighter", now == Tool::Highlight, Box::new(Highlight)))
            .child(button("draw", "Draw", "pencil", now == Tool::Draw, Box::new(Draw)))
    }

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (look, project) = (Look::of(cx), self.project.read(cx));
        if project.document().pages.is_empty() {
            return TitleBar::new().h(TOOLBAR);
        }
        let is_saved = project.is_saved();
        let pages = match project.document().pages.len() {
            1 => "1 page".to_owned(),
            n => format!("{n} pages"),
        };
        let state = if is_saved { pages } else { format!("{pages} · Edited") };
        let line = |size, height| div().truncate().text_size(px(size)).line_height(px(height));
        // The tools start where the pages do, unless the name is longer.
        let name = div()
            .min_w(SIDEBAR - LEFT)
            .child(line(13., 17.).font_weight(FontWeight::SEMIBOLD).child(project.name()))
            .child(line(11., 14.).text_color(look.faint).child(state));
        let zoom = self.view.read(cx).zoom(cx);
        let zoom_button = |id: &'static str, icon: IconName, action: Box<dyn Action>| {
            let button = Button::new(id).ghost().small().icon(icon);
            button.on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        let fit =
            Button::new("fit").ghost().small().w(px(56.)).label(format!("{:.0}%", zoom * 100.)).tooltip("Fit width");
        let (label, is_off) = if project.path().is_some() { ("Save", is_saved) } else { ("Save as…", false) };
        let save = Button::new("save").primary().small().label(label).disabled(is_off);
        let save = save.on_click(|_, window, cx| window.dispatch_action(Box::new(Save), cx));
        let more = DropdownButton::new("save-more").primary().small().button(save).dropdown_menu(|menu, _, _| {
            menu.menu("Save as…", Box::new(SaveAs))
                .menu("Smaller file…", Box::new(SaveSmaller))
                .menu("With a password…", Box::new(SaveLocked))
        });
        TitleBar::new().h(TOOLBAR).pl(LEFT).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .pr_3()
                .child(name)
                .child(div().w_2().flex_none())
                .child(self.tools(window, cx))
                .child(div().flex_1())
                .child(zoom_button("zoom-out", IconName::Minus, Box::new(ZoomOut)))
                .child(fit.on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomToFit), cx)))
                .child(zoom_button("zoom-in", IconName::Plus, Box::new(ZoomIn)))
                .child(div().w_2())
                .child(more),
        )
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let look = Look::of(cx);
        if !self.project.read(cx).document().pages.is_empty() {
            let pages = div().flex_1().min_w_0().child(self.view.clone());
            return div().flex().child(self.sidebar.clone()).child(pages);
        }
        let choose = cx.listener(|w: &mut Self, _: &ClickEvent, window, cx| w.choose_files(window, cx));
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(look.desk)
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                let look = Look::of(cx);
                style.bg(look.desk.blend(look.accent.opacity(0.18)))
            })
            .child(div().text_size(px(22.)).text_color(look.text).child("Drop PDFs here"))
            .child(Button::new("choose").small().label("Choose files…").on_click(choose))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project = |f: fn(&mut Project, &mut Context<Project>)| {
            move |w: &mut Self, cx: &mut Context<Self>| w.project.update(cx, f)
        };
        let view = |f: fn(&mut PageView, &mut Context<PageView>)| {
            move |w: &mut Self, cx: &mut Context<Self>| w.view.update(cx, f)
        };
        let (undo, redo, select_all) = (project(Project::undo), project(Project::redo), project(Project::select_all));
        let (left, right) = (project(|p, cx| p.rotate(-1, cx)), project(|p, cx| p.rotate(1, cx)));
        let delete = project(Project::delete);
        let (zoom_in, zoom_out) = (view(|v, cx| v.zoom_step(true, cx)), view(|v, cx| v.zoom_step(false, cx)));
        let (fit, let_go) = (view(PageView::zoom_to_fit), view(PageView::let_go));
        let pick = |w: &mut Self, tool, window: &mut Window, cx: &mut Context<Self>| {
            w.view.update(cx, |v, cx| v.pick(tool, window, cx));
        };
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_color(Look::of(cx).text)
            .on_action(cx.listener(|w, _: &AddPdf, window, cx| w.choose_files(window, cx)))
            .on_action(cx.listener(|w, _: &Save, window, cx| w.save(Saving::Again, window, cx).detach()))
            .on_action(cx.listener(|w, _: &SaveAs, window, cx| w.save(Saving::Copy, window, cx).detach()))
            .on_action(cx.listener(|w, _: &SaveSmaller, window, cx| w.save(Saving::Smaller, window, cx).detach()))
            .on_action(cx.listener(|w, _: &SaveLocked, window, cx| w.save(Saving::Locked, window, cx).detach()))
            .on_action(cx.listener(|w, _: &SaveSelectedPages, window, cx| w.save_selected(window, cx)))
            .on_action(cx.listener(|w, _: &CloseWindow, window, cx| {
                if w.close_or_ask(window, cx) {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(move |w, _: &Undo, _, cx| undo(w, cx)))
            .on_action(cx.listener(move |w, _: &Redo, _, cx| redo(w, cx)))
            .on_action(cx.listener(move |w, _: &SelectAll, _, cx| select_all(w, cx)))
            .on_action(cx.listener(move |w, _: &RotateLeft, _, cx| left(w, cx)))
            .on_action(cx.listener(move |w, _: &RotateRight, _, cx| right(w, cx)))
            .on_action(cx.listener(move |w, _: &DeletePages, _, cx| delete(w, cx)))
            .on_action(cx.listener(move |w, _: &ZoomIn, _, cx| zoom_in(w, cx)))
            .on_action(cx.listener(move |w, _: &ZoomOut, _, cx| zoom_out(w, cx)))
            .on_action(cx.listener(move |w, _: &ZoomToFit, _, cx| fit(w, cx)))
            .on_action(cx.listener(move |w, _: &EditText, window, cx| pick(w, Tool::EditText, window, cx)))
            .on_action(cx.listener(move |w, _: &AddText, window, cx| pick(w, Tool::AddText, window, cx)))
            .on_action(cx.listener(move |w, _: &Highlight, window, cx| pick(w, Tool::Highlight, window, cx)))
            .on_action(cx.listener(move |w, _: &Draw, window, cx| pick(w, Tool::Draw, window, cx)))
            .on_action(cx.listener(|w, _: &AddImage, window, cx| w.add_image(window, cx)))
            .on_action(cx.listener(|w, _: &Sign, window, cx| w.sign(true, window, cx)))
            .on_action(cx.listener(move |w, _: &LetGo, _, cx| let_go(w, cx)))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_drag_move(|e: &DragMoveEvent<ExternalPaths>, window, cx| {
                // After a key press nothing below the pointer counts until the mouse moves, and dragging a file
                // over the window isn't seen as that.
                if window.last_input_was_keyboard() {
                    let moved = e.event.clone().to_platform_input();
                    window.defer(cx, |window, cx| {
                        window.dispatch_event(moved, cx);
                    });
                }
            })
            .on_drop(cx.listener(|w, files: &ExternalPaths, window, cx| w.dropped(files.paths(), window, cx)))
            .child(self.toolbar(window, cx))
            .child(self.body(cx).flex_1().min_h_0())
    }
}

// Things that concern all windows

/// Opens each file in a window of its own. A window that's still empty is used first.
pub fn open_files(files: &[PathBuf], cx: &mut App) {
    for file in files {
        let windows = std::mem::take(&mut cx.default_global::<Windows>().0);
        let windows: Vec<_> = windows.into_iter().filter(|(_, w)| w.upgrade().is_some()).collect();
        cx.set_global(Windows(windows.clone()));
        let empty = windows.into_iter().find_map(|(window, workspace)| {
            let workspace = workspace.upgrade()?;
            let w = workspace.read(cx);
            (!w.is_opening && w.project.read(cx).is_new()).then_some((window, workspace))
        });
        let Some((window, workspace)) = empty else {
            crate::open_window(vec![file.clone()], cx);
            continue;
        };
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            workspace.update(cx, |w, cx| w.add_files(std::slice::from_ref(file), None, window, cx));
        });
    }
}

/// Asks which files to open.
pub fn choose_and_open(cx: &mut App) {
    let choosing = dialogs::choose_files("Open", true, cx);
    cx.spawn(async move |cx| {
        let files = choosing.await;
        cx.update(|cx| open_files(&files, cx));
    })
    .detach();
}

/// Ends the app, after asking about unsaved changes in every window.
pub fn quit(cx: &mut App) {
    let windows = cx.default_global::<Windows>().0.clone();
    cx.spawn(async move |cx| {
        for (window, workspace) in windows {
            let asking = window.update(cx, |_, window, cx| {
                let workspace = workspace.upgrade()?;
                let is_saved = workspace.read(cx).project.read(cx).is_saved();
                if !is_saved {
                    window.activate_window();
                }
                Some(workspace.update(cx, |w, cx| w.may_close(window, cx)))
            });
            if let Ok(Some(asking)) = asking
                && !asking.await
            {
                return;
            }
        }
        mac::forget_unsaved();
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Tells you something about the text you're editing, below the pages.
fn say(notice: &Notice, view: &Entity<PageView>, window: &mut Window, cx: &mut App) {
    let note = Notification::info(notice.text.clone()).placement(Anchor::BottomRight);
    let Some((page, at)) = notice.add_text_at else { return window.push_notification(note, cx) };
    let view = view.downgrade();
    let add = move |_: &mut Notification, _: &mut Window, cx: &mut Context<Notification>| {
        let view = view.clone();
        Button::new("add-text").small().label("Add text").on_click(cx.listener(move |note, _, window, cx| {
            note.dismiss(window, cx);
            let _ = view.update(cx, |view, cx| view.add_text(page, at, None, window, cx));
        }))
    };
    window.push_notification(note.action(add).autohide(true), cx);
}

// Notices about files

/// "this PDF", or which ones when there are more.
fn which(some: &[&Arc<Source>], of: usize) -> String {
    match some {
        [_] if of == 1 => "this PDF".into(),
        [a] => format!("“{}”", a.name),
        [a, b] => format!("“{}” and “{}”", a.name, b.name),
        _ => format!("{} of these PDFs", some.len()),
    }
}

/// Asks whether you may change files whose author locked them, and leaves them out if not.
async fn allow_locked(files: &mut Vec<Arc<Source>>, count: usize, cx: &mut AsyncWindowContext) {
    let Ok(told) = cx.update(|_, cx| cx.default_global::<Told>().0.clone()) else { return };
    let is_new = |s: &&Arc<Source>| s.restricted && !s.path.as_ref().is_some_and(|p| told.contains(p));
    let locked: Vec<_> = files.iter().filter(is_new).collect();
    if locked.is_empty() {
        return;
    }
    let text = format!("The author marked {} as not to be changed.", which(&locked, count));
    let answers = [PromptButton::ok("Continue"), PromptButton::cancel("Cancel")];
    if ask(PromptLevel::Info, &text, "Continue only if you have the right to.", &answers, cx).await == Some(0) {
        let paths: Vec<_> = locked.iter().filter_map(|s| s.path.clone()).collect();
        let _ = cx.update(|_, cx| cx.default_global::<Told>().0.extend(paths));
    } else {
        files.retain(|s| !is_new(&s));
    }
}

async fn warn_about_signed(files: &[Arc<Source>], count: usize, cx: &mut AsyncWindowContext) {
    let signed: Vec<_> = files.iter().filter(|s| s.signed).collect();
    let (text, detail) = match &signed[..] {
        [] => return,
        [_] if count == 1 => ("This PDF has a digital signature.".into(), "Saving changes will break it."),
        [one] => (format!("“{}” has a digital signature.", one.name), "Saving changes will break it."),
        some => (format!("{} have a digital signature.", which(some, count)), "Saving changes will break them."),
    };
    tell(PromptLevel::Info, &text, detail, cx).await;
}

/// Reads pictures in the background and puts them on a page. The ones that can't be read are added to `refused`.
async fn put_pictures(
    this: &WeakEntity<Workspace>,
    files: Vec<PathBuf>,
    place: (PageId, Point),
    refused: &mut Vec<(PathBuf, String)>,
    cx: &mut AsyncWindowContext,
) {
    let read = |path: PathBuf| {
        let file = std::fs::read(path).map_err(|e| e.to_string())?;
        Picture::read(&file).map(Arc::new).map_err(|e| e.to_string())
    };
    let reading: Vec<_> =
        files.into_iter().map(|path| (path.clone(), cx.background_spawn(async move { read(path) }))).collect();
    let mut items = vec![];
    for (path, reading) in reading {
        match reading.await {
            Ok(picture) => items.push((Item::picture(&picture), POINTS_PER_PIXEL)),
            Err(why) => refused.push((path, why)),
        }
    }
    let _ = this.update_in(cx, |w, window, cx| w.view.update(cx, |view, cx| view.put(items, place, window, cx)));
}

/// Says which files couldn't be opened, and why.
pub async fn say_refused(files: &[(PathBuf, String)], cx: &mut AsyncWindowContext) {
    let (title, detail) = match files {
        [] => return,
        [(path, why)] => (format!("“{}” couldn't be opened.", file_name(path)), why.clone()),
        _ => {
            let lines: Vec<_> = files.iter().map(|(path, why)| format!("{}: {why}", file_name(path))).collect();
            (format!("{} files couldn't be opened.", files.len()), lines.join("\n"))
        }
    };
    tell(PromptLevel::Warning, &title, &detail, cx).await;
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

/// Writes a file in the background. Says so if that fails.
fn write(document: Document, how: SaveOptions, path: PathBuf, cx: &mut AsyncWindowContext) -> Task<bool> {
    let writing = cx.background_spawn({
        let path = path.clone();
        async move { write_file(&path, &to_bytes_with(&document, &how)?) }
    });
    cx.spawn(async move |cx| match writing.await {
        Ok(()) => {
            let _ = cx.update(|_, cx| cx.add_recent_document(&path));
            true
        }
        Err(e) => {
            let title = format!("“{}” couldn't be saved.", file_name(&path));
            tell(PromptLevel::Warning, &title, &e.to_string(), cx).await;
            false
        }
    })
}
