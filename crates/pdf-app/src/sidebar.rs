//! The list of pages on the left, two in a row, under the name of the file they came from.

use crate::{
    Project, Workspace,
    actions::*,
    look::{Look, SIDEBAR},
    project::ProjectEvent,
    raster::Picture,
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::{Disableable, Icon, IconName, Sizable, button::*};
use pdf_core::{Page, PageId};
use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc, time::Duration};

/// The largest a thumbnail gets.
const THUMBNAIL: (f32, f32) = (84., 118.);
/// A thumbnail with the frame around it.
const CELL: Pixels = px(98.);
/// Dragging this close to the top or bottom scrolls the list.
const EDGE: f32 = 44.;

pub struct Sidebar {
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    /// Where every page is in the window, with its number.
    cells: HashMap<PageId, Bounds<Pixels>>,
    /// Where the files or pages being dragged would go.
    drop_at: Option<Place>,
    /// How fast the list scrolls while something is dragged, in points per step.
    speed: f32,
    scrolling: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Place {
    /// The position in the document.
    at: usize,
    /// The page next to the line that marks the place, and whether the line is on its right.
    beside: Option<(PageId, bool)>,
}

/// Pages being dragged to another position.
struct DraggedPages(Vec<PageId>);

/// What's under the pointer while pages are dragged.
struct DragPicture {
    picture: Rc<Picture>,
    size: Size<Pixels>,
    zoom: f32,
    count: usize,
    /// Where the pointer is, measured from the thumbnail that was picked up.
    pointer: Point<Pixels>,
}

impl Sidebar {
    pub fn new(project: Entity<Project>, workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        cx.observe(&project, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&project, |s, _, event, cx| match event {
            ProjectEvent::ShowPage(page) | ProjectEvent::PageInView(page) => s.reveal(*page, cx),
            ProjectEvent::ShowChange(page) => s.reveal(page.id, cx),
        })
        .detach();
        Self {
            project,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            cells: HashMap::new(),
            drop_at: None,
            speed: 0.,
            scrolling: None,
        }
    }

    /// Where a page's thumbnail and number are in the window.
    pub fn thumbnail_bounds(&self, page: PageId) -> Option<Bounds<Pixels>> {
        self.cells.get(&page).copied()
    }

    /// Makes shortcuts mean pages. Text isn't edited any more, because Backspace does something else there.
    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, |w, cx| w.view.update(cx, |view, cx| view.finish(window, cx)));
        window.focus(&self.focus, cx);
    }

    /// Scrolls to a page if it isn't fully in sight.
    fn reveal(&mut self, page: PageId, cx: &mut Context<Self>) {
        let mut child = 0;
        for file in files(&self.project.read(cx).document().pages) {
            for row in rows(file) {
                child += 1;
                if self.project.read(cx).document().pages[row].iter().any(|p| p.id == page) {
                    self.scroll.scroll_to_item(child);
                    return cx.notify();
                }
            }
            child += 1;
        }
    }

    /// The position in the document that's meant by dropping something at `at`.
    fn place(&self, at: Point<Pixels>, cx: &App) -> Place {
        let pages = &self.project.read(cx).document().pages;
        let cell = |i: usize| pages.get(i).and_then(|p| Some((p.id, *self.cells.get(&p.id)?)));
        let in_row = |b: Bounds<Pixels>| b.top() <= at.y && at.y <= b.bottom();
        let is_before = |b: Bounds<Pixels>| b.bottom() < at.y || (in_row(b) && b.center().x < at.x);
        let count = (0..pages.len()).filter(|i| cell(*i).is_some_and(|(_, b)| is_before(b))).count();
        let (previous, next) = (count.checked_sub(1).and_then(cell), cell(count));
        let beside = match (previous, next) {
            (Some((id, b)), Some((_, n))) if in_row(b) && !in_row(n) => Some((id, true)),
            (_, Some((id, _))) => Some((id, false)),
            (Some((id, _)), None) => Some((id, true)),
            (None, None) => None,
        };
        Place { at: count, beside }
    }

    fn drag_over(&mut self, at: Point<Pixels>, list: Bounds<Pixels>, files: bool, cx: &mut Context<Self>) {
        let place = if list.contains(&at) {
            Some(self.place(at, cx))
        } else {
            // Files dropped anywhere else are added at the end.
            let last = self.project.read(cx).document().pages.last().map(|p| (p.id, true));
            files.then_some(Place { at: usize::MAX, beside: last })
        };
        if self.drop_at != place {
            self.drop_at = place;
            cx.notify();
        }
        let near = |distance: Pixels| (1. - f32::from(distance) / EDGE).clamp(0., 1.) * 14.;
        self.speed = if list.contains(&at) { near(list.bottom() - at.y) - near(at.y - list.top()) } else { 0. };
        if self.speed != 0. && self.scrolling.is_none() {
            self.scrolling = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    if !this.update(cx, |s, cx| s.scroll_on(cx)).unwrap_or(false) {
                        break;
                    }
                }
            }));
        }
    }

    /// One step of scrolling while something is held near the edge.
    fn scroll_on(&mut self, cx: &mut Context<Self>) -> bool {
        if self.speed == 0. || !cx.has_active_drag() {
            self.scrolling = None;
            return false;
        }
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - px(self.speed)).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(offset);
        cx.notify();
        true
    }

    /// The page left, right, above or below the selected one gets selected instead.
    fn step(&mut self, target: impl Fn(&Self, &[Arc<Page>], (usize, usize)) -> usize, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        let pages = &project.document().pages;
        let Some(selected) = project.selected_range() else { return };
        let page = pages[target(self, pages, selected).min(pages.len() - 1)].id;
        self.project.update(cx, |p, cx| p.click(page, Modifiers::default(), cx));
    }

    /// The page in the next row up or down that's closest to straight above or below page `from`.
    fn next_row(&self, pages: &[Arc<Page>], from: usize, down: bool) -> usize {
        let cell = |i: usize| self.cells.get(&pages[i].id).copied().unwrap_or_default();
        let start = cell(from);
        let beyond = |b: Bounds<Pixels>| if down { b.top() >= start.bottom() } else { b.bottom() <= start.top() };
        let distance = |b: Bounds<Pixels>| {
            let away = (b.origin - start.origin).map(|v| f32::from(v).abs());
            (away.y * 1000. + away.x) as i64
        };
        let nearest = (0..pages.len()).filter(|i| beyond(cell(*i))).min_by_key(|i| distance(cell(*i)));
        nearest.unwrap_or(if down { pages.len() - 1 } else { 0 })
    }

    fn cell(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (look, project) = (Look::of(cx), self.project.read(cx));
        let page = project.document().pages[index].clone();
        let id = page.id;
        let is_selected = project.selected().contains(&id);
        let dragged = if is_selected {
            // In the order they have in the document, not the order they were clicked in.
            let pages = project.document().pages.iter().map(|p| p.id);
            pages.filter(|p| project.selected().contains(p)).collect()
        } else {
            vec![id]
        };
        let (w, h) = page.size();
        let zoom = (THUMBNAIL.0 / w as f32).min(THUMBNAIL.1 / h as f32);
        let picture_size = size(px(w as f32 * zoom), px(h as f32 * zoom));
        let scale = zoom * window.scale_factor();

        let picture = canvas(
            {
                let (project, page) = (self.project.clone(), page.clone());
                move |bounds, window, cx| {
                    let is_in_sight = window.content_mask().bounds.intersects(&bounds);
                    is_in_sight.then(|| project.update(cx, |p, cx| p.rasters.thumbnail(&page, scale, cx)))
                }
            },
            move |bounds, picture, window, _| {
                if let Some(picture) = picture {
                    picture.paint(bounds, zoom, window);
                }
            },
        );
        let frame = div()
            .p(px(3.))
            .rounded(px(5.))
            .border_2()
            .border_color(if is_selected { look.accent } else { transparent_black() })
            .child(div().shadow_sm().child(picture.w(picture_size.width).h(picture_size.height)));
        let number = div()
            .px_2()
            .rounded(px(8.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(if is_selected { white() } else { look.faint })
            .when(is_selected, |d| d.bg(look.accent))
            .child(format!("{}", index + 1));
        let mark = self.drop_at.filter(|_| cx.has_active_drag()).and_then(|p| p.beside).filter(|(p, _)| *p == id);
        let line = mark.map(|(_, is_after)| {
            let line = div().absolute().top(px(2.)).bottom(px(20.)).w(px(3.)).rounded(px(2.)).bg(look.accent);
            if is_after { line.right(px(-3.5)) } else { line.left(px(-3.5)) }
        });
        let this = cx.entity();
        let measure = canvas(move |bounds, _, cx| this.update(cx, |s, _| s.cells.insert(id, bounds)), |_, _, _, _| {});
        let project = self.project.clone();
        div()
            .id(("page", index))
            .relative()
            .flex_none()
            .w(CELL)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .child(div().flex_1().flex().items_center().child(frame))
            .child(number)
            .children(line)
            .child(measure.absolute().size_full())
            .on_click(cx.listener(move |s, event: &ClickEvent, window, cx| {
                s.take_keyboard(window, cx);
                s.project.update(cx, |p, cx| p.click(id, event.modifiers(), cx));
            }))
            .on_drag(DraggedPages(dragged), move |dragged, pointer, window, cx| {
                let scale = zoom * window.scale_factor();
                let picture = project.update(cx, |p, cx| {
                    p.select(dragged.0.clone(), cx);
                    p.rasters.thumbnail(&page, scale, cx)
                });
                let (picture, count) = (Rc::new(picture), dragged.0.len());
                // Half as large, so that the pages it moves over stay visible.
                let (size, zoom) = (picture_size.map(|v| v / 2.), zoom / 2.);
                cx.new(|_| DragPicture { picture, size, zoom, count, pointer })
            })
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = Look::of(cx);
        let pages = self.project.read(cx).document().pages.clone();
        let mut list = div()
            .id("pages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt_2()
            .pb_3();
        for file in files(&pages) {
            let heading = div()
                .flex_none()
                .px_3()
                .pt_1()
                .text_size(px(11.5))
                .text_color(look.faint)
                .truncate()
                .child(pages[file.start].source.name.clone());
            list = list.child(heading);
            for row in rows(file) {
                let cells = row.map(|i| self.cell(i, window, cx)).collect::<Vec<_>>();
                list = list.child(div().flex_none().flex().gap(px(4.)).px(px(9.)).children(cells));
            }
        }
        list.on_drag_move(cx.listener(|s, e: &DragMoveEvent<ExternalPaths>, _, cx| {
            s.drag_over(e.event.position, e.bounds, true, cx);
        }))
        .on_drag_move(cx.listener(|s, e: &DragMoveEvent<DraggedPages>, _, cx| {
            s.drag_over(e.event.position, e.bounds, false, cx);
        }))
        .on_drop(cx.listener(|s, files: &ExternalPaths, window, cx| {
            let at = s.place(window.mouse_position(), cx).at;
            let files = files.paths().to_vec();
            let _ = s.workspace.update(cx, |w, cx| w.add_files(&files, Some(at), window, cx));
        }))
        .on_drop(cx.listener(|s, pages: &DraggedPages, window, cx| {
            let at = s.place(window.mouse_position(), cx).at;
            s.take_keyboard(window, cx);
            s.project.update(cx, |p, cx| p.move_to(&pages.0, at, cx));
        }))
    }

    /// The buttons for the selected pages.
    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_off = self.project.read(cx).selected().is_empty();
        let button = |id: &'static str, icon: &str, tip: &'static str, action: Box<dyn Action>| {
            let icon = Icon::default().path(format!("icons/{icon}.svg"));
            let button = Button::new(id).ghost().small().icon(icon).disabled(is_off);
            let button = button.tooltip_with_action(tip, action.as_ref(), None);
            button.on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        div()
            .flex()
            .flex_none()
            .justify_between()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(Look::of(cx).line)
            .child(button("rotate-left", "rotate-ccw", "Rotate left", Box::new(RotateLeft)))
            .child(button("rotate-right", "rotate-cw", "Rotate right", Box::new(RotateRight)))
            .child(button("delete", "trash", "Delete", Box::new(DeletePages)))
            .child(button("extract", "file-output", "Save selected pages as a PDF", Box::new(SaveSelectedPages)))
    }
}

/// The pages in the document as runs that come from the same file.
fn files(pages: &[Arc<Page>]) -> Vec<Range<usize>> {
    let mut files: Vec<Range<usize>> = vec![];
    for (i, page) in pages.iter().enumerate() {
        match files.last_mut() {
            Some(file) if Arc::ptr_eq(&pages[file.start].source, &page.source) => file.end = i + 1,
            _ => files.push(i..i + 1),
        }
    }
    files
}

/// Two pages per row.
fn rows(file: Range<usize>) -> impl Iterator<Item = Range<usize>> {
    file.clone().step_by(2).map(move |i| i..(i + 2).min(file.end))
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let pages = &self.project.read(cx).document().pages;
        self.cells.retain(|id, _| pages.iter().any(|p| p.id == *id));
        let workspace = self.workspace.clone();
        let add = Button::new("add-pdf").ghost().small().w_full().icon(IconName::Plus).label("Add PDF");
        let add = add.on_click(move |_, window, cx| {
            let _ = workspace.update(cx, |w, cx| w.choose_files(window, cx));
        });
        div()
            .key_context(PAGE_LIST)
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(|s, _, window, cx| s.take_keyboard(window, cx)))
            .on_action(cx.listener(|s, _: &PreviousPage, _, cx| s.step(|_, _, (first, _)| first.saturating_sub(1), cx)))
            .on_action(cx.listener(|s, _: &NextPage, _, cx| s.step(|_, _, (_, last)| last + 1, cx)))
            .on_action(
                cx.listener(|s, _: &PageAbove, _, cx| s.step(|s, p, (first, _)| s.next_row(p, first, false), cx)),
            )
            .on_action(cx.listener(|s, _: &PageBelow, _, cx| s.step(|s, p, (_, last)| s.next_row(p, last, true), cx)))
            .w(SIDEBAR)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(look.bar)
            .border_r_1()
            .border_color(look.line)
            .child(self.tools(cx))
            .child(self.list(window, cx))
            .child(div().flex_none().p_2().border_t_1().border_color(look.line).child(add))
    }
}

impl Render for DragPicture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (picture, zoom) = (self.picture.clone(), self.zoom);
        let picture = canvas(|_, _, _| (), move |bounds, _, window, _| picture.paint(bounds, zoom, window));
        let count = div()
            .absolute()
            .top(px(-7.))
            .right(px(-7.))
            .px(px(6.))
            .rounded(px(9.))
            .bg(Look::of(cx).accent)
            .text_color(white())
            .text_size(px(11.))
            .line_height(px(18.))
            .child(self.count.to_string());
        // Below and right of the pointer, where it doesn't cover the line that marks the place.
        div().pl(self.pointer.x + px(12.)).pt(self.pointer.y + px(12.)).child(
            div()
                .relative()
                .w(self.size.width)
                .shadow_md()
                .child(picture.w(self.size.width).h(self.size.height))
                .when(self.count > 1, |d| d.child(count)),
        )
    }
}
