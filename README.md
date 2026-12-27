# pdf-rust

A fast PDF editor for the Mac, written in Rust. Everything happens on your own computer and nothing is uploaded.

## What works so far

- **Merge:** drop PDFs onto the window, drag their pages into order, turn or delete them, and save the result or just the selected pages as a new PDF.
- **Edit text that's already in a PDF:** click it and type. A line grows instead of breaking onto a second row, and a paragraph wraps at a width you can drag. Font, size, colour and alignment are in the bar above the page.
- **Add text:** pick "Add text" (or press T), then click where it should go, or drag out a box that wraps at that width. The next box starts in the style you used last.
- Undo and redo for everything.

Images, signatures, highlights, smaller files and passwords come next. The [design](docs/superpowers/specs/2026-12-27-pdf-editor-design.md) has the details.

## Build it

You need Rust 1.101 or newer and Apple's command line tools (`xcode-select --install`).

```bash
zsh scripts/bundle.sh
open "target/PDF Rust.app"
```
