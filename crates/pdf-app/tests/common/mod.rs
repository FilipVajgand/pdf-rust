//! Drives the real window without showing it: real fonts, real drawing, simulated mouse and keys.
#![allow(dead_code)]

#[path = "../../../pdf-core/tests/common/mod.rs"]
pub mod pdf;

use futures::channel::oneshot;
use gpui::*;
use gpui_component::WindowExt;
use pdf::PdfBuilder;
use pdf_app::{Notice, PageView, Project, SaveHow, TextEditor, Workspace};
use pdf_core::{Edit, Item, PageId, PageText, Source, TextBox, kurbo};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

/// Stands in for the Mac's own window that asks where to save.
pub type SaveDialog = oneshot::Sender<Result<Option<PathBuf>>>;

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
struct Asked {
    now: Option<Entity<Question>>,
    /// How many there were so far.
    count: usize,
}

impl Global for Asked {}

/// What the app told you while you were editing.
#[derive(Default)]
struct Told(Vec<String>);

impl Global for Told {}

pub const NONE: Modifiers = Modifiers { control: false, alt: false, shift: false, platform: false, function: false };

/// Writes a file into this test's own folder.
pub fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let test = std::thread::current().name().unwrap_or("test").replace("::", "-");
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("app").join(test);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), bytes).unwrap();
    folder.join(name)
}

pub fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pdf-core/tests/files").join(name)
}

pub fn page(content: &str) -> PathBuf {
    let b = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Helvetica-Bold");
    file("page.pdf", &b.page(400.0, 300.0, content).build())
}

pub fn at(x: f64, y: f64, text: &str) -> String {
    format!("BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n")
}

pub const RED: [u8; 3] = [255, 0, 0];
pub const BLUE: [u8; 3] = [0, 0, 255];

/// A picture in one colour. The name says which kind of file it is.
pub fn picture(name: &str, width: u32, height: u32, [r, g, b]: [u8; 3]) -> PathBuf {
    png(name, image::RgbaImage::from_pixel(width, height, [r, g, b, 255].into()))
}

pub fn png(name: &str, image: image::RgbaImage) -> PathBuf {
    let image = image::DynamicImage::from(image);
    let is_photo = name.ends_with(".jpg");
    let mut out = std::io::Cursor::new(vec![]);
    let (image, format) = match is_photo {
        true => (image.to_rgb8().into(), image::ImageFormat::Jpeg),
        false => (image, image::ImageFormat::Png),
    };
    image.write_to(&mut out, format).unwrap();
    file(name, out.get_ref())
}

/// The middle of a tool's button at the top, in a window that's 1100 wide.
pub fn tool(name: &str) -> Point<Pixels> {
    let x = match name {
        "edit" => 44.,
        "add" => 136.,
        "image" => 197.,
        "sign" => 261.,
        "highlight" => 338.,
        "draw" => 424.,
        _ => panic!("no {name:?}"),
    };
    point(px(231. + x), px(26.))
}

pub fn lines(x: f64, top: f64, texts: &[&str]) -> String {
    texts.iter().enumerate().map(|(i, text)| at(x, top - 14.0 * i as f64, text)).collect()
}

pub const PARAGRAPH: [&str; 3] = ["Please arrive at the airport at", "least two hours before your", "flight leaves."];

pub fn is_near(a: Pixels, b: Pixels, off: f32) -> bool {
    f32::from(a - b).abs() < off
}

/// The middle of a control in the bar above the page.
pub fn bar(control: &str) -> Point<Pixels> {
    let x = match control {
        "font" => 100.,
        "smaller" => 214.,
        "size" => 250.,
        "larger" => 286.,
        "bold" => 322.,
        "italic" => 350.,
        "color" => 386.,
        "left" => 422.,
        "center" => 450.,
        "right" => 478.,
        "justify" => 506.,
        _ => panic!("no {control:?}"),
    };
    point(px(219. + x), px(52. + 20.))
}

/// The fonts that a word is written with in the saved file.
pub fn fonts_of(s: &mut Screen, word: &str) -> Vec<String> {
    let t = s.saved(0);
    let boxes: Vec<TextBox> = t.blocks().iter().map(|b| TextBox::from_block(&t, b)).collect();
    let b = boxes.iter().find(|b| b.text().contains(word)).unwrap();
    let start = b.text()[..b.text().find(word).unwrap()].chars().count();
    let chars = &b.chars[start..start + word.chars().count()];
    let mut fonts: Vec<String> =
        chars.iter().filter_map(|c| c.was?.letter).map(|l| t.fonts[t.letters[l].font].name.clone()).collect();
    fonts.dedup();
    fonts
}

impl Screen {
    pub fn new(files: &[PathBuf]) -> Self {
        Self::sized(files, size(px(1100.), px(760.)))
    }

    pub fn sized(files: &[PathBuf], window: Size<Pixels>) -> Self {
        let text = Arc::new(gpui_platform_apple::AppleTextSystem::new());
        let renderer = gpui_platform::current_headless_renderer;
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(pdf_app::Assets), renderer);
        cx.update(pdf_app::init);
        cx.update(|cx| {
            cx.set_global(Asked::default());
            cx.set_global(Told::default());
            cx.set_prompt_builder(|_, message, detail, answers, handle, window, cx| {
                let text = [message, detail.unwrap_or_default()].join("\n").trim().to_owned();
                let answers = answers.iter().map(|a| a.label().to_string()).collect();
                let question = cx.new(|cx| Question { text, answers, focus: cx.focus_handle() });
                let asked = cx.global_mut::<Asked>();
                (asked.now, asked.count) = (Some(question.clone()), asked.count + 1);
                handle.with_view(question, window, cx)
            });
        });
        let (files, mut workspace) = (files.to_vec(), None);
        let window = cx
            .open_window(window, |window, cx| {
                let view = Workspace::open(files, window, cx);
                workspace = Some(view.clone());
                pdf_app::root(view, window, cx)
            })
            .unwrap();
        let workspace = workspace.unwrap();
        cx.update(|cx| {
            let view = workspace.read(cx).view.clone();
            cx.subscribe(&view, |_, notice: &Notice, cx| cx.global_mut::<Told>().0.push(notice.text.to_string()))
                .detach();
        });
        let mut screen = Self { cx, window: window.into(), workspace };
        screen.settle();
        // Only the window in front hears of the keyboard going from one thing to another.
        screen.cx.update_window(screen.window, |_, window, _| window.activate_window()).unwrap();
        screen.settle();
        screen
    }

    /// Makes the window larger or smaller.
    pub fn resize(&mut self, width: f32, height: f32) {
        let change = |_: AnyView, window: &mut Window, _: &mut App| {
            window.resize(size(px(width), px(height)));
            window.scale_factor()
        };
        let scale = self.cx.update_window(self.window, change).unwrap();
        // The stand-in for a real window only hears of its size this way.
        self.cx.simulate_window_scale_factor_change(self.window, scale);
        self.settle();
    }

    /// What's in the middle of the pages: which page, counted from 1, and where on it in the PDF's own coordinates.
    pub fn middle(&mut self) -> (usize, kurbo::Point) {
        let size = self.cx.update_window(self.window, |_, window, _| window.viewport_size()).unwrap();
        let middle = point((px(219.) + size.width) / 2., (px(52.) + size.height) / 2.);
        let (page, at) = self.view(|v, cx| v.page_at(middle, cx)).expect("a page is in the middle");
        (self.project(|p, _| p.document().pages.iter().position(|p| p.id == page)).unwrap() + 1, at)
    }

    /// Switches to the dark look.
    pub fn dark(&mut self) {
        self.cx.update(|cx| {
            gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);
            pdf_app::match_controls(cx);
        });
        self.settle();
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
        self.send_now(event.to_platform_input());
        self.settle();
    }

    /// The same, but it doesn't wait for anything that this starts.
    pub fn send_now(&mut self, event: PlatformInput) {
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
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

    pub fn right_click(&mut self, position: Point<Pixels>) {
        let (button, modifiers) = (MouseButton::Right, Modifiers::default());
        self.move_to(position, None);
        self.send(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false });
        self.send(MouseUpEvent { button, position, modifiers, click_count: 1 });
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
            let keystroke = Keystroke::parse(key).expect("a valid shortcut");
            let key = keystroke.clone();
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            self.settle();
            // Boxes and buttons react when the key comes up again. The Mac doesn't tell with ⌘ held down.
            if !keystroke.modifiers.platform {
                let up = KeyUpEvent { keystroke }.to_platform_input();
                let _ = self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(up, cx));
                self.settle();
            }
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

    /// Scrolls so that some words are around this place in the window.
    pub fn scroll_to(&mut self, words: &str, place: Point<Pixels>) {
        let way = place - self.find(0, words).center();
        self.scroll(self.pages().center(), way.x.into(), way.y.into(), NONE);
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
        self.cx.update(|cx| cx.global::<Asked>().now.clone().map(|q| q.read(cx).text.clone()))
    }

    /// How many questions there were so far.
    pub fn questions(&mut self) -> usize {
        self.cx.update(|cx| cx.global::<Asked>().count)
    }

    pub fn answer(&mut self, answer: &str) {
        self.reply(answer);
        self.settle();
    }

    /// Leaves a question open, so that another window can ask something.
    pub fn set_aside(&mut self) -> Entity<Question> {
        self.cx.update(|cx| cx.global_mut::<Asked>().now.take()).expect("there is a question")
    }

    pub fn come_back_to(&mut self, question: Entity<Question>) {
        self.cx.update(|cx| cx.global_mut::<Asked>().now = Some(question));
    }

    /// Answers without waiting for what comes next.
    pub fn reply(&mut self, answer: &str) {
        self.cx.update(|cx| {
            let question = cx.global_mut::<Asked>().now.take().expect("there is a question");
            question.update(cx, |q, cx| {
                let index = q.answers.iter().position(|a| a == answer);
                cx.emit(PromptResponse(index.unwrap_or_else(|| panic!("no {answer:?} in {:?}", q.answers))));
            });
        });
    }

    /// Answers the save dialog with this path, and returns what the app suggested once it has asked.
    pub fn save_to(&mut self, path: Option<PathBuf>) -> Rc<RefCell<Option<PathBuf>>> {
        let suggested = Rc::new(RefCell::new(None));
        let seen = suggested.clone();
        self.when_asked_where(move |path_suggested, dialog| {
            *seen.borrow_mut() = Some(path_suggested);
            let _ = dialog.send(Ok(path.clone()));
        });
        suggested
    }

    /// Lets the save dialogs stay open. They're all in the list, and wait for an answer.
    pub fn save_later(&mut self) -> Rc<RefCell<Vec<SaveDialog>>> {
        let open = Rc::new(RefCell::new(vec![]));
        let all = open.clone();
        self.when_asked_where(move |_, dialog| all.borrow_mut().push(dialog));
        open
    }

    fn when_asked_where(&mut self, asked: impl Fn(PathBuf, SaveDialog) + 'static) {
        let ask = move |folder: &Path, name: &str| {
            let (dialog, answer) = oneshot::channel();
            asked(folder.join(name), dialog);
            answer
        };
        self.cx.update(|cx| cx.set_global(pdf_app::AskWhere(Box::new(ask))));
    }

    /// Answers the next dialogs that ask for files with these.
    pub fn choose_files(&mut self, files: Vec<PathBuf>) {
        self.cx.update(|cx| cx.set_global(pdf_app::AskWhich(Box::new(move || files.clone()))));
    }

    pub fn here(&self) -> (AnyWindowHandle, Entity<Workspace>) {
        (self.window, self.workspace.clone())
    }

    /// How many windows there are, and which one is in front.
    pub fn windows(&mut self) -> (usize, Option<AnyWindowHandle>) {
        self.cx.update(|cx| (cx.windows().len(), cx.active_window()))
    }

    /// Opens a file like the Finder does. There's a new window for it, or not.
    pub fn open_file(&mut self, file: PathBuf) {
        self.cx.update(|cx| pdf_app::open_files(&[file], cx));
        self.settle();
    }

    /// Brings a window to the front.
    pub fn activate(&mut self, window: &(AnyWindowHandle, Entity<Workspace>)) {
        self.cx.update_window(window.0, |_, window, _| window.activate_window()).unwrap();
        self.settle();
    }

    /// From now on, everything is about this window.
    pub fn go_to(&mut self, window: &(AnyWindowHandle, Entity<Workspace>)) {
        (self.window, self.workspace) = window.clone();
    }

    /// Opens a file like the Finder does, in a window of its own, and goes there.
    pub fn open_window(&mut self, file: PathBuf) -> (AnyWindowHandle, Entity<Workspace>) {
        let before = self.cx.update(|cx| cx.windows());
        self.cx.update(|cx| pdf_app::open_files(&[file], cx));
        self.settle();
        let now = self.cx.update(|cx| cx.windows());
        let window = now.into_iter().find(|window| !before.contains(window)).expect("there's a new window");
        let workspace = self.cx.update_window(window, |root, _, cx| {
            let root = root.downcast::<gpui_component::Root>().unwrap();
            root.read(cx).view().clone().downcast::<Workspace>().unwrap()
        });
        self.go_to(&(window, workspace.unwrap()));
        self.here()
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

    // Pictures and drawings

    /// What was put on a page.
    pub fn items(&mut self, index: usize) -> Vec<Item> {
        self.project(|p, _| {
            let edits = p.document().pages[index].edits().iter();
            edits.filter_map(|edit| if let Edit::Item(item) = &**edit { Some(item.clone()) } else { None }).collect()
        })
    }

    /// Where one of them is in the window.
    pub fn place(&mut self, index: usize, n: usize) -> Bounds<Pixels> {
        let (id, item) = (self.page_id(index), self.items(index)[n].clone());
        let corner = |s: &mut Self, at: kurbo::Point| {
            s.view(|v, cx| v.position_of(id, item.frame * at, cx)).expect("the page is laid out")
        };
        let (a, b) = (corner(self, kurbo::Point::ZERO), corner(self, item.size.to_vec2().to_point()));
        Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y)))
    }

    /// Whether one is picked up. It has an outline then.
    pub fn is_holding(&mut self) -> bool {
        self.view(|v, _| v.held().is_some())
    }

    /// What a page looks like in the saved file.
    pub fn saved_picture(&mut self, index: usize, scale: f32) -> image::RgbaImage {
        let bytes = self.project(|p, _| pdf_core::to_bytes(p.document()).unwrap());
        let mut saved = pdf_core::Document::default();
        saved.insert(0, &Source::from_bytes("saved.pdf", bytes, None).unwrap());
        let mut b = pdf_core::draw(&saved.pages[index], scale, None).unwrap();
        b.bgra.chunks_mut(4).for_each(|p| p.swap(0, 2));
        image::RgbaImage::from_raw(b.width, b.height, b.bgra).unwrap()
    }

    // Editing text

    pub fn editor<R>(&mut self, f: impl FnOnce(&mut TextEditor, &mut Window, &mut Context<TextEditor>) -> R) -> R {
        let workspace = self.workspace.clone();
        let editor = self.cx.update(|cx| workspace.read(cx).view.read(cx).editor().cloned());
        let editor = editor.expect("a text box is being edited");
        self.cx.update_window(self.window, |_, window, cx| editor.update(cx, |e, cx| f(e, window, cx))).unwrap()
    }

    pub fn workspace_update(&mut self, f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)) {
        let workspace = self.workspace.clone();
        self.cx.update_window(self.window, |_, window, cx| workspace.update(cx, |w, cx| f(w, window, cx))).unwrap();
        self.settle();
    }

    /// What the dialog about saving shows, if it's there.
    pub fn how<R>(&mut self, f: impl FnOnce(&SaveHow, &App) -> R) -> Option<R> {
        let mut found = None;
        self.workspace_update(|w, _, cx| found = w.asking_how.upgrade().map(|how| f(how.read(cx), cx)));
        found
    }

    /// Whether a dialog is open, even one that the app has forgotten about.
    pub fn has_dialog(&mut self) -> bool {
        self.cx.update_window(self.window, |_, window, cx| window.has_active_dialog(cx)).unwrap()
    }

    pub fn focused(&mut self) -> FocusHandle {
        self.cx.update_window(self.window, |_, window, cx| window.focused(cx)).unwrap().expect("something is focused")
    }

    pub fn focus(&mut self, on: &FocusHandle) {
        self.cx.update_window(self.window, |_, window, cx| window.focus(on, cx)).unwrap();
        self.settle();
    }

    /// Does what a menu item does.
    pub fn act(&mut self, action: impl Action) {
        self.start(action);
        self.settle();
    }

    /// The same, but it doesn't wait for anything that this starts.
    pub fn start(&mut self, action: impl Action) {
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_action(Box::new(action), cx)).unwrap();
    }

    /// Lets one piece of the work that's waiting run, picked at random. Returns whether there was any.
    pub fn step(&mut self) -> bool {
        self.cx.background_executor().tick()
    }

    /// How much is waiting to be done in the background.
    pub fn in_background(&self) -> usize {
        self.cx.background_executor().dispatcher().as_test().unwrap().scheduler().pending_task_counts().1
    }

    /// Lets time pass without doing any of the work that's waiting.
    pub fn let_time_pass_meanwhile(&mut self, seconds: f32) {
        let dispatcher = self.cx.background_executor().dispatcher().clone();
        dispatcher.as_test().unwrap().scheduler().clock().advance(std::time::Duration::from_secs_f32(seconds));
    }

    /// Turns the first page, without waiting for anything.
    pub fn turn(&mut self) {
        let id = self.page_id(0);
        self.change(|p, cx| {
            p.select(vec![id], cx);
            p.rotate(1, cx);
        });
    }

    /// Changes the document, without waiting for anything.
    pub fn change(&mut self, f: impl FnOnce(&mut Project, &mut Context<Project>)) {
        let workspace = self.workspace.clone();
        self.cx.update(|cx| workspace.read(cx).project.clone().update(cx, f));
    }

    pub fn is_editing(&mut self) -> bool {
        self.view(|v, _| v.editor().is_some())
    }

    /// What's selected in the text.
    pub fn selected_text(&mut self) -> String {
        self.editor(|e, _, _| e.text().text_of(e.selected()))
    }

    /// The text in front of the caret and after it.
    pub fn around_caret(&mut self) -> (String, String) {
        self.editor(|e, _, _| {
            let (b, at) = (e.text(), e.caret().index);
            (b.text_of(0..at), b.text_of(at..b.chars.len()))
        })
    }

    /// Everything the app told you so far.
    pub fn told(&mut self) -> Vec<String> {
        self.cx.update(|cx| cx.global::<Told>().0.clone())
    }

    /// How many notices are in the window.
    pub fn notices(&mut self) -> usize {
        self.cx.update_window(self.window, |_, window, cx| window.notifications(cx).len()).unwrap()
    }

    /// A page as it would be saved right now.
    pub fn saved(&mut self, index: usize) -> Arc<PageText> {
        let document = self.project(|p, _| p.document().clone());
        let bytes = pdf_core::to_bytes(&document).unwrap();
        Source::from_bytes("saved.pdf", bytes, None).unwrap().page_text(index)
    }

    /// The text boxes that this would be saved with.
    pub fn boxes(&mut self, index: usize) -> Vec<TextBox> {
        let t = self.saved(index);
        t.blocks().iter().map(|b| TextBox::from_block(&t, b)).collect()
    }

    /// Their lines.
    pub fn lines(&mut self, index: usize) -> Vec<String> {
        let line = |b: &TextBox, n: usize| {
            let on_line = |c: &&pdf_core::Char| c.was.is_some_and(|w| w.line == n);
            b.chars.iter().filter(on_line).map(|c| c.text.as_str()).collect::<String>().trim_end().to_owned()
        };
        let boxes = self.boxes(index);
        boxes.iter().flat_map(|b| (0..b.from.as_ref().unwrap().lines.len()).map(move |n| line(b, n))).collect()
    }

    /// Where some words on a page are in the window.
    pub fn find(&mut self, index: usize, words: &str) -> Bounds<Pixels> {
        let (t, id) = (self.saved(index), self.page_id(index));
        let boxes: Vec<TextBox> = t.blocks().iter().map(|b| TextBox::from_block(&t, b)).collect();
        let place = |b: &TextBox| {
            let text: String = b.chars.iter().map(|c| c.text.as_str()).collect();
            let start = text[..text.find(words)?].chars().count();
            Some(b.chars[start..start + words.chars().count()].to_vec())
        };
        let found = boxes
            .iter()
            .find_map(place)
            .unwrap_or_else(|| panic!("{words:?} isn't in {:?}", boxes.iter().map(TextBox::text).collect::<Vec<_>>()));
        let letters = found.iter().filter_map(|c| c.was?.letter);
        let corners: Vec<Point<Pixels>> = self.view(|v, cx| {
            let corner = |p: kurbo::Point| v.position_of(id, p, cx).expect("the page is laid out");
            let corners = |l: &pdf_core::Letter| {
                let a = l.area();
                [(a.x0, a.y0), (a.x1, a.y0), (a.x1, a.y1), (a.x0, a.y1)].map(|p| l.matrix * kurbo::Point::from(p))
            };
            letters.flat_map(|l| corners(&t.letters[l])).map(corner).collect()
        });
        let (xs, ys): (Vec<Pixels>, Vec<Pixels>) = corners.iter().map(|p| (p.x, p.y)).unzip();
        let ends = |v: &[Pixels]| {
            (*v.iter().min_by(|a, b| a.partial_cmp(b).unwrap()).unwrap(), v.iter().fold(v[0], |a, b| a.max(*b)))
        };
        let ((left, right), (top, bottom)) = (ends(&xs), ends(&ys));
        Bounds::from_corners(point(left, top), point(right, bottom))
    }

    /// Clicks just before the end of some words, which puts the caret behind them.
    pub fn click_after(&mut self, words: &str) {
        let at = self.find(0, words);
        self.click(point(at.right() - px(1.), at.center().y));
    }

    /// The handle on the right or left side of the box that's being edited.
    pub fn handle(&mut self, right: bool) -> Point<Pixels> {
        self.editor(|e, _, _| e.handle(right))
    }

    pub fn outline(&mut self) -> Bounds<Pixels> {
        self.editor(|e, _, _| e.box_bounds())
    }

    pub fn copied(&mut self) -> Option<String> {
        self.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
    }

    /// Puts a new text box on a page.
    pub fn add_text(&mut self, index: usize, at: Point<Pixels>) {
        let (page, at) = self.view(|v, cx| v.page_at(at, cx)).expect("a page is there");
        assert_eq!(page, self.page_id(index));
        self.workspace_update(|w, window, cx| w.view.update(cx, |v, cx| v.add_text(page, at, None, window, cx)));
    }

    pub fn caret(&mut self) -> Bounds<Pixels> {
        self.editor(|e, _, _| e.caret_bounds())
    }

    /// The part of the window that shows the pages.
    pub fn pages(&self) -> Bounds<Pixels> {
        Bounds::from_corners(point(px(219.), px(52.)), point(px(1100.), px(760.)))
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
