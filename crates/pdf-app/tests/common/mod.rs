//! Drives the real window without showing it: real fonts, real drawing, simulated mouse and keys.
#![allow(dead_code)]

#[path = "../../../pdf-core/tests/common/mod.rs"]
pub mod pdf;

use gpui::*;
use pdf_app::{PageView, Project, Workspace};
use pdf_core::PageId;
use std::{path::PathBuf, sync::Arc};

pub struct Screen {
    pub cx: HeadlessAppContext,
    pub window: AnyWindowHandle,
    pub workspace: Entity<Workspace>,
}

/// Stands in for the Mac's own question window, so that tests can read and answer it.
pub struct Question {
    pub text: String,
    answers: Vec<String>,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.focus).size_full()
    }
}

#[derive(Default)]
struct Asked(Option<Entity<Question>>);

impl Global for Asked {}

/// Writes a file into this test's own folder.
pub fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let test = std::thread::current().name().unwrap_or("test").replace("::", "-");
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("app").join(test);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), bytes).unwrap();
    folder.join(name)
}

impl Screen {
    pub fn new(files: &[PathBuf]) -> Self {
        let text = Arc::new(gpui_platform_apple::AppleTextSystem::new());
        let renderer = gpui_platform::current_headless_renderer;
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(pdf_app::Assets), renderer);
        cx.update(pdf_app::init);
        cx.update(|cx| {
            cx.set_global(Asked::default());
            cx.set_prompt_builder(|_, message, detail, answers, handle, window, cx| {
                let text = [message, detail.unwrap_or_default()].join("\n").trim().to_owned();
                let answers = answers.iter().map(|a| a.label().to_string()).collect();
                let question = cx.new(|cx| Question { text, answers, focus: cx.focus_handle() });
                cx.set_global(Asked(Some(question.clone())));
                handle.with_view(question, window, cx)
            });
        });
        let (files, mut workspace) = (files.to_vec(), None);
        let window = cx
            .open_window(size(px(1100.), px(760.)), |window, cx| {
                let view = Workspace::open(files, window, cx);
                workspace = Some(view.clone());
                pdf_app::root(view, window, cx)
            })
            .unwrap();
        let mut screen = Self { cx, window: window.into(), workspace: workspace.unwrap() };
        screen.settle();
        screen
    }

    /// Lets everything finish that was started.
    pub fn settle(&mut self) {
        for _ in 0..4 {
            self.cx.run_until_parked();
            let _ = self.cx.update_window(self.window, |_, window, _| window.refresh());
        }
        self.cx.run_until_parked();
    }

    /// Lets time pass, for things that wait a moment.
    pub fn wait(&mut self, seconds: f32) {
        self.cx.advance_clock(std::time::Duration::from_secs_f32(seconds));
        self.settle();
    }

    pub fn send(&mut self, event: impl InputEvent) {
        let event = event.to_platform_input();
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        self.settle();
    }

    pub fn move_to(&mut self, position: Point<Pixels>, pressed_button: Option<MouseButton>) {
        self.send(MouseMoveEvent { position, pressed_button, modifiers: Modifiers::default() });
    }

    pub fn press(&mut self, position: Point<Pixels>, modifiers: Modifiers, click_count: usize) {
        self.move_to(position, None);
        let button = MouseButton::Left;
        self.send(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false });
    }

    pub fn release(&mut self, position: Point<Pixels>, modifiers: Modifiers, click_count: usize) {
        self.send(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count });
    }

    pub fn click(&mut self, at: Point<Pixels>) {
        self.click_with(at, Modifiers::default(), 1);
    }

    pub fn click_with(&mut self, at: Point<Pixels>, modifiers: Modifiers, count: usize) {
        for n in 1..=count {
            self.press(at, modifiers, n);
            self.release(at, modifiers, n);
        }
    }

    pub fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.press(from, Modifiers::default(), 1);
        for step in 1..=4 {
            self.move_to(from + (to - from) * (step as f32 / 4.), Some(MouseButton::Left));
        }
        self.release(to, Modifiers::default(), 1);
    }

    /// Presses shortcuts such as "cmd-z", separated by spaces.
    pub fn keys(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let key = Keystroke::parse(key).expect("a valid shortcut");
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            self.settle();
        }
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let key =
                Keystroke { key: c.to_lowercase().to_string(), key_char: Some(c.to_string()), ..Default::default() };
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            self.settle();
        }
    }

    pub fn scroll(&mut self, position: Point<Pixels>, x: f32, y: f32, modifiers: Modifiers) {
        let delta = ScrollDelta::Pixels(point(px(x), px(y)));
        self.send(ScrollEvent { position, delta, modifiers, ..Default::default() });
    }

    pub fn drop_files(&mut self, files: &[PathBuf], position: Point<Pixels>) {
        let paths = ExternalPaths(files.iter().cloned().collect());
        self.send(FileDropEvent::Entered { position, paths });
        self.send(FileDropEvent::Pending { position });
        self.send(FileDropEvent::Submit { position });
    }

    pub fn shot(&mut self, name: &str) -> image::RgbaImage {
        self.settle();
        let picture = self.cx.capture_screenshot(self.window).unwrap();
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
        std::fs::create_dir_all(&folder).unwrap();
        picture.save(folder.join(format!("{name}.png"))).unwrap();
        picture
    }

    /// The question on screen, if there is one.
    pub fn question(&mut self) -> Option<String> {
        self.cx.update(|cx| cx.global::<Asked>().0.clone().map(|q| q.read(cx).text.clone()))
    }

    pub fn answer(&mut self, answer: &str) {
        self.cx.update(|cx| {
            let question = cx.global_mut::<Asked>().0.take().expect("there is a question");
            question.update(cx, |q, cx| {
                let index = q.answers.iter().position(|a| a == answer);
                cx.emit(PromptResponse(index.unwrap_or_else(|| panic!("no {answer:?} in {:?}", q.answers))));
            });
        });
        self.settle();
    }

    /// Answers the save dialog with this path, and returns what the app suggested once it has asked.
    pub fn save_to(&mut self, path: Option<PathBuf>) -> std::rc::Rc<std::cell::RefCell<Option<PathBuf>>> {
        let suggested = std::rc::Rc::new(std::cell::RefCell::new(None));
        let seen = suggested.clone();
        self.cx.update(|cx| {
            cx.set_global(pdf_app::AskWhere(Box::new(move |folder, name| {
                *seen.borrow_mut() = Some(folder.join(name));
                path.clone()
            })))
        });
        suggested
    }

    pub fn is_open(&mut self) -> bool {
        self.cx.update_window(self.window, |_, _, _| ()).is_ok()
    }

    /// Positions of the selected pages, starting at 1.
    pub fn selected(&mut self) -> Vec<usize> {
        self.project(|p, _| {
            let pages = p.document().pages.iter().enumerate();
            pages.filter(|(_, page)| p.selected().contains(&page.id)).map(|(i, _)| i + 1).collect()
        })
    }

    pub fn project<R>(&mut self, f: impl FnOnce(&Project, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.cx.update(|cx| f(workspace.read(cx).project.read(cx), cx))
    }

    pub fn view<R>(&mut self, f: impl FnOnce(&PageView, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.cx.update(|cx| f(workspace.read(cx).view.read(cx), cx))
    }

    /// Every page as "<file><page>", so the order is easy to read.
    pub fn order(&mut self) -> String {
        self.project(|p, _| {
            let name = |p: &Arc<pdf_core::Page>| format!("{}{}", p.source.name.trim_end_matches(".pdf"), p.index + 1);
            p.document().pages.iter().map(name).collect::<Vec<_>>().join(" ")
        })
    }

    pub fn page_id(&mut self, index: usize) -> PageId {
        self.project(|p, _| p.document().pages[index].id)
    }

    /// Where a page's thumbnail is in the window.
    pub fn thumbnail(&mut self, index: usize) -> Bounds<Pixels> {
        let (id, workspace) = (self.page_id(index), self.workspace.clone());
        self.cx
            .update(|cx| workspace.read(cx).sidebar.read(cx).thumbnail_bounds(id))
            .expect("the thumbnail is on screen")
    }

    /// Where a page is in the window, which may be partly scrolled out of sight.
    pub fn page(&mut self, index: usize) -> Bounds<Pixels> {
        let id = self.page_id(index);
        self.view(|v, cx| v.page_bounds(id, cx)).expect("the page is laid out")
    }
}

/// The colour at a position in the window. Screenshots have two pixels per point.
pub fn color(shot: &image::RgbaImage, at: Point<Pixels>) -> [u8; 3] {
    let p = shot.get_pixel((f32::from(at.x) * 2.) as u32, (f32::from(at.y) * 2.) as u32).0;
    [p[0], p[1], p[2]]
}

pub const CMD: Modifiers = Modifiers { control: false, alt: false, shift: false, platform: true, function: false };
pub const SHIFT: Modifiers = Modifiers { control: false, alt: false, shift: true, platform: false, function: false };
