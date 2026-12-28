//! The window of the PDF editor.

mod actions;
mod dialogs;
mod editor;
mod format_bar;
mod kept;
mod look;
mod mac;
mod page_view;
mod project;
mod raster;
mod save_how;
mod saving;
mod shapes;
mod sidebar;
mod sign;
mod signatures;
mod workspace;

pub use actions::*;
pub use dialogs::{AskWhere, AskWhich};
pub use editor::{Notice, TextEditor};
pub use kept::keep_in;
pub use look::match_controls;
pub use mac::may_end;
pub use page_view::{PageView, Tool};
pub use project::Project;
pub use save_how::SaveHow;
pub use sidebar::Sidebar;
pub use workspace::{Workspace, open_files};

use futures::{StreamExt, channel::mpsc};
use gpui::*;
use gpui_component::{Root, TitleBar};
use std::{borrow::Cow, path::PathBuf};

/// macOS's own allocator keeps freed blocks for later. Those that large photos leave behind add up to gigabytes.
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

gpui_kit_assets::icon_assets!(
    Icons,
    [
        Bold,
        FileOutput,
        Highlighter,
        Image,
        Italic,
        Pencil,
        RotateCcw,
        RotateCw,
        Signature,
        TextAlignCenter,
        TextAlignEnd,
        TextAlignJustify,
        TextAlignStart,
        TextCursor,
        Trash,
        Type
    ]
);

/// The app's icons and those of the standard controls.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Icons.load(path)? {
            None => gpui_kit_assets::Assets.load(path),
            icon => Ok(icon),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok([Icons.list(path)?, gpui_kit_assets::Assets.list(path)?].concat())
    }
}

/// Prepares controls, colours and shortcuts. Call once, before opening a window.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
    actions::bind_keys(cx);
    cx.on_action(|_: &Open, cx| workspace::choose_and_open(cx));
    cx.on_action(|_: &Quit, cx| saving::quit(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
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
    // Each new window sits a little lower and further right, so the ones below stay reachable.
    let step = px(24. * (cx.windows().len() % 8) as f32);
    let mut bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
    bounds.origin += point(step, step);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(680.), px(420.))),
        titlebar: Some(TitlebarOptions {
            title: Some("PDF Rust".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(18.), px(18.))),
        }),
        ..TitleBar::window_options()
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
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Finder and the Dock hand over files this way, also while the app is starting.
    let (send, mut from_finder) = mpsc::unbounded::<Vec<String>>();
    let app = gpui_platform::application().with_assets(Assets);
    app.on_open_urls(move |urls| drop(send.unbounded_send(urls)));
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            open_window(vec![], cx);
        }
    });
    app.run(move |cx| {
        init(cx);
        if let Some(home) = std::env::home_dir() {
            keep_in(home.join("Library/Application Support/PDF Rust"), cx);
        }
        actions::set_menus(cx);
        mac::before_quitting(saving::quit, cx);
        let paths = |urls: Vec<String>| -> Vec<PathBuf> {
            urls.iter().filter_map(|u| url::Url::parse(u).ok()?.to_file_path().ok()).collect()
        };
        match from_finder.try_recv() {
            Ok(urls) if files.is_empty() => workspace::open_files(&paths(urls), cx),
            _ => open_window(files, cx),
        }
        cx.spawn(async move |cx| {
            while let Some(urls) = from_finder.next().await {
                cx.update(|cx| {
                    workspace::open_files(&paths(urls), cx);
                    cx.activate(true);
                });
            }
        })
        .detach();
        cx.activate(true);
    });
}
