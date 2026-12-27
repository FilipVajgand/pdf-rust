//! Colours and sizes. They follow the Mac's light or dark setting.

use gpui::{App, Hsla, Pixels, Window, px, rgb};
use gpui_component::Theme;

pub const TOOLBAR: Pixels = px(52.);
pub const SIDEBAR: Pixels = px(219.);
/// The bar that changes how text looks.
pub const BAR: Pixels = px(40.);

pub struct Look {
    /// Behind the pages.
    pub desk: Hsla,
    /// Behind the tools and the page list.
    pub bar: Hsla,
    /// Behind menus and lists that pop up.
    pub popup: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    /// Something is in the way.
    pub warning: Hsla,
    /// The same for words, which need more contrast.
    pub warning_text: Hsla,
}

impl Look {
    pub fn of(cx: &App) -> Self {
        let c = |light: u32, dark: u32| rgb(if Theme::global(cx).is_dark() { dark } else { light }).into();
        Self {
            desk: c(0xE3E5E9, 0x17181B),
            bar: c(0xF6F6F8, 0x242529),
            popup: c(0xFFFFFF, 0x2F3036),
            line: c(0xD6D8DD, 0x36383E),
            text: c(0x1C1E22, 0xECEDEF),
            faint: c(0x6A6F78, 0x989CA5),
            accent: c(0x1668DC, 0x4B8DF8),
            warning: c(0xD98A00, 0xD98A00),
            warning_text: c(0x9A5B00, 0xD98A00),
        }
    }
}

/// Follows the Mac's current setting.
pub fn apply(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    match_controls(cx);
}

/// Gives the controls the colours above.
pub fn match_controls(cx: &mut App) {
    let look = Look::of(cx);
    Theme::update(cx, |theme| {
        theme.font_size = px(14.);
        let (hover, active, on_accent) = (look.accent.opacity(0.9), look.accent.opacity(0.8), rgb(0xFFFFFF).into());
        theme.colors.primary = look.accent;
        theme.colors.primary_hover = hover;
        theme.colors.primary_active = active;
        theme.colors.primary_foreground = on_accent;
        theme.colors.button_primary = look.accent;
        theme.colors.button_primary_hover = hover;
        theme.colors.button_primary_active = active;
        theme.colors.button_primary_foreground = on_accent;
        theme.colors.ring = look.accent;
        // Behind a tool that's picked or switched on, and below the pointer.
        theme.colors.secondary_active = look.bar.blend(look.text.opacity(0.16));
        theme.colors.accent = look.popup.blend(look.text.opacity(0.1));
        theme.colors.background = look.bar;
        theme.colors.foreground = look.text;
        theme.colors.popover = look.popup;
        theme.colors.popover_foreground = look.text;
        theme.colors.title_bar = look.bar;
        theme.colors.title_bar_border = look.line;
    });
}
