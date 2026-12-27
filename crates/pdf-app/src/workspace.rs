//! One window: tools on top, the page list on the left, the pages in the middle.

use crate::{
    PageView, Project, Sidebar,
    look::{Look, TOOLBAR},
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::{IconName, Sizable, TitleBar, button::*};
use pdf_core::{OpenError, Source};
use std::path::{Path, PathBuf};

pub struct Workspace {
    pub project: Entity<Project>,
    pub view: Entity<PageView>,
    pub sidebar: Entity<Sidebar>,
    focus: FocusHandle,
}

impl Workspace {
    /// Opens these files as one document. Without files, the window waits for a drop.
    pub fn open(files: Vec<PathBuf>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let workspace = cx.new(|cx| {
            let project = cx.new(|_| Project::default());
            cx.observe(&project, |_, _, cx| cx.notify()).detach();
            let this = cx.weak_entity();
            Self {
                view: cx.new(|cx| PageView::new(project.clone(), cx)),
                sidebar: cx.new(|cx| Sidebar::new(project.clone(), this, cx)),
                focus: cx.focus_handle(),
                project,
            }
        });
        workspace.update(cx, |w, cx| {
            window.focus(&w.focus, cx);
            w.add_files(&files, None, window, cx);
        });
        workspace
    }

    /// Adds files' pages before position `at`, or at the end.
    pub fn add_files(&mut self, files: &[PathBuf], mut at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let reading: Vec<_> = files
            .iter()
            .cloned()
            .map(|path| (path.clone(), cx.background_spawn(async move { Source::open(&path, None) })))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let mut refused = vec![];
            for (path, source) in reading {
                match source.await {
                    Ok(source) => {
                        this.update(cx, |w, cx| w.project.update(cx, |p, cx| p.insert(at, &source, cx)))?;
                        at = at.map(|at| at + source.page_ids.len());
                    }
                    Err(e) => refused.push((path, e)),
                }
            }
            if !refused.is_empty() {
                this.update_in(cx, |_, window, cx| refuse(&refused, window, cx))?;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    /// Asks for files to add.
    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add".into()) };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(files))) = chosen.await {
                this.update_in(cx, |w, window, cx| w.add_files(&files, None, window, cx))?;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let zoom = self.view.read(cx).zoom(cx);
        let view = self.view.clone();
        let zoom_button = |id: &'static str, icon: IconName, larger: bool| {
            let view = view.clone();
            Button::new(id).ghost().small().icon(icon).on_click(move |_, _, cx| view.update(cx, |v, cx| v.zoom_step(larger, cx)))
        };
        TitleBar::new().h(TOOLBAR).child(div().flex_1()).when(!self.project.read(cx).document().pages.is_empty(), |bar| {
            bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pr_3()
                    .child(zoom_button("zoom-out", IconName::Minus, false))
                    .child(
                        Button::new("zoom-fit").ghost().small().w(px(56.)).label(format!("{:.0}%", zoom * 100.)).on_click({
                            let view = self.view.clone();
                            move |_, _, cx| view.update(cx, |v, cx| v.zoom_to_fit(cx))
                        }),
                    )
                    .child(zoom_button("zoom-in", IconName::Plus, true)),
            )
        })
    }
}

/// Says which files couldn't be opened, and why.
fn refuse(files: &[(PathBuf, OpenError)], window: &mut Window, cx: &mut App) {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let title = match files {
        [(path, _)] => format!("“{}” couldn't be opened.", name(path)),
        _ => format!("{} files couldn't be opened.", files.len()),
    };
    let detail: Vec<String> = match files {
        [(_, why)] => vec![why.to_string()],
        _ => files.iter().map(|(path, why)| format!("{}: {why}", name(path))).collect(),
    };
    drop(window.prompt(PromptLevel::Warning, &title, Some(&detail.join("\n")), &["OK"], cx));
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let is_empty = self.project.read(cx).document().pages.is_empty();
        let body = if is_empty {
            let choose = cx.listener(|w: &mut Self, _: &ClickEvent, window, cx| w.choose_files(window, cx));
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(look.desk)
                .child(div().text_size(px(22.)).text_color(look.text).child("Drop PDFs here"))
                .child(Button::new("choose").small().label("Choose files…").on_click(choose))
        } else {
            div().flex().child(self.sidebar.clone()).child(div().flex_1().min_w_0().child(self.view.clone()))
        };
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_color(look.text)
            .on_drop(cx.listener(|w, files: &ExternalPaths, window, cx| w.add_files(files.paths(), None, window, cx)))
            .child(self.toolbar(cx))
            .child(body.flex_1().min_h_0())
    }
}
