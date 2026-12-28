//! One window: tools on top, the page list on the left, the pages in the middle.

use crate::{
    Notice, PageView, Project, SaveHow, Sidebar, Tool,
    actions::*,
    dialogs::{self, ask, file_name, tell},
    look::{Look, SIDEBAR, TOOLBAR},
    mac,
    saving::{Saving, Writes},
};
use gpui::*;
use gpui_component::{
    Disableable, Icon, IconName, Selectable, Sizable, TitleBar, WindowExt, button::*, notification::Notification,
};
use pdf_core::{Item, OpenError, PageId, Picture, Source, kurbo::Point};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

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
    pub(crate) is_closing: bool,
    /// The list of signatures is on screen.
    pub(crate) is_signing: bool,
    /// A question about saving is on screen, such as where to.
    pub(crate) is_asking: bool,
    /// The one how to save a copy.
    pub asking_how: WeakEntity<SaveHow>,
    pub(crate) writes: Writes,
}

/// Screenshots of the Mac's sharp displays are as large on the page as on the screen.
const POINTS_PER_PIXEL: f64 = 0.5;

/// Every open window.
#[derive(Default)]
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Windows {}

/// Files you were told about, because they're locked or signed. You're told each of these once.
#[derive(Default)]
struct Told {
    locked: HashSet<PathBuf>,
    signed: HashSet<PathBuf>,
}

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

            cx.observe_in(&project, window, |w: &mut Self, project, window, cx| {
                let document = project.read(cx);
                window.set_window_title(&document.name());
                window.set_window_edited(!document.is_saved());
                window.set_document_path(document.path());
                mac::set_unsaved(project.entity_id(), !w.is_done(cx));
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
                is_asking: false,
                asking_how: WeakEntity::new_invalid(),
                writes: Writes::default(),
            }
        });
        let this = workspace.downgrade();
        cx.default_global::<Windows>().0.push((window.window_handle(), this.clone()));
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |w, cx| w.may_close(window, cx)).unwrap_or(true)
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

    // What it looks like

    /// How many pages there are, and whether they're saved.
    pub fn state(&self, cx: &App) -> String {
        let project = self.project.read(cx);
        let pages = match project.document().pages.len() {
            1 => "1 page".to_owned(),
            n => format!("{n} pages"),
        };
        match project.is_saved() {
            _ if self.writes.is_slow => format!("{pages} · Saving…"),
            true => pages,
            false => format!("{pages} · Edited"),
        }
    }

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

        let line = |size, height| div().truncate().text_size(px(size)).line_height(px(height));
        // The tools start where the pages do, unless the name is longer.
        let name = div()
            .min_w(SIDEBAR - LEFT)
            .child(line(13., 17.).font_weight(FontWeight::SEMIBOLD).child(project.name()))
            .child(line(11., 14.).text_color(look.faint).child(self.state(cx)));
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
            // It doesn't take the keyboard. A click on the title doesn't mean that you want to stop typing.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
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
                if w.may_close(window, cx) {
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

/// The windows that are open, in the order in which they were opened.
pub(crate) fn open_windows(cx: &mut App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    let windows = &mut cx.default_global::<Windows>().0;
    windows.retain(|(_, workspace)| workspace.upgrade().is_some());
    windows.iter().filter_map(|(window, workspace)| Some((*window, workspace.upgrade()?))).collect()
}

/// Opens each file in a window of its own. A window that's still empty is used first.
pub fn open_files(files: &[PathBuf], cx: &mut App) {
    for file in files {
        // Another window would show it without the changes that you've made in the first.
        let known = open_windows(cx).into_iter().find(|(_, w)| w.read(cx).project.read(cx).is_from(file));
        if let Some((window, _)) = known {
            let _ = window.update(cx, |_, window, _| window.activate_window());
            continue;
        }
        let empty = open_windows(cx).into_iter().find(|(_, workspace)| {
            let w = workspace.read(cx);
            !w.is_opening && w.project.read(cx).is_new()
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

/// Tells you something about the text you're editing, below the pages.
fn say(notice: &Notice, view: &Entity<PageView>, window: &mut Window, cx: &mut App) {
    // The same notice again takes the place of the first.
    let text = &notice.text;
    let note = Notification::info(text.clone()).id1::<Notice>(text.clone()).placement(Anchor::BottomRight);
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
    let Ok(told) = cx.update(|_, cx| cx.default_global::<Told>().locked.clone()) else { return };
    let is_new = |s: &&Arc<Source>| s.restricted && !s.path.as_ref().is_some_and(|p| told.contains(p));
    let locked: Vec<_> = files.iter().filter(is_new).collect();
    if locked.is_empty() {
        return;
    }
    let text = format!("The author marked {} as not to be changed.", which(&locked, count));
    let answers = [PromptButton::ok("Continue"), PromptButton::cancel("Cancel")];
    if ask(PromptLevel::Info, &text, "Continue only if you have the right to.", &answers, cx).await == Some(0) {
        let paths: Vec<_> = locked.iter().filter_map(|s| s.path.clone()).collect();
        let _ = cx.update(|_, cx| cx.default_global::<Told>().locked.extend(paths));
    } else {
        files.retain(|s| !is_new(&s));
    }
}

async fn warn_about_signed(files: &[Arc<Source>], count: usize, cx: &mut AsyncWindowContext) {
    let Ok(signed) = cx.update(|_, cx| {
        let told = &mut cx.default_global::<Told>().signed;
        let mut is_new = |s: &&Arc<Source>| s.path.as_ref().is_none_or(|path| told.insert(path.clone()));
        files.iter().filter(|s| s.signed && is_new(s)).collect::<Vec<_>>()
    }) else {
        return;
    };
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
