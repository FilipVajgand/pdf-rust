//! Prints the speed goals of the design next to what this Mac needs:
//! `cargo run --release -p pdf-core --example speed [file.pdf …]`. Takes the test files if none are given.
//! How long the app takes to start can only be seen in the app.

use pdf_core::{Document, Edit, PageFonts, Source, draw, installed, save};
use std::{path::PathBuf, time::Instant};

/// A page that fills the window, on a sharp display.
const SCALE: f32 = 2.7;
/// A page in the list at the side. More than twenty never fit.
const SMALL: f32 = 0.3;
/// How many text boxes of each file are tried.
const BOXES: usize = 20;

struct Goal {
    what: &'static str,
    /// All times are in milliseconds.
    goal: f64,
    times: Vec<f64>,
}

impl Goal {
    fn new(what: &'static str, goal: f64) -> Self {
        Self { what, goal, times: vec![] }
    }

    fn time<R>(&mut self, work: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = work();
        self.times.push(start.elapsed().as_secs_f64() * 1e3);
        result
    }
}

fn main() {
    let mut files: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    if files.is_empty() {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        files = ["chrome-ticket.pdf", "macos-invoice.pdf", "chrome-letter.pdf"].map(|name| folder.join(name)).into();
    }
    // The app does this while it starts.
    installed();
    let mut opening = Goal::new("A dropped file shows its pages", 200.0);
    let mut typing = Goal::new("A typed letter shows", 1000.0 / 30.0);
    let mut dragging = Goal::new("A dragged handle shows", 1000.0 / 30.0);
    let mut saving = Goal::new("All files are saved as one", 500.0);

    let mut all = Document::default();
    for path in &files {
        let source = opening.time(|| {
            let source = Source::open(path, None).expect("the file opens");
            let mut document = Document::default();
            document.insert(0, &source);
            draw(&document.pages[0], SCALE, None).expect("the page can be drawn");
            for page in document.pages.iter().take(20) {
                draw(page, SMALL, None).expect("the page can be drawn");
            }
            source
        });
        let ids = all.insert(all.pages.len(), &source);
        let boxes = (0..ids.len()).flat_map(|index| {
            let boxes = all.pages[all.pages.len() - ids.len() + index].boxes();
            boxes.into_iter().map(move |found| (index, (*found.text).clone()))
        });
        let boxes: Vec<_> = boxes.take(BOXES).collect();
        for (index, mut text) in boxes {
            let mut document = all.only(&[ids[index]]);
            let fonts = PageFonts::new(&source, index);
            let end = text.chars.len();
            document.set_edit(ids[index], None, Some(Edit::Text(text.clone())));
            typing.time(|| {
                fonts.type_in(&mut text, end..end, "e", None);
                document.set_edit(ids[index], Some(0), Some(Edit::Text(text.clone())));
                draw(&document.pages[0], SCALE, None).expect("the page can be drawn");
            });
            dragging.time(|| {
                text.width = Some(text.width.unwrap_or(200.0) * 0.8);
                document.set_edit(ids[index], Some(0), Some(Edit::Text(text)));
                draw(&document.pages[0], SCALE, None).expect("the page can be drawn");
            });
        }
    }
    let path = std::env::temp_dir().join(format!("pdf-rust-speed-{}.pdf", std::process::id()));
    (0..5).for_each(|_| saving.time(|| save(&all, &path).expect("the file can be saved")));
    let _ = std::fs::remove_file(path);

    println!("{:<38}{:>10}{:>12}{:>12}", "", "goal", "usually", "at worst");
    for Goal { what, goal, mut times } in [opening, typing, dragging, saving] {
        times.sort_by(f64::total_cmp);
        if let (Some(usual), Some(worst)) = (times.get(times.len() / 2), times.last()) {
            println!("{what:<38}{goal:>7.0} ms{usual:>9.1} ms{worst:>9.1} ms");
        }
    }
}
