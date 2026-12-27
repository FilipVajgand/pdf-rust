# PDF editor for your Mac: design

2026-12-27. Status: approved 2026-12-27.

## Why

You use ilovepdf.com for every merge, text change and added text box. This app does those jobs on your Mac, opens fast and uploads nothing.

What you asked for:

- It's written in Rust and it's fast.
- It edits text that's already in the PDF, in boxes you can resize. "1 December" becomes "12 December" without breaking onto a second row.
- It adds new text boxes.
- It merges small stacks, such as 2 + 2 pages of flight tickets and then 2 more.

Everything else in this document is my proposal, and you can change any of it.

## What you'll see

### The window

One window per document: pages on the left, the open page in the middle, tools on top. It follows your Mac's light or dark setting.

```
┌──────────────┬───────────────────────────────────────────────────┐
│ outbound.pdf │ Edit text  Add text  Image  Sign  Highlight  Draw │
│  [1] [2]     │                                                   │
│ return.pdf   │                                                   │
│  [3] [4]     │                   the open page                   │
│              │                                                   │
│ + Add PDF    │                                          Save as… │
└──────────────┴───────────────────────────────────────────────────┘
```

### Putting files together

- Drop one or more PDFs on the window. The first drop opens them as one document. Later drops add to it, at the end or between two pages if you drop them there in the page list.
- Drag pages to reorder them. Select one or several to rotate, delete, or save as their own PDF.
- Each page in the list shows which file it came from. Pages keep their own size, and links and bookmarks from each file keep working.
- Opening a PDF from Finder or with File > Open gives it its own window.

### Editing text that's already there

Clicking text puts the cursor in it and shows its box, with a handle on the left and right edges.

```
┌────────────┐              ┌─────────────┐
◁ 1 December ▷   type "2"   ◁ 12 December ▷
└────────────┘              └─────────────┘
```

- **A single line never wraps by itself.** The box widens as you type: to the right for left-aligned text, to the left for right-aligned text such as prices, and both ways for centred text.
- **A paragraph keeps its width** and re-wraps inside its box.
- **Dragging a side handle sets the width**, and the text wraps to fit it. Double-clicking a handle goes back to "as wide as the text needs". Dragging the outline moves the box.
- **Words on the same line move along.** In "Signed on 1 December in Paris", the words after the date shift right.
- **Underlines and links follow their text**, and so do strike-throughs and highlighter marks. Table lines and coloured backgrounds stay where they are.
- **The rest of the page stays put.** If the box grows over other text or past the page edge, its outline turns amber and you decide what to do.
- **The look is kept.** New letters take the font, size, colour and spacing of the text around them. A PDF often holds only the letters it already uses, so one you type may be missing. In that case the word you're typing switches to the same font from your Mac, or else to the closest one, and the app tells you.
- A bar above the page changes font, size, bold, italic, colour and alignment, for the selected words or the whole box.
- Normal Mac editing works: arrow keys, selecting by word or line, copy and paste, accents, undo and redo. Escape selects the box itself, and Backspace then deletes it.
- The app has to guess which letters belong together. When it guesses wrong, right-click offers "Split into lines" and "Join boxes".
- Rotated text, like the stub on a boarding pass, is edited along its own direction.
- Text in filled-in form fields, and in boxes added with Preview or Acrobat, can be edited too. It becomes normal page text when you change it.

Scanned pages, and text that was drawn as shapes, contain no letters to change. The app says so and offers to add text on top.

### Adding text

Pick Add text, then click to start a one-line box that widens as you type, or drag out a box that wraps at that width. It has the same handles and bar as existing text and starts in the style you used last (Arial 12, black, the first time). After saving, you can reopen the file and edit it like any other text.

### Adding other things

Images, a signature (drawn once or imported, then kept on this Mac for reuse), highlights and freehand drawing. You can move, resize and delete them until you close the document. In the saved file they're part of the page, so they look the same everywhere and can't simply be dragged off in Preview.

### Saving

- Save as… suggests a new name. The original is replaced only if you choose it and confirm.
- After that first save, Cmd+S updates the new file.
- Text you replaced is gone from the saved page, including hidden copies of that page's text. Bookmarks, the document title and form values can contain the same words, and those are left alone.
- Save as… can also make the file smaller, with three levels and the resulting size shown first. It can set a password too. If the original had one, the app asks whether to keep it.
- Closing with unsaved changes asks first.

### Locked and signed files

- Some PDFs open without a password but are marked "no changes allowed", which is common for tickets. The app tells you once and lets you continue if you have the right to change the file.
- If a PDF has a digital signature, the app warns that saving changes will break it.

## Speed targets

Measured on your M2 with ordinary files, up to 20 pages and 10 MB:

| Action | Target |
|---|---|
| App ready after launch | 0.5 s |
| Dropped file shows its pages | 0.2 s |
| A typed letter or dragged handle shows on screen | 1/30 s |
| Saving a small merged file | 0.5 s |

Bigger files should open and work, but the app isn't tuned for them.

## Not in this version

- Converting to or from Word, Excel and PowerPoint
- Recognising text in scans
- Filling in form fields, printing and searching (Preview does all three)
- Editing right-to-left, vertical or complex scripts such as Arabic or Hindi, which still display normally
- Windows and Linux, or distributing the app to other people

## What would make it a failure

- Changing one word alters anything beyond that text and its own underline or link.
- A single line breaks onto a second row on its own.
- A saved file looks different in Preview or Chrome than it did in the app, beyond small differences in how each one smooths edges.
- Anything is sent over the network. The app makes no network connections.

## Approaches

### Changing text and drawing pages

1. **All Rust, changing only the letters you edit (my pick).** A library called hayro draws the pages. My own code finds the exact instructions that draw a box's letters, takes them out and writes the new ones in the same place. It's the most work, and hayro is younger than Chrome's engine.
2. **PDFium, Chrome's engine, for everything.** It's the most proven at drawing. After a change, though, it rewrites the page's instructions, and its current source has no code for writing back directly painted gradients or Type 3 fonts, so those would vanish from an edited page. That comes from reading the source, not from a test. It also has no notion of boxes, so widening and wrapping would still have to be written.
3. **Cover the old text with a patch and write on top.** It's the quickest to build. The patch shows on coloured backgrounds, and the old text stays in the file for anyone to find.

I picked the first because good text editing is the point of the app, and it's the only one that leaves the rest of the page alone.

### The window

1. **GPUI (my pick)**, the toolkit behind the Zed editor. It draws with the graphics chip and supports Mac text input and drag and drop. It still changes between versions, so the version gets pinned.
2. **egui.** Simpler and widely used, but it looks less like a Mac app and needs extra parts for things like the menu bar.
3. **A web page inside an app (Tauri).** The easiest to style, but page images and keystrokes would have to cross between Rust and the web view, which works against speed.

You described results and left the how to me, so these picks are mine.

## How it gets built

This part is for the builder.

There are two parts: a core library with no window, and the app on top of it.

**Document model.** A document is an ordered list of pages. Each entry points to a page in a source file and holds its rotation and its edits. Source files are never changed in memory. Undo means going back to the previous version of the list. Adding a file only adds references.

**One path for drawing and saving.** A single function turns a page plus its edits into the final PDF page. Saving uses it for every page. Drawing uses it for edited pages: the one-page result is a small PDF in memory, which hayro draws. Unedited pages are drawn straight from the source file.

**While typing.** Each keystroke redraws the page with the change applied, using the same code that saves it. The first test measured 2 to 10 ms per page, so the text doesn't need a layer of its own.

**Changing text**

- Map every letter to the instruction and bytes that draw it, including text inside form XObjects.
- hayro reports the position of each letter it draws. The map has to agree with those positions. Where it doesn't, that text isn't offered for editing. The check uses hayro's positions even if the fallback below does the drawing.
- To apply a change, remove only the box's letters, leave spacing adjustments so that everything outside the box stays put, and insert the new text directly after, at the same stacking position and in the same colour. Copy all other bytes as they are.
- Some PDFs clip text to its original width. If a clipping area would cut the new text off, write it after the clipped section and restore position and colour explicitly.
- Keep the original spacing between letters that weren't changed. In a paragraph, lines above the change aren't touched, and re-wrapping stops once the line breaks match the original again.
- Underlines, strike-throughs and highlighter marks are separate shapes, and links are separate rectangles. Treat one as belonging to the text only when its ends line up with the letters, then stretch or move it with them. When unsure, leave it alone.
- Text in form fields and annotations is stored outside the page's own instructions. When someone edits it, turn it into page content first, then edit it the usual way.
- Copy a form XObject before changing it if anything else uses it, so that only this page changes.
- Remove `/ActualText` and similar copies of replaced text.
- Treat invisible text (render mode 3) as part of a scan, not as editable text.

**Fonts.** Try the PDF's own font first and check that it really contains each letter. Next try the installed font with the same name and style, then the closest installed font by type, weight and width. The unit that switches is the word, so fonts never mix inside one. Embed only the letters used, with a Unicode map so the text stays searchable and editable. Skip fonts whose embedding flags forbid it.

**Merging.** Renumber and copy objects, and keep links, named destinations and bookmarks. Keep filled-in form values, renaming fields that clash between files.

**Saving.** Always write a complete new file, because an appended update would keep the old text inside. Write to a temporary file and swap it in.

**Faulty files.** hayro's author lists timeouts and memory use on damaged files as open work. A page that fails, or takes too long, shows "This page can't be drawn" while the rest of the app stays usable. A stuck page keeps its thread until the app closes, and a file that uses up all memory can still end the app. That's acceptable for a personal tool, because opening a file never changes it.

**Fallback.** Drawing sits behind one small interface. If stage 0 shows hayro isn't good enough on real files, PDFium does the drawing only, and the rest of this design stands.

**Libraries.** hayro 0.10, lopdf 0.48 for reading and writing, GPUI 0.3 with gpui-component 1.1 for standard controls, and harfrust, skrifa, subsetter and fontdb for fonts. The Metal compiler isn't installed on this Mac, so turn on `runtime_shaders` in the `gpui_platform` crate. hayro needs Rust 1.92 or newer, and this Mac has rustup but no compiler yet.

**Checks**

- After every test edit, all pixels outside the old and new box, and any underline that belongs to it, are identical to before.
- Saved files are read back with a different tool (`pdftotext`) to confirm the new text is there. Every decompressed object is searched to confirm the old text is gone from the page and its hidden copies.
- Saved files are drawn with macOS's own PDF engine, the one Preview uses, and compared with the app, allowing for edge smoothing and stand-in fonts.
- Test files are made here to look like tickets, letters and invoices, plus PDFs that came with macOS and other tools on this Mac. They cover accented letters, underlines, links, clipped text, coloured backgrounds, gradients, tables, rotated text and missing letters.
- Your own files go in `samples/`, which stays out of version control. A few PDFs you'd really edit are the best test there is.
- A speed check prints each number next to its target.
- Each stage ends with the real app being driven and screenshotted.

## Build order

Every stage from 1 on ends with an app you can use.

0. A throwaway test that draws the test files, and yours if you've added any, with hayro. It passes if every letter, image and line is in the right place next to Preview and the speed targets are met. If one of your own files looks visibly wrong, the fallback does the drawing.
1. Open (including files with a password), view, zoom, merge, reorder, rotate, delete, extract and save, with the notices for locked and signed files. Until stage 5, the app says when a saved copy no longer has its password.
2. Edit existing text.
3. Add new text boxes.
4. Images, signature, highlight and drawing.
5. Smaller files, and setting or keeping a password.

## Left to the builder

Code layout and names, the exact rules for grouping letters into boxes, icons and spacing, further keyboard shortcuts, caching, the three compression levels, and how the app is packaged for this Mac.
