# PDF editor implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Mac app in Rust that merges PDFs, edits the text already in them inside boxes that widen instead of wrapping, and adds new text boxes.

**Architecture:** `pdf-core` holds everything that isn't a window: open, draw, edit, save. `pdf-app` is the GPUI window on top. Opened files never change in memory. A page's edits are turned into a small set of replaced PDF objects (a `Delta`), and both drawing and saving use that same `Delta`, so the screen and the saved file can't drift apart.

**Tech stack:** Rust 1.101 (edition 2024), hayro 0.10, lopdf 0.48, gpui-kit 1.1 (GPUI 0.3 plus controls), gpui_platform 0.3 with `runtime_shaders`, harfrust, skrifa, subsetter, fontdb, unicode-linebreak, unicode-segmentation.

**Spec:** `docs/superpowers/specs/2026-12-27-pdf-editor-design.md`

**Execution:** native, in one session, with a fresh reviewer at the end. The tasks lean heavily on each other's types, so handing each one to a new worker would cost more than it saves.

## Stage 0 result (done, throwaway)

hayro drew 155 pages from 89 files made by macOS, LaTeX, Ghostscript, Acrobat, Prawn, Cairo and Chrome. None failed. Checked by eye against macOS's own engine, every letter, line, gradient and barcode is in the right place. Pages took 2 to 10 ms at double resolution, and thumbnails averaged 2.4 ms. hayro stays.

Two consequences:

- Redrawing a whole page fits inside one keystroke (33 ms), so there's no separate layer for the text being typed.
- Fonts that aren't embedded must be matched by family and style as well as by PostScript name. One old file with Georgia got Times instead.

## Global constraints

- macOS on Apple silicon only. No network code of any kind.
- A single line never wraps by itself. Only a width set by dragging a handle makes it wrap.
- Changing text alters nothing on the page beyond that text and its own underline, strike-through, highlighter mark or link.
- The font switch unit is the word.
- Always write a complete new file, through a temporary file that's swapped in.
- Targets on this M2, for files up to 20 pages and 10 MB: launch 0.5 s, dropped file shown 0.2 s, keystroke or drag 33 ms, save 0.5 s.
- The repository is public: no personal PDFs, names, email addresses or home-folder paths. `samples/` stays ignored.
- Commit after each task on a stage branch. `main` moves forward only when a stage's checks pass.

## Review focus

Inputs the spec implies but doesn't spell out, most likely to bite first. Each has a test in the task named.

1. **A page that is rotated or has an offset crop box.** Clicks land on the text under the pointer, and new text is upright on screen. (Tasks 3, 14, 16)
2. **Several pages sharing one font, header or logo object.** Editing one page leaves the others alone. (Task 12)
3. **Page instructions that leave their coordinate changes open at the end.** An added box still lands where it was put. (Task 12)
4. **A font whose letters can't be read back as text, or a typed character no font has.** The app says so, and never shows blank boxes or wrong letters. (Tasks 8, 11)
5. **The same file merged twice, and saving over a file that's open.** Both work, and form fields and bookmarks stay separate. (Task 4)

## Files

```
Cargo.toml                         workspace
crates/pdf-core/src/
  lib.rs       source.rs           opening files
  document.rs                      page list, undo
  draw.rs      fonts/installed.rs  drawing, fonts on this Mac
  save.rs      save/copy.rs  save/outline.rs  save/forms.rs
  content.rs                       instruction reader with byte positions
  letters.rs                       letter -> bytes map
  blocks.rs                        letters -> boxes
  textbox.rs   layout.rs           text model, line layout
  fonts/pdf.rs fonts/choose.rs fonts/embed.rs
  delta.rs     marks.rs            applying edits; underlines and links
  items.rs     shrink.rs           images, ink, highlights; smaller files
crates/pdf-core/tests/             one file per task, plus common/ (PDF builder, pixel compare)
crates/pdf-app/src/
  main.rs      workspace.rs        start, menus, window and actions
  sidebar.rs   page_view.rs  raster.rs
  editor.rs    format_bar.rs  dialogs.rs  look.rs
crates/pdf-app/tests/              drives the real window and takes screenshots
scripts/bundle.sh                  builds the .app
```

---

## Stage 1: open, merge, save

### Task 1: Open files

**Files:** create the workspace, `source.rs`, `tests/common/mod.rs`, `tests/open.rs`.

**Interfaces, produced:**

```rust
pub struct Source { pub name: String, pub path: Option<PathBuf>, pub bytes: Arc<Vec<u8>>, pub doc: lopdf::Document,
                    pub pdf: hayro_syntax::Pdf, pub page_ids: Vec<ObjectId>,
                    pub had_password: bool, pub restricted: bool, pub signed: bool }
pub enum OpenError { NeedsPassword, WrongPassword, Unreadable(String) }
impl Source { pub fn open(path: &Path, password: Option<&str>) -> Result<Arc<Source>, OpenError>;
              pub fn from_bytes(name: &str, bytes: Vec<u8>, password: Option<&str>) -> Result<Arc<Source>, OpenError>; }
// tests/common: PdfBuilder::new().page(w, h, content).font(name, base_font).build() -> Vec<u8>
```

`bytes` and `doc` are already decrypted, so later code never meets encryption. `restricted` means it opens without a password but its permissions forbid changes.

- [ ] Write tests: `opens_and_counts_pages`, `asks_for_password` (`NeedsPassword`, then `WrongPassword` for a wrong one, then success), `notices_restricted_and_signed`, `rejects_text_file` (`Unreadable`), `decrypted_bytes_open_without_password`.
- [ ] Run `cargo test -p pdf-core --test open`; expect compile failure, implement, expect pass. Commit.

### Task 2: Page list and undo

**Files:** `document.rs`, `tests/document.rs`.

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash)] pub struct PageId(u64);
#[derive(Clone)] pub struct Page { pub id: PageId, pub source: Arc<Source>, pub index: usize, pub turns: u8 }
#[derive(Clone, Default)] pub struct Document { pub pages: Vec<Arc<Page>> }
impl Document { pub fn insert(&mut self, at: usize, source: &Arc<Source>) -> Vec<PageId>;
                pub fn move_to(&mut self, ids: &[PageId], before: usize); pub fn remove(&mut self, ids: &[PageId]);
                pub fn rotate(&mut self, ids: &[PageId], quarter_turns: i8); pub fn only(&self, ids: &[PageId]) -> Document; }
pub struct History; impl History { pub fn new(d: Document) -> Self; pub fn now(&self) -> &Document;
                pub fn change(&mut self, join: Option<u64>, f: impl FnOnce(&mut Document));
                pub fn undo(&mut self) -> bool; pub fn redo(&mut self) -> bool; pub fn is_saved(&self) -> bool; pub fn mark_saved(&mut self); }
```

Consecutive changes with the same `join` number undo as one step, which is how a burst of typing becomes one undo.

- [ ] Tests: `two_plus_two_plus_two` (insert 2, insert 2, insert 2 at position 1; order is a1 c1 c2 a2 b1 b2), `move_keeps_picked_order`, `move_to_own_place_changes_nothing`, `rotate_wraps_at_four`, `undo_redo_and_joined_changes`, `saved_marker_follows_undo`. Implement, pass, commit.

### Task 3: Draw pages

**Files:** `draw.rs`, `fonts/installed.rs`, `tests/draw.rs`.

```rust
pub struct Bitmap { pub width: u32, pub height: u32, pub bgra: Vec<u8> }
pub struct Part { pub x: u32, pub y: u32, pub width: u32, pub height: u32 }          // in pixels of the scaled page
pub fn draw(page: &Page, scale: f32, part: Option<Part>) -> Result<Bitmap, DrawError>;
impl Page { pub fn size(&self) -> (f64, f64); pub fn to_view(&self) -> Affine; }     // PDF points -> points on screen, y down
pub struct FaceId; pub fn installed() -> &'static InstalledFonts;                     // loaded once, off the main thread
impl InstalledFonts { pub fn families(&self) -> Vec<String>; pub fn by_name(&self, name: &str, bold: bool, italic: bool) -> Option<FaceId>;
                      pub fn data(&self, f: FaceId) -> (FontData, u32); }
```

`by_name` accepts PostScript names, family names, "Georgia,Bold" and "ArialMT" forms. A panic inside hayro becomes `DrawError`.

- [ ] Tests: `draws_rectangle_where_expected`, `part_equals_cut_from_whole` (every pixel equal), `rotated_and_cropped_page_maps_points` (a mark at a known point shows at `to_view()` of that point for turns 0 to 3 with crop box `[50 60 350 460]`), `matches_names` (`Georgia,Bold`, `ArialMT`, `TimesNewRomanPS-BoldMT`, `ABCDEF+Calibri` gives `None` when absent), `broken_page_is_an_error_not_a_crash`. Implement, pass, commit.

### Task 4: Save and merge

**Files:** `save.rs`, `save/copy.rs`, `save/outline.rs`, `save/forms.rs`, `tests/save.rs`.

```rust
pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, SaveError>;
pub fn save(doc: &Document, path: &Path) -> Result<(), SaveError>;
```

Decisions: output page ids are reserved first, so links to included pages are renumbered and links to missing pages are dropped. Named destinations are turned into direct ones, which avoids clashes between files. Each object is copied once per source. Layers (`/OCProperties`) are merged. The accessibility tag tree isn't copied, because it can hold old text. Title and author come from the first file.

- [ ] Tests: `merged_text_in_order` (read back with `pdftotext`), `shared_objects_copied_once` (saving 2 pages that share a 200 KB image stays under 250 KB), `links_and_bookmarks_survive_merge`, `link_to_removed_page_is_dropped`, `same_file_twice_keeps_fields_apart` (two fields named `name` become `name` and `name_2`, each with its value), `hidden_layer_stays_hidden`, `save_over_open_source`, `failed_save_leaves_old_file`, `looks_the_same_after_saving` (pixels before and after equal for every test file).
- [ ] Implement, pass. Also check the saved files open in macOS's engine with the same page count. Commit.

### Task 5: The window

**Files:** `main.rs`, `workspace.rs`, `sidebar.rs`, `page_view.rs`, `raster.rs`, `look.rs`, `tests/window.rs`.

```rust
pub struct Workspace; impl Workspace { pub fn open(paths: Vec<PathBuf>, window, cx) -> Entity<Workspace>;
                                       pub fn add_files(&mut self, paths: &[PathBuf], at: Option<usize>, window, cx); }
pub struct PageView { zoom: f32, scroll: Point<Pixels>, .. } impl PageView { pub fn page_at(&self, p: Point<Pixels>) -> Option<(PageId, kurbo::Point)>; }
pub struct Rasters; impl Rasters { pub fn get(&mut self, page: &Arc<Page>, scale: f32, cx) -> Option<Arc<RenderImage>>; }
```

An empty window shows one line: "Drop PDFs here". While a sharp picture is on its way, the last one is stretched, so the page never goes blank. Pictures that leave the cache are dropped from the graphics memory too.

- [ ] Tests, with screenshots written to `target/shots/`: `empty_window`, `dropping_two_files_shows_all_pages`, `third_drop_between_pages_lands_there`, `zoom_keeps_point_under_pointer`, `page_at_is_right_on_rotated_page`. Implement, pass, look at the shots, commit.

### Task 6: Page actions, saving, and the app bundle

**Files:** `dialogs.rs`, `scripts/bundle.sh`, extend `workspace.rs`, `sidebar.rs`, `tests/pages.rs`.

Actions: Open, Add PDF, Save, Save as, Save selected pages as, Undo, Redo, Select all, Rotate left/right, Delete, Zoom in/out/fit. Selection works with click, Shift and Cmd, and pages move by dragging. Suggested name: "<first file> (edited).pdf", or "<first file> (merged).pdf" for several files.

Exact wording:
- Locked: "The author marked this PDF as not to be changed. Continue only if you have the right to." with Continue and Cancel.
- Signed: "This PDF has a digital signature. Saving changes will break it."
- Password lost: "The saved copy won't ask for a password."
- Closing: "Save your changes to “<name>”?" with Save, Don't save, Cancel.

- [ ] Tests: `drag_reorders`, `rotate_delete_undo`, `save_as_then_cmd_s_writes_same_file`, `original_is_never_the_default`, `password_prompt_retries`, `locked_notice_shown_once`, `closing_with_changes_asks`, `extract_selected_pages`.
- [ ] Implement, pass. `scripts/bundle.sh` makes `target/PDF Rust.app`, registered as able to open PDFs. Measure launch, drop and save against the targets. Fast-forward `main`, push.

---

## Stage 2: edit existing text

### Task 7: Read page instructions with byte positions

**Files:** `content.rs`, `tests/content.rs`.

```rust
pub enum Operand { Number(f64), Name(Vec<u8>), Str(Vec<u8>), Array(Vec<Operand>), Dict(Range<usize>), Other }
pub struct Op { pub name: Vec<u8>, pub operands: Vec<Operand>, pub range: Range<usize> }   // range covers operands and operator
pub fn read(bytes: &[u8]) -> Vec<Op>;
```

- [ ] Tests: `strings_with_escapes_and_hex`, `inline_image_is_one_op` (image data containing `EI ` and `Tj`), `ranges_rebuild_the_input` (joining ranges and gaps gives the original bytes), `survives_garbage` (random bytes never panic), `agrees_with_hayro` (same operator sequence on every test file). Implement, pass, commit.

### Task 8: Map letters to bytes

**Files:** `letters.rs`, `tests/letters.rs`.

```rust
pub struct Place { pub stream: usize, pub op: usize, pub item: usize, pub start: usize, pub len: usize }
pub struct Letter { pub text: String, pub place: Place, pub font: usize, pub matrix: Affine /* em, y up -> page */,
                    pub advance: f64 /* em */, pub step: f64 /* em, with spacing */, pub color: Color, pub alpha_ops: Vec<u8>, pub clip: Option<Rect>, pub editable: bool }
pub struct Stream { pub kind: StreamKind /* Page | Form{parent, op, id} | Annotation{index, id} */, pub bytes: Arc<[u8]>, pub ops: Vec<Op>, pub to_page: Affine }
pub struct Shape { pub place: (usize, Range<usize>), pub bounds: Rect, pub kind: ShapeKind /* Fill | Line */, pub color: Color }
pub struct PageText { pub streams: Vec<Stream>, pub letters: Vec<Letter>, pub shapes: Vec<Shape>, pub fonts: Vec<PdfFont>, pub agrees: bool }
impl Source { pub fn page_text(&self, index: usize) -> Arc<PageText>; }     // worked out once per page
```

Fonts come from hayro's own font code, so widths and readings match what's drawn. `agrees` is false when any letter's code or position (0.01 pt) differs from what hayro reports, and then nothing on that page is editable. Invisible, clipped-to-text and vertical letters are not editable, nor are letters that can't be read as text.

- [ ] Tests: `positions_with_every_text_operator` (Td TD Tm T* TJ ' " Tc Tw Tz Ts), `letters_inside_nested_forms`, `annotation_letters`, `scan_text_is_not_editable`, `unreadable_font_is_not_editable`, `agrees_on_all_test_files` (true for all of them, and for the 89 system files when present). Implement, pass, commit.

### Task 9: Group letters into boxes

**Files:** `blocks.rs`, `tests/blocks.rs`.

```rust
pub enum Align { Left, Center, Right, Justify }
pub struct BlockLine { pub letters: Vec<usize>, pub baseline: f64, pub left: f64, pub right: f64 }
pub struct Block { pub lines: Vec<BlockLine>, pub frame: Affine /* box space, y down -> page */, pub align: Align, pub width: Option<f64> }
impl PageText { pub fn blocks(&self) -> Vec<Block>; }
```

Rules: same direction and baseline (within 0.15 em) form a row. A blank stretch over 1.5 em, or a vertical line between two letters, splits it. Lines join into a paragraph when size matches, spacing is even, an edge or centre lines up, and the next line's first word would not have fitted on the line above. A bullet is its own box. A line is right-aligned or centred when its neighbours or the cell around it show that.

- [ ] Tests: `date_is_its_own_box`, `table_cells_stay_apart`, `paragraph_is_one_box`, `address_lines_stay_separate`, `justified_paragraph`, `price_column_is_right_aligned`, `centred_line`, `rotated_stub`, `double_struck_bold_counts_once`, `bullets_split_off`. Implement, pass, commit.

### Task 10: Text model and layout

**Files:** `textbox.rs`, `layout.rs`, `tests/layout.rs`.

```rust
pub struct Style { pub font: FontUse, pub size: f64, pub stretch: f64, pub slant: f64, pub rise: f64, pub spacing: f64, pub color: Color }
pub struct Char { pub text: String, pub style: usize, pub letter: Option<usize>, pub gap: Option<f64> }
pub struct TextBox { pub frame: Affine, pub chars: Vec<Char>, pub styles: Vec<Style>, pub width: Option<f64>, pub align: Align, pub line_gap: f64, pub from: Option<Origin> }
impl TextBox { pub fn from_block(t: &PageText, b: &Block) -> TextBox; pub fn new(at: Affine, style: Style, width: Option<f64>) -> TextBox;
               pub fn replace(&mut self, range: Range<usize>, text: &str, style: Option<Style>) -> usize; pub fn restyle(&mut self, range: Range<usize>, f: impl Fn(&mut Style)); }
pub struct Line { pub chars: Range<usize>, pub baseline: f64, pub x: Vec<f64> /* caret stops */, pub kept: bool }
pub struct Layout { pub lines: Vec<Line>, pub bounds: Rect }
pub fn layout(b: &TextBox, m: &dyn Measure) -> Layout;  pub trait Measure { fn advance(&self, style: &Style, text: &str) -> f64; }
```

`width: None` means as wide as the text. Two neighbours from the original keep their original distance; every other pair uses the font's own width. `kept` marks an original line that didn't change, and its letters are never touched in the file.

- [ ] Tests: `one_line_widens_and_never_wraps` ("1 December" to "12 December", 1 line, left edge fixed), `right_aligned_grows_left`, `centred_grows_both_ways`, `width_makes_it_wrap`, `clearing_width_unwraps`, `untouched_layout_equals_original` (every letter within 0.001 pt), `edit_in_paragraph_keeps_lines_above_and_below`, `paragraph_gains_a_line`, `justified_line_fills_width`, `words_after_the_edit_shift`. Implement, pass, commit.

### Task 11: Fonts for typed text

**Files:** `fonts/pdf.rs`, `fonts/choose.rs`, `fonts/embed.rs`, `tests/fonts.rs`.

```rust
pub enum FontUse { Pdf(usize), Installed(FaceId) }
impl PdfFont { pub fn code_for(&self, text: &str) -> Option<Code>; pub name: String; pub bold: bool; pub italic: bool; pub serif: bool; pub mono: bool; }
pub struct Swap { pub from: String, pub to: String, pub missing: String }
pub fn settle(b: &mut TextBox, t: &PageText) -> Vec<Swap>;                 // word by word
pub fn embed(face: FaceId, used: &BTreeMap<u16, String>, ids: &mut IdSource) -> (ObjectId, Vec<(ObjectId, Object)>);
```

`code_for` succeeds only if the embedded font really holds the shape. Notice wording: "“{missing}” isn't in this PDF's {from}, so that word uses {to}." A character no installed font has isn't inserted: "No font on this Mac has “{missing}”."

- [ ] Tests: `missing_digit_switches_only_its_word`, `same_font_from_mac_preferred`, `closest_font_when_absent`, `subset_without_shape_is_missing`, `embedded_text_reads_back` (é ő ș ß ñ through `pdftotext`), `character_nobody_has_is_refused`, `fonts_that_forbid_embedding_are_skipped`. Implement, pass, commit.

### Task 12: Apply edits to the page

**Files:** `delta.rs`, extend `document.rs` (`Page` gains `edits: Vec<Arc<Edit>>`), `draw.rs`, `save/copy.rs`, `tests/edit.rs`.

```rust
pub enum Edit { Text(TextBox), Added(TextBox), /* later: Item(Item) */ }
pub struct Delta { pub page: ObjectId, pub objects: BTreeMap<ObjectId, Object> }
impl Page { pub fn delta(&self) -> Result<Option<Arc<Delta>>, EditError>; }                 // None without edits
impl Document { pub fn set_edit(&mut self, page: PageId, slot: Option<usize>, edit: Option<Edit>) -> usize; }
```

Removing a letter leaves the number `-(w + (Tc + Tw) / size * 1000)` in its `TJ`, with `w` in thousandths, so the letters around it stay put. New text goes right after the last instruction it replaces, as `ET q BT … ET Q BT` with the text position restored. If the clip there would cut it, it goes after the `Q` that ends the clip, with position, colour and transparency written out. Drawing appends the changed objects to the file's bytes as an update; saving copies them in place of the originals. A form used elsewhere is copied first. `/ActualText`, `/Alt` and `/E` go when the text they describe changes. Page content that leaves `q` open is wrapped before anything is added after it.

- [ ] Tests, each checking that pixels outside the old and new box are identical: `one_becomes_twelve_december` on the Chrome, macOS, LaTeX and Ghostscript samples, `neighbours_in_same_instruction_stay`, `clipped_text_is_not_cut`, `shared_header_changes_on_one_page_only`, `gradient_and_type3_survive`, `unbalanced_page_still_places_text`, `old_text_is_gone_from_every_object`, `deleting_a_box`, `moving_a_box`, `saved_equals_drawn`. Implement, pass, commit.

### Task 13: Underlines, marks and links follow

**Files:** `marks.rs`, extend `delta.rs`, `tests/marks.rs`.

A shape belongs to the text when it's a level line or flat rectangle whose ends are within 0.15 em of letter edges in the box and which sits where an underline, strike-through or marker would. A link belongs when its rectangle covers whole letters of the box. Anything unclear is left alone.

- [ ] Tests: `underline_grows_with_date`, `strike_and_marker_follow`, `link_area_follows`, `table_border_stays`, `cell_background_stays`, `deleting_text_removes_its_underline`. Implement, pass, commit.

### Task 14: Editing in the window

**Files:** `editor.rs`, `format_bar.rs`, extend `page_view.rs`, `tests/editing.rs`.

```rust
pub struct TextEditor { page: PageId, slot: Option<usize>, text: TextBox, caret: usize, anchor: usize, marked: Option<Range<usize>> }   // implements EntityInputHandler
```

Pointer over text outlines its box. One click puts the caret in. Side handles set the width, and a double-click on one clears it. Dragging the outline moves the box. Escape selects the box, and Backspace then deletes it. The outline turns amber (#D98A00) when the box covers other text or leaves the page. Word, line and all selection, copy, cut, paste as plain text, and accents through the Mac's input methods. The bar has font, size, bold, italic, colour and alignment.

- [ ] Tests: `type_two_into_date` (screenshot, one line), `drag_handle_wraps_then_double_click_unwraps`, `drag_outline_moves`, `amber_when_overlapping`, `escape_then_backspace_deletes`, `selection_by_word_and_line`, `accent_input`, `bar_changes_selected_words`, `swap_notice_text`, `undo_removes_typing_burst`, `works_on_rotated_page`, `scan_offers_add_text`. Implement, pass, measure keystroke time against 33 ms, commit.

### Task 15: Wrong guesses, forms and notes

**Files:** extend `blocks.rs`, `letters.rs`, `delta.rs`, `editor.rs`, `tests/regroup.rs`.

Right-click: "Split into lines", and "Join boxes" with several selected. Text in form fields and in boxes added by Preview or Acrobat becomes page content on its first edit, and that field or note is removed from the file's lists.

- [ ] Tests: `split_then_edit_one_line`, `join_two_boxes`, `edit_form_value`, `edit_preview_text_box`, `other_fields_still_work`. Implement, pass. Fast-forward `main`, push.

---

## Stage 3: add text boxes

### Task 16: Add text

**Files:** extend `editor.rs`, `workspace.rs`, `tests/add_text.rs`.

Click makes a box that widens; dragging makes one that wraps at that width. The style is the last one used, starting with Arial 12 black. An empty box disappears when you leave it. T picks the tool.

- [ ] Tests: `click_and_type`, `drag_sets_width`, `upright_on_rotated_page`, `reopened_box_is_editable` (save, open, change it again), `empty_box_vanishes`, `remembers_last_style`. Implement, pass. Fast-forward `main`, push.

---

## Stage 4: images, signature, highlight, drawing

### Task 17: Images and signatures

**Files:** `items.rs`, extend `delta.rs`, `workspace.rs`, `dialogs.rs`, `tests/items.rs`.

```rust
pub enum Item { Image { at: Affine, picture: Arc<Picture> }, Ink { strokes: Vec<Vec<Point>>, width: f64, color: [f32; 3] }, Highlight { quads: Vec<[Point; 4]>, color: [f32; 3] } }
```

PNG and JPEG, transparency kept, JPEG data embedded as it is. Signatures are drawn or imported, and saved in `~/Library/Application Support/PDF Rust/signatures`.

- [ ] Tests: `image_lands_where_dropped`, `transparent_png`, `resize_keeps_shape`, `signature_is_reused_after_restart`, `delete_and_undo`. Implement, pass, commit.

### Task 18: Highlight and draw

Highlight follows the letters under the drag and multiplies with the page, so text stays readable. Drawing smooths strokes. Both have colour, and drawing has thickness.

- [ ] Tests: `highlight_covers_dragged_words`, `text_under_highlight_stays_dark`, `stroke_matches_pointer`, `erase_one_stroke`. Implement, pass. Fast-forward `main`, push.

---

## Stage 5: smaller files and passwords

### Task 19: Smaller files

**Files:** `shrink.rs`, extend `save.rs`, `dialogs.rs`, `tests/shrink.rs`.

```rust
pub enum Shrink { None, Light /* 220 dpi, q85 */, Medium /* 150 dpi, q75 */, Strong /* 96 dpi, q60 */ }
pub struct SaveOptions { pub shrink: Shrink, pub password: Option<String> }
pub fn to_bytes_with(doc: &Document, o: &SaveOptions) -> Result<Vec<u8>, SaveError>;
```

Only pictures above the target resolution are touched, and one that would grow is left alone. The dialog shows the resulting size before saving.

- [ ] Tests: `photo_page_shrinks`, `text_stays_sharp`, `never_grows`, `transparent_pictures_survive`. Implement, pass, commit.

### Task 20: Passwords

AES-256. If a source had a password, the dialog offers "Keep the password" ticked.

- [ ] Tests: `saved_file_needs_password`, `keeps_or_drops_original_password`, `opens_in_macos_engine_with_password`. Implement, pass, commit.

### Task 21: Final check

- [ ] `cargo run -p pdf-core --example speed` prints each target next to its measured number.
- [ ] Save edited copies of all test files, and compare them in macOS's engine and Poppler.
- [ ] Drive the built app by hand through the flight-ticket case: 2 + 2, then 2 more, change a date, add a box, save.
- [ ] Fresh reviewer over the whole project; fix what it finds. Fast-forward `main`, push.
