//! The bar above the page that changes how text looks.

use crate::{
    TextEditor,
    actions::{LeaveSize, SIZE, UseSize},
    editor::{Shown, larger, smaller},
    look::{BAR, Look},
    shapes::to_hsla,
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::{
    Icon, IconName, Selectable, Sizable,
    button::*,
    input::{Input, InputEvent, InputState},
    popover::Popover,
    searchable_list::{SearchableGroup, SearchableVec},
    select::{Select, SelectEvent, SelectState},
};
use pdf_core::{Align, installed};

type Fonts = SearchableVec<SearchableGroup<SharedString>>;

/// Greys, colours, and the same colours darker.
const COLORS: [[u32; 8]; 3] = [
    [0x000000, 0x333333, 0x666666, 0x8C8C8C, 0xB3B3B3, 0xD9D9D9, 0xF2F2F2, 0xFFFFFF],
    [0xD92D20, 0xE8590C, 0xF2A900, 0x2B9348, 0x0E8F9E, 0x1668DC, 0x6741D9, 0xC2255C],
    [0x8A1C14, 0x8F3A08, 0x8A6100, 0x1B5E2F, 0x0A5560, 0x0C3F8A, 0x3F2A87, 0x7A1A3C],
];

/// A bar at the top of the view, above the pages.
pub fn bar(cx: &App) -> Div {
    let look = Look::of(cx);
    let bar =
        div().absolute().top_0().left_0().right_0().h(BAR).occlude().flex().items_center().gap(px(8.)).px(px(12.));
    bar.bg(look.bar).border_b_1().border_color(look.line)
}

/// A colour to choose. There's a gap between the chosen one and its ring, because they can have the same colour.
pub fn swatch(id: impl Into<ElementId>, color: [u8; 3], is_chosen: bool, cx: &App) -> Stateful<Div> {
    let look = Look::of(cx);
    let outer = div().id(id).size(px(20.)).rounded(px(5.)).hover(|s| s.border_color(look.accent));
    if is_chosen {
        let inner = div().size_full().rounded(px(2.)).bg(to_hsla(color));
        return outer.border_2().border_color(look.accent).p(px(2.)).child(inner);
    }
    outer.border_1().border_color(look.line).bg(to_hsla(color))
}

pub struct FormatBar {
    editor: Option<Entity<TextEditor>>,
    fonts: Entity<SelectState<Fonts>>,
    size: Entity<InputState>,
    /// What the app wrote into that field. If there's something else, you typed it.
    written: SharedString,
    /// The mouse was pressed on that field, and the keyboard was somewhere else until then.
    is_entering: bool,
    /// What the controls show right now.
    shown: Option<Shown>,
    /// The families of the page that are in the list.
    families: Option<Vec<String>>,
    are_colors_open: bool,
    _watching: Option<Subscription>,
}

impl FormatBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fonts = cx.new(|cx| SelectState::new(Fonts::new(vec![]), None, window, cx).searchable(true));
        let size = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&fonts, window, |bar, _, event: &SelectEvent<Fonts>, _, cx| {
            let SelectEvent::Confirm(Some(family)) = event else { return };
            let family = family.clone();
            bar.change(cx, |e, cx| e.set_family(&family, cx));
        })
        .detach();
        // Also when the list is closed without a choice, the keyboard goes back to the text.
        cx.subscribe_in(&fonts, window, |bar, _, _: &DismissEvent, window, cx| bar.return_focus(window, cx)).detach();
        cx.subscribe_in(&size, window, |bar, size, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => bar.use_size(window, cx),
            // When another window is in front, this one still has the keyboard once you come back.
            InputEvent::Blur if !size.focus_handle(cx).is_focused(window) => bar.use_typed(cx),
            _ => {}
        })
        .detach();
        Self {
            editor: None,
            fonts,
            size,
            written: SharedString::default(),
            is_entering: false,
            shown: None,
            families: None,
            are_colors_open: false,
            _watching: None,
        }
    }

    pub fn follow(&mut self, editor: Option<&Entity<TextEditor>>, cx: &mut Context<Self>) {
        self.editor = editor.cloned();
        self.shown = None;
        self._watching = editor.map(|e| cx.observe(e, |_, _, cx| cx.notify()));
        cx.notify();
    }

    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut TextEditor, &mut Context<TextEditor>)) {
        if let Some(editor) = &self.editor {
            editor.update(cx, f);
        }
    }

    /// Applies the size that you typed, if there's one.
    pub fn use_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.size.read(cx).value();
        if typed != self.written {
            self.written = typed.clone();
            let points = typed.trim().replace(',', ".").parse::<f64>().ok();
            if let Some(points) = points.filter(|points| points.is_finite() && *points > 0.) {
                self.change(cx, |e, cx| e.resize(|_| points, cx));
            }
        }
        // Whatever it is now goes into the field, once you've left it.
        self.shown = None;
        cx.notify();
    }

    /// Applies it and goes back to the text.
    fn use_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.use_typed(cx);
        self.return_focus(window, cx);
    }

    /// A click selects the whole size, so you can type another one. The next click goes between the digits.
    fn click_size(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_new = self.is_entering && self.size.read(cx).selected_range().is_empty();
        if is_new || event.click_count > 1 {
            self.size.update(cx, |size, cx| size.select_all(window, cx));
        }
    }

    /// Goes back to the text and leaves its size as it is.
    fn leave_size(&mut self, _: &LeaveSize, window: &mut Window, cx: &mut Context<Self>) {
        self.written = self.size.read(cx).value();
        self.return_focus(window, cx);
    }

    fn return_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            window.focus(&editor.read(cx).focus.clone(), cx);
        }
    }

    /// Makes the controls show what the selected text looks like.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Shown> {
        let editor = self.editor.clone()?;
        let (now, families) = (editor.read(cx).shown(), editor.read(cx).families());
        if self.families.as_ref() != Some(&families) {
            let names = |all: Vec<String>| all.into_iter().map(SharedString::from);
            let mac = installed().families().into_iter().filter(|name| !families.contains(name)).collect();
            let groups = vec![
                SearchableGroup::new("In this PDF").items(names(families.clone())),
                SearchableGroup::new("On this Mac").items(names(mac)),
            ];
            self.fonts.update(cx, |list, cx| list.set_items(Fonts::new(groups), window, cx));
            (self.families, self.shown) = (Some(families), None);
        }
        if self.shown.as_ref() != Some(&now) {
            self.fonts.update(cx, |list, cx| match &now.family {
                Some(family) => list.set_selected_value(&family.clone().into(), window, cx),
                None => list.set_selected_index(None, window, cx),
            });
            if !self.size.read(cx).focus_handle(cx).is_focused(window) {
                self.written = now.size.map_or(String::new(), |size| size.to_string()).into();
                self.size.update(cx, |field, cx| field.set_value(self.written.clone(), window, cx));
            }
            self.shown = Some(now.clone());
        }
        Some(now)
    }

    fn button(
        &self,
        id: &'static str,
        icon: impl Into<Icon>,
        tip: &'static str,
        cx: &mut Context<Self>,
        f: impl Fn(&mut TextEditor, &mut Context<TextEditor>) + 'static,
    ) -> Button {
        let button = Button::new(id).ghost().small().w(px(28.)).icon(icon.into()).tooltip(tip);
        // A press must not take the keyboard away from the text.
        button.on_click(cx.listener(move |bar, _, window, cx| {
            bar.change(cx, &f);
            bar.return_focus(window, cx);
        }))
    }

    fn colors(&self, now: Option<[u8; 3]>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = Look::of(cx);
        let used = self.editor.as_ref().map(|e| e.read(cx).colors()).unwrap_or_default();
        let used: Vec<[u8; 3]> = used.into_iter().take(8).collect();
        let row = |name: &'static str, colors: Vec<[u8; 3]>, cx: &mut Context<Self>| {
            let swatches = colors.into_iter().enumerate().map(|(i, color)| {
                swatch((name, i), color, now == Some(color), cx).on_click(cx.listener(move |bar, _, window, cx| {
                    bar.are_colors_open = false;
                    bar.change(cx, |e, cx| e.set_color(color, cx));
                    bar.return_focus(window, cx);
                    cx.notify();
                }))
            });
            div().flex().gap(px(6.)).children(swatches.collect::<Vec<_>>())
        };
        let rows = ["greys", "bright", "dark"].into_iter().zip(COLORS);
        let rows: Vec<Div> = rows.map(|(name, colors)| row(name, colors.map(to_rgb).to_vec(), cx)).collect();
        let title = div().text_size(px(12.)).text_color(look.faint).child("In this PDF");
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .when(!used.is_empty(), |d| d.child(title).child(row("used", used, cx)))
    }
}

fn to_rgb(color: u32) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

impl Render for FormatBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shown) = self.sync(window, cx) else { return div() };
        let look = Look::of(cx);
        let icon = |name: &str| Icon::default().path(format!("icons/{name}.svg"));
        let group = || div().flex().flex_none();
        let align = |bar: &Self, id, name: &str, tip, to: Align, cx: &mut Context<Self>| {
            bar.button(id, icon(name), tip, cx, move |e, cx| e.set_align(to, cx)).selected(shown.align == to)
        };
        let color = div().size(px(16.)).rounded(px(4.)).border_1().border_color(look.faint);
        let color = match shown.color {
            Some(color_now) => color.bg(to_hsla(color_now)),
            // Several colours.
            None => color,
        };
        let size = div()
            .w(px(44.))
            .key_context(SIZE)
            .on_action(cx.listener(|bar, _: &UseSize, window, cx| bar.use_size(window, cx)))
            .on_action(cx.listener(Self::leave_size))
            .capture_any_mouse_down(cx.listener(|bar, _, window, cx| {
                bar.is_entering = !bar.size.focus_handle(cx).is_focused(window);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::click_size))
            // Before a click does anything, because it could change what the size is for.
            .on_mouse_down_out(cx.listener(|bar, _, _, cx| bar.use_typed(cx)))
            .child(Input::new(&self.size).small().text_align(TextAlign::Center));
        let this = cx.entity();
        let colors = Popover::new("colors")
            .trigger(Button::new("color").ghost().small().w(px(28.)).child(color).tooltip("Color"))
            .open(self.are_colors_open)
            .on_open_change({
                let this = this.clone();
                move |open, _, cx| {
                    this.update(cx, |bar, cx| {
                        bar.are_colors_open = *open;
                        cx.notify();
                    })
                }
            })
            .content(move |_, _, cx| this.update(cx, |bar, cx| bar.colors(shown.color, cx).into_any_element()));
        bar(cx)
            .child(
                div().w(px(180.)).min_w(px(100.)).child(Select::new(&self.fonts).small().placeholder("Several fonts")),
            )
            .child(
                group()
                    .items_center()
                    .child(self.button("smaller", IconName::Minus, "Smaller", cx, |e, cx| e.resize(smaller, cx)))
                    .child(size)
                    .child(self.button("larger", IconName::Plus, "Larger", cx, |e, cx| e.resize(larger, cx))),
            )
            .child(
                group()
                    .child(self.button("bold", icon("bold"), "Bold", cx, TextEditor::toggle_bold).selected(shown.bold))
                    .child(
                        self.button("italic", icon("italic"), "Italic", cx, TextEditor::toggle_italic)
                            .selected(shown.italic),
                    ),
            )
            .child(colors)
            .child(
                group()
                    .child(align(self, "left", "text-align-start", "Align left", Align::Left, cx))
                    .child(align(self, "center", "text-align-center", "Center", Align::Center, cx))
                    .child(align(self, "right", "text-align-end", "Align right", Align::Right, cx))
                    .child(align(self, "justify", "text-align-justify", "Justify", Align::Justify, cx)),
            )
    }
}
