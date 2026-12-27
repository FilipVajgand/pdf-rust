//! The window of the PDF editor.

mod look;
mod page_view;
mod project;
mod raster;
mod sidebar;
mod workspace;

pub use page_view::PageView;
pub use project::Project;
pub use sidebar::Sidebar;
pub use workspace::Workspace;

use gpui::*;
use gpui_component::Root;
use std::path::PathBuf;

/// Prepares controls, colours and shortcuts. Call once, before opening a window.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
    // Reading the fonts takes a moment, so start before a page needs them.
    cx.background_spawn(async { _ = pdf_core::installed() }).detach();
}

/// Wraps a view in what dialogs and notices need.
pub fn root(view: Entity<Workspace>, window: &mut Window, cx: &mut App) -> Entity<Root> {
    look::apply(window, cx);
    window.observe_window_appearance(look::apply).detach();
    cx.new(|cx| Root::new(view, window, cx))
}

/// Opens a window with these files as one document.
pub fn open_window(files: Vec<PathBuf>, cx: &mut App) {
    let size = size(px(1100.), px(800.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size, cx)),
        window_min_size: Some(gpui::size(px(680.), px(420.))),
        titlebar: Some(TitlebarOptions {
            title: Some("PDF Rust".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(18.), px(18.))),
        }),
        ..gpui_component::TitleBar::window_options()
    };
    let opened = cx.open_window(options, |window, cx| {
        let view = Workspace::open(files, window, cx);
        root(view, window, cx)
    });
    cx.background_spawn(async move {
        if let Err(e) = opened.await {
            eprintln!("The window couldn't be opened: {e}");
        }
    })
    .detach();
}

pub fn run() {
    let files = std::env::args_os().skip(1).map(PathBuf::from).collect();
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(|cx| {
        init(cx);
        open_window(files, cx);
        cx.activate(true);
    });
}
