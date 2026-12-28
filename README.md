# pdf-rust

A fast PDF editor for the Mac, written in Rust. Everything happens on your own computer and nothing is uploaded.

## What it does

- **Merge:** drop PDFs onto the window, drag their pages into order, turn or delete them, and save the result or just the selected pages as a new PDF.
- **Edit text that's already in a PDF:** click it and type. A line grows instead of breaking onto a second row, and a paragraph wraps at a width you can drag. Font, size, colour and alignment are in the bar above the page.
- **Add text:** pick "Add text" (or press T), then click where it should go, or drag out a box that wraps at that width. The next box starts in the style you used last.
- **Images:** drop a PNG or JPEG onto a page, or pick "Image". Move it, and drag a corner to resize it.
- **Sign:** draw your signature or import a photo of it, which loses its paper. It's kept on your Mac for the next time.
- **Highlight and draw:** drag over words to mark them (H), or draw by hand (D), in the colours and thickness you like.
- **Make a file smaller:** click the arrow beside the save button. There are three levels, and you see the size of each before you save. Only pictures change.
- **Passwords:** save a file so that it only opens with a password (AES-256). If a file already had one, the app asks whether to keep it.
- Undo and redo for everything.

The [design](docs/superpowers/specs/2026-12-27-pdf-editor-design.md) has the details, and [decisions and known gaps](docs/decisions.md) says what was chosen on the way and what's missing.

## Build it

You need Rust 1.101 or newer and Apple's command line tools (`xcode-select --install`).

```bash
zsh scripts/bundle.sh
open "target/PDF Rust.app"
```

You can copy the app to your Applications folder. After that, `cargo clean` frees the several gigabytes that building needs.

## Where it stands

Parked on 28 December 2026. The app does everything in the design. What's missing and what hasn't been tried yet is at the end of [decisions and known gaps](docs/decisions.md#known-gaps).

To go on with it, start with `cargo test --workspace`. Many of the tests also check real files, if there are any: put PDFs into `samples/`, or their paths into `samples/list.txt`, one per line. Git ignores that folder, so your files stay with you.
