//! Damaged files may be refused or look wrong, but they must never take the app down with them.
//! Drawing is the one step that may take forever. The app stops waiting for it after a while.

mod common;

use common::{Dice, PdfBuilder, simple};
use pdf_core::{Document, Edit, Page, PageFonts, Source, TextBox, draw, to_bytes};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Changes, removes, repeats or swaps a few pieces of a file.
fn damage(bytes: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..1 + dice.roll(6) {
        if out.len() < 2 {
            return out;
        }
        let at = dice.roll(out.len());
        let len = 1 + dice.roll(24).min(out.len() - at - 1);
        match dice.roll(6) {
            0 => out[at] = dice.roll(256) as u8,
            1 => drop(out.drain(at..at + len)),
            2 => out.truncate(at.max(20)),
            3 => {
                let piece = out[at..at + len].to_vec();
                let to = dice.roll(out.len());
                out.splice(to..to, piece);
            }
            // Numbers matter most: sizes, positions and references to other objects.
            _ => {
                if let Some(n) = out[at..].iter().position(u8::is_ascii_digit) {
                    let big = [&b"99999999999"[..], b"-1", b"0", b"4294967296", b"7"][dice.roll(5)];
                    out.splice(at + n..at + n + 1, big.iter().copied());
                }
            }
        }
    }
    out
}

/// What a worker is doing, so that the test can tell when it's stuck.
struct Busy {
    step: &'static str,
    since: Instant,
    bytes: Vec<u8>,
}

const LIMIT: Duration = Duration::from_secs(5);

fn keep(name: &str, bytes: &[u8]) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Set DAMAGE to try more copies than the usual few.
#[test]
fn damaged_files_never_crash_or_hang() {
    let files = [
        simple("Damaged", 2),
        PdfBuilder::new().font("F1", "Helvetica").page(300., 200., "BT /F1 12 Tf 20 100 Td (Hello) Tj ET").build(),
        include_bytes!("files/chrome-ticket.pdf").to_vec(),
        include_bytes!("files/chrome-letter.pdf").to_vec(),
    ];
    let rounds: usize = std::env::var("DAMAGE").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let busy = files.each_ref().map(|_| Mutex::new(None::<Busy>));
    let finished = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for (n, (file, busy)) in files.iter().zip(&busy).enumerate() {
            let finished = &finished;
            scope.spawn(move || {
                let mut dice = Dice(0x9E3779B97F4A7C15 ^ (n as u64 + 1));
                let (mut opened, mut drawn, mut edited) = (0, 0, 0);
                for round in 0..rounds {
                    let damaged = damage(file, &mut dice);
                    let step = |step| {
                        *busy.lock().unwrap() = Some(Busy { step, since: Instant::now(), bytes: damaged.clone() });
                    };
                    // The thread stays behind if it's stuck, as it would in the app.
                    let can_draw = |page: &Arc<Page>| {
                        *busy.lock().unwrap() = None;
                        let (page, (done, wait)) = (page.clone(), mpsc::channel());
                        std::thread::spawn(move || {
                            // Looking for the text comes with the same risk.
                            page.source.page_text(page.index);
                            done.send(draw(&page, 0.5, None).is_ok())
                        });
                        wait.recv_timeout(LIMIT) == Ok(true)
                    };
                    let what = AssertUnwindSafe(|| {
                        step("open");
                        let Ok(source) = Source::from_bytes("damaged.pdf", damaged.clone(), None) else { return };
                        opened += 1;
                        let mut document = Document::default();
                        document.insert(0, &source);
                        let good: Vec<_> = document.pages.iter().filter(|p| can_draw(p)).map(|p| p.id).collect();
                        drawn += good.len();
                        if good.contains(&document.pages[0].id) {
                            step("edit");
                            let fonts = PageFonts::new(&source, 0);
                            let boxes = fonts.text().blocks();
                            if !boxes.is_empty() {
                                let mut b = TextBox::from_block(fonts.text(), &boxes[dice.roll(boxes.len())]);
                                let at = dice.roll(b.chars.len() + 1);
                                fonts.type_in(&mut b, at..at, "12 Ő", None);
                                document.set_edit(good[0], None, Some(Edit::Text(b)));
                                edited += usize::from(can_draw(&document.pages[0]));
                            }
                        }
                        step("save");
                        let _ = to_bytes(&document);
                    });
                    if catch_unwind(what).is_err() {
                        println!(
                            "file {n}, round {round} crashed: {}",
                            keep(&format!("crash-{n}-{round}.pdf"), &damaged).display()
                        );
                        std::process::exit(1);
                    }
                }
                *busy.lock().unwrap() = None;
                finished.fetch_add(1, Ordering::Relaxed);
                println!("file {n}: {rounds} damaged copies, {opened} opened, {drawn} pages drawn, {edited} edited");
            });
        }
        while finished.load(Ordering::Relaxed) < files.len() {
            std::thread::sleep(Duration::from_millis(20));
            for (n, busy) in busy.iter().enumerate() {
                if let Some(b) = &*busy.lock().unwrap()
                    && b.since.elapsed() > LIMIT
                {
                    println!(
                        "file {n}: {} hangs: {}",
                        b.step,
                        keep(&format!("hang-{}-{n}.pdf", b.step), &b.bytes).display()
                    );
                    std::process::exit(1);
                }
            }
        }
    });
}
