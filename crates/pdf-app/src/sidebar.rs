//! The list of pages on the left.

use crate::{
    Project, Workspace,
    look::{Look, SIDEBAR},
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::{IconName, Sizable, button::*};
use pdf_core::PageId;
use std::{collections::HashMap, sync::Arc};

/// The largest a thumbnail gets.
const THUMBNAIL: (f32, f32) = (112., 148.);

pub struct Sidebar {
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    thumbnails: HashMap<PageId, Bounds<Pixels>>,
    /// Where files or pages being dragged would go.
    drop_at: Option<usize>,
    scroll: ScrollHandle,
}

impl Sidebar {
    pub fn new(project: Entity<Project>, workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        cx.observe(&project, |_, _, cx| cx.notify()).detach();
        Self { project, workspace, thumbnails: HashMap::new(), drop_at: None, scroll: ScrollHandle::new() }
    }

    /// Where a page's thumbnail is in the window.
    pub fn thumbnail_bounds(&self, page: PageId) -> Option<Bounds<Pixels>> {
        self.thumbnails.get(&page).copied()
    }

    /// The position in the document that a drop at `at` means.
    fn place(&self, at: Point<Pixels>, cx: &App) -> usize {
        let pages = &self.project.read(cx).document().pages;
        pages.iter().filter(|p| self.thumbnails.get(&p.id).is_some_and(|b| b.center().y < at.y)).count()
    }

    fn drag_over(&mut self, at: Point<Pixels>, list: Bounds<Pixels>, cx: &mut Context<Self>) {
        let place = list.contains(&at).then(|| self.place(at, cx));
        if self.drop_at != place {
            self.drop_at = place;
            cx.notify();
        }
    }

    fn thumbnail(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (look, project) = (Look::of(cx), self.project.read(cx));
        let page = project.document().pages[index].clone();
        let id = page.id;
        let selected = project.selected().contains(&id);
        let (w, h) = page.size();
        let zoom = (THUMBNAIL.0 / w as f32).min(THUMBNAIL.1 / h as f32);
        let (this, project, density) = (cx.entity(), self.project.clone(), window.scale_factor());
        let picture = canvas(
            move |bounds, window, cx| {
                this.update(cx, |s, _| s.thumbnails.insert(id, bounds));
                let on_screen = window.content_mask().bounds.intersects(&bounds);
                on_screen.then(|| project.update(cx, |p, cx| p.rasters.thumbnail(&page, zoom * density, cx)))
            },
            move |bounds, picture, window, _| {
                window.paint_quad(fill(bounds, white()));
                for piece in picture.into_iter().flat_map(|p| p.pieces) {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), piece.image, 0, false);
                }
            },
        );
        div()
            .id(("page", index))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .p(px(3.))
                    .rounded(px(5.))
                    .border_2()
                    .border_color(if selected { look.accent } else { transparent_black() })
                    .child(div().shadow_sm().child(picture.w(px(w as f32 * zoom)).h(px(h as f32 * zoom)))),
            )
            .child(
                div()
                    .px_2()
                    .rounded(px(8.))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(if selected { white() } else { look.faint })
                    .when(selected, |d| d.bg(look.accent))
                    .child(format!("{}", index + 1)),
            )
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let pages = self.project.read(cx).document().pages.clone();
        self.thumbnails.retain(|id, _| pages.iter().any(|p| p.id == *id));
        let mut list = div()
            .id("pages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_2()
            .py_3();
        for (i, page) in pages.iter().enumerate() {
            let starts_file = i == 0 || !Arc::ptr_eq(&pages[i - 1].source, &page.source);
            if starts_file {
                let name = page.source.name.clone();
                list = list.child(
                    div().flex_none().px_4().when(i > 0, |d| d.pt_2()).text_size(px(11.5)).text_color(look.faint).truncate().child(name),
                );
            }
            let line = |d: Div| d.absolute().left_4().right_4().h(px(3.)).rounded(px(2.)).bg(look.accent);
            list = list.child(
                div()
                    .relative()
                    .flex_none()
                    .when(self.drop_at == Some(i), |d| d.child(line(div()).top(px(-6.))))
                    .when(i + 1 == pages.len() && self.drop_at == Some(i + 1), |d| d.child(line(div()).bottom(px(-6.))))
                    .child(self.thumbnail(i, window, cx)),
            );
        }
        let list = list
            .on_drag_move::<ExternalPaths>(cx.listener(|s, e: &DragMoveEvent<ExternalPaths>, _, cx| s.drag_over(e.event.position, e.bounds, cx)))
            .on_drop(cx.listener(|s, files: &ExternalPaths, window, cx| {
                let at = s.place(window.mouse_position(), cx);
                s.drop_at = None;
                let files = files.paths().to_vec();
                let _ = s.workspace.update(cx, |w, cx| w.add_files(&files, Some(at), window, cx));
                cx.notify();
            }));
        let workspace = self.workspace.clone();
        div()
            .w(SIDEBAR)
            .h_full()
            .flex()
            .flex_col()
            .bg(look.bar)
            .border_r_1()
            .border_color(look.line)
            .child(list)
            .child(
                div().p_2().border_t_1().border_color(look.line).child(
                    Button::new("add-pdf").ghost().small().w_full().icon(IconName::Plus).label("Add PDF").on_click(
                        move |_, window, cx| {
                            let _ = workspace.update(cx, |w, cx| w.choose_files(window, cx));
                        },
                    ),
                ),
            )
    }
}
