//! What the app can do, with its shortcuts and menus.

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use gpui_component::input;

actions!(
    pdf,
    [
        Open,
        AddPdf,
        Save,
        SaveAs,
        SaveSmaller,
        SaveLocked,
        SaveSelectedPages,
        CloseWindow,
        Undo,
        Redo,
        SelectAll,
        RotateLeft,
        RotateRight,
        DeletePages,
        PreviousPage,
        NextPage,
        PageAbove,
        PageBelow,
        ZoomIn,
        ZoomOut,
        ZoomToFit,
        EditText,
        AddText,
        AddTextHere,
        AddImage,
        Sign,
        Highlight,
        Draw,
        Bold,
        Italic,
        Larger,
        Smaller,
        UseSize,
        LeaveSize,
        SplitBox,
        JoinBoxes,
        DeleteBoxes,
        LetGo,
        Minimize,
        Hide,
        HideOthers,
        Quit,
    ]
);

/// Shortcuts with this context leave it to text fields to do something else with the same keys.
const WINDOW: &str = "Workspace";
/// Shortcuts with this context only work after a click in the page list.
pub const PAGE_LIST: &str = "PageList";
/// The same for the pages themselves.
pub const PAGES: &str = "Pages";
/// The field for the size of letters.
pub const SIZE: &str = "Size";
/// Plain letters are shortcuts only while there's no text to type.
const NOT_TYPING: &str = "Workspace && !Input";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-o", Open, None),
        KeyBinding::new("cmd-shift-o", AddPdf, None),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("cmd-shift-s", SaveAs, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-z", Undo, Some(WINDOW)),
        KeyBinding::new("cmd-shift-z", Redo, Some(WINDOW)),
        KeyBinding::new("cmd-a", SelectAll, Some(WINDOW)),
        KeyBinding::new("cmd-l", RotateLeft, None),
        KeyBinding::new("cmd-r", RotateRight, None),
        KeyBinding::new("backspace", DeletePages, Some(PAGE_LIST)),
        KeyBinding::new("delete", DeletePages, Some(PAGE_LIST)),
        KeyBinding::new("left", PreviousPage, Some(PAGE_LIST)),
        KeyBinding::new("right", NextPage, Some(PAGE_LIST)),
        KeyBinding::new("up", PageAbove, Some(PAGE_LIST)),
        KeyBinding::new("down", PageBelow, Some(PAGE_LIST)),
        KeyBinding::new("backspace", DeleteBoxes, Some(PAGES)),
        KeyBinding::new("delete", DeleteBoxes, Some(PAGES)),
        KeyBinding::new("escape", LetGo, Some(NOT_TYPING)),
        KeyBinding::new("t", AddText, Some(NOT_TYPING)),
        KeyBinding::new("h", Highlight, Some(NOT_TYPING)),
        KeyBinding::new("d", Draw, Some(NOT_TYPING)),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomToFit, None),
        KeyBinding::new("cmd-b", Bold, None),
        KeyBinding::new("cmd-i", Italic, None),
        KeyBinding::new("cmd-shift-.", Larger, None),
        KeyBinding::new("cmd-shift-,", Smaller, None),
        KeyBinding::new("tab", UseSize, Some(SIZE)),
        KeyBinding::new("shift-tab", UseSize, Some(SIZE)),
        KeyBinding::new("escape", LeaveSize, Some(SIZE)),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
}

pub fn set_menus(cx: &mut App) {
    let line = MenuItem::separator;
    cx.set_menus([
        Menu::new("PDF Rust").items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            line(),
            MenuItem::action("Hide PDF Rust", Hide),
            MenuItem::action("Hide Others", HideOthers),
            line(),
            MenuItem::action("Quit PDF Rust", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open…", Open),
            MenuItem::action("Add PDF…", AddPdf),
            line(),
            MenuItem::action("Close", CloseWindow),
            MenuItem::action("Save", Save),
            MenuItem::action("Save As…", SaveAs),
            MenuItem::action("Save Smaller File…", SaveSmaller),
            MenuItem::action("Save with Password…", SaveLocked),
            MenuItem::action("Save Selected Pages As…", SaveSelectedPages),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            line(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            line(),
            MenuItem::action("Rotate Left", RotateLeft),
            MenuItem::action("Rotate Right", RotateRight),
            MenuItem::action("Delete Pages", DeletePages),
        ]),
        Menu::new("Tools").items([
            MenuItem::action("Edit Text", EditText),
            MenuItem::action("Add Text", AddText),
            MenuItem::action("Add Image…", AddImage),
            MenuItem::action("Sign…", Sign),
            MenuItem::action("Highlight", Highlight),
            MenuItem::action("Draw", Draw),
        ]),
        Menu::new("Format").items([
            MenuItem::action("Bold", Bold),
            MenuItem::action("Italic", Italic),
            line(),
            MenuItem::action("Larger", Larger),
            MenuItem::action("Smaller", Smaller),
        ]),
        Menu::new("View").items([
            MenuItem::action("Zoom In", ZoomIn),
            MenuItem::action("Zoom Out", ZoomOut),
            MenuItem::action("Fit Width", ZoomToFit),
        ]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize)]),
    ]);
}
