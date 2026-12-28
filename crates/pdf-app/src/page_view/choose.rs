//! Choosing several boxes, and the menu that a right click opens.

use super::{
    PageView,
    text::{BoxAt, Boxes},
};
use crate::{
    actions::{AddTextHere, DeleteBoxes, JoinBoxes, SplitBox},
    editor::Notice,
};
use gpui::*;
use gpui_component::{input, menu::PopupMenu};
use pdf_core::{Edit, Page, PageBox, PageId, TextBox};
use std::sync::Arc;

/// Boxes of one page, by their place among all of its boxes.
pub struct Chosen {
    page: Arc<Page>,
    boxes: Vec<usize>,
}

impl PageView {
    /// The boxes that are chosen. If their page has changed since, there aren't any.
    pub fn chosen_boxes(&self, cx: &App) -> Vec<BoxAt> {
        let Some(chosen) = &self.chosen else { return vec![] };
        let is_same = self.project.read(cx).page(chosen.page.id).is_some_and(|now| Arc::ptr_eq(now, &chosen.page));
        chosen.boxes.iter().filter(|_| is_same).map(|&n| (chosen.page.id, n)).collect()
    }

    /// The page with the chosen boxes, and those.
    fn take_chosen(&mut self, cx: &App) -> Option<(Arc<Page>, Vec<PageBox>)> {
        let all = self.chosen_boxes(cx);
        let page = self.chosen.take()?.page;
        let found = page.boxes();
        let boxes: Vec<PageBox> = all.into_iter().filter_map(|(_, n)| found.get(n).cloned()).collect();
        (!boxes.is_empty()).then_some((page, boxes))
    }

    /// Adds the box at a position to the chosen ones, or takes it away. Whether there's one.
    pub(super) fn choose(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.find_boxes_at(at, cx);
        let Some((id, n)) = self.box_at(at, cx) else { return false };
        let (page, found) = self.boxes_of(id);
        // The one that's being edited is the first.
        let edited = self.editor.as_ref().map(|e| e.read(cx)).filter(|e| e.page == id);
        let edited = edited.and_then(|e| found.iter().position(|b| e.is(b)));
        let known = self.chosen.take().filter(|c| Arc::ptr_eq(&c.page, &page));
        let mut boxes = known.map_or_else(|| edited.into_iter().collect(), |c| c.boxes);
        match boxes.iter().position(|&known| known == n) {
            Some(place) => {
                boxes.remove(place);
            }
            None => boxes.push(n),
        }
        self.finish(window, cx);
        self.chosen = Some(Chosen { page, boxes });
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// Chooses everything on a page that was put there from this slot on.
    fn choose_new(&mut self, page: PageId, slot: usize, cx: &mut Context<Self>) {
        let Some(page) = self.project.read(cx).page(page).cloned() else { return };
        let found = page.boxes();
        let boxes = (0..found.len()).filter(|&n| found[n].slot >= Some(slot)).collect();
        self.boxes.insert(page.id, Boxes::known(&page, found));
        self.chosen = Some(Chosen { page, boxes });
        cx.notify();
    }

    /// Escape: nothing is chosen or picked up any more, and the tool is put away.
    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        (self.chosen, self.held) = (None, None);
        self.put_tool_away(cx);
    }

    pub(super) fn delete_boxes(&mut self, _: &DeleteBoxes, _: &mut Window, cx: &mut Context<Self>) {
        if self.delete_held(cx) {
            return;
        }
        let Some((page, boxes)) = self.take_chosen(cx) else { return };
        // Text from the file is only gone if the page says so.
        let old = boxes.iter().filter(|b| b.text.from.is_some());
        let empty = old.map(|b| Edit::Text(TextBox { chars: vec![], ..(*b.text).clone() })).collect();
        self.project.update(cx, |p, cx| p.replace(page.id, &slots(&boxes), empty, cx));
    }

    pub(super) fn split_box(&mut self, _: &SplitBox, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().map(|e| e.read(cx)) else { return };
        let (id, slot) = (editor.page, editor.slot());
        let Some(page) = self.project.read(cx).page(id) else { return };
        let parts = page.split(editor.text());
        if parts.is_empty() {
            return;
        }
        self.finish(window, cx);
        let parts = parts.into_iter().map(Edit::Text).collect();
        let first = self.project.update(cx, |p, cx| p.replace(id, slot.as_slice(), parts, cx));
        self.choose_new(id, first, cx);
    }

    pub(super) fn join_boxes(&mut self, _: &JoinBoxes, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, boxes)) = self.take_chosen(cx) else { return };
        let texts: Vec<&TextBox> = boxes.iter().map(|b| &*b.text).collect();
        let Some(text) = page.join(&texts) else {
            let text = "Only boxes with text in the same direction can be joined.".into();
            return cx.emit(Notice { text, add_text_at: None });
        };
        let new = vec![Edit::Text(text.clone())];
        let slot = self.project.update(cx, |p, cx| p.replace(page.id, &slots(&boxes), new, cx));
        let Some(page) = self.project.read(cx).page(page.id).cloned() else { return };
        self.edit(&page, Some(slot), text, window, cx);
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.select_box(cx));
        }
    }

    /// A right click. What the menu is about gets selected first.
    pub(super) fn right_clicked(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.spot_at(at, cx).map(|spot| spot.page);
        if page.is_some_and(|page| !self.can_change(&page, cx)) {
            self.asked_at = None;
            return self.finish(window, cx);
        }
        self.asked_at = self.page_at(at, cx);
        if self.tool.is_pen() {
            self.stroke = None;
            if self.pick_up(at, window, cx) {
                return;
            }
        }
        self.put_tool_away(cx);
        self.find_boxes_at(at, cx);
        let chosen = self.chosen_boxes(cx);
        if chosen.len() > 1 && self.box_at(at, cx).is_some_and(|b| chosen.contains(&b)) {
            return;
        }
        let is_in_editor = self.editor.as_ref().is_some_and(|e| e.read(cx).part_at(at).is_some());
        if !is_in_editor && self.pick_up(at, window, cx) {
            return;
        }
        self.start_editing(at, window, cx);
        if let Some(editor) = &self.editor {
            window.focus(&editor.read(cx).focus.clone(), cx);
            editor.update(cx, |e, cx| e.aim(at, cx));
        }
    }

    pub(super) fn menu(&self, menu: PopupMenu, cx: &App) -> PopupMenu {
        if let Some(editor) = self.editor.as_ref().map(|e| e.read(cx)) {
            let has_selection = editor.is_box_selected() || !editor.selected().is_empty();
            let lines = editor.text().from.as_ref().map_or(0, |from| from.lines.len());
            return menu
                .action_context(editor.focus.clone())
                .menu_with_enable("Cut", Box::new(input::Cut), has_selection)
                .menu_with_enable("Copy", Box::new(input::Copy), has_selection)
                .menu_with_enable("Paste", Box::new(input::Paste), !editor.is_box_selected())
                .separator()
                .menu_with_enable("Split into lines", Box::new(SplitBox), lines > 1)
                .menu_with_enable("Join boxes (Shift-click the others first)", Box::new(JoinBoxes), false);
        }
        let menu = menu.action_context(self.focus.clone());
        if self.held.is_some() {
            return menu.menu("Delete", Box::new(DeleteBoxes));
        }
        let count = self.chosen_boxes(cx).len();
        if count == 0 {
            return if self.asked_at.is_some() { menu.menu("Add text", Box::new(AddTextHere)) } else { menu };
        }
        menu.menu_with_enable("Join boxes", Box::new(JoinBoxes), count > 1)
            .separator()
            .menu("Delete", Box::new(DeleteBoxes))
    }
}

fn slots(boxes: &[PageBox]) -> Vec<usize> {
    boxes.iter().filter_map(|b| b.slot).collect()
}
