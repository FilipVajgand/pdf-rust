//! Builds small PDFs for tests.
#![allow(dead_code)]

pub mod editing;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};

pub struct PdfBuilder {
    pub doc: Document,
    pub root: ObjectId,
    tree: ObjectId,
    pub pages: Vec<ObjectId>,
    fonts: Dictionary,
}

impl PdfBuilder {
    pub fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let tree = doc.new_object_id();
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", root);
        let id = Object::String(b"0123456789abcdef".to_vec(), StringFormat::Literal);
        doc.trailer.set("ID", vec![id.clone(), id]);
        Self { doc, root, tree, pages: vec![], fonts: Dictionary::new() }
    }

    /// Adds one of the standard fonts, available on every page under `name`.
    pub fn font(mut self, name: &str, base: &str) -> Self {
        let id = self.doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base, "Encoding" => "WinAnsiEncoding",
        });
        self.fonts.set(name, id);
        self
    }

    pub fn page(self, width: f64, height: f64, content: &str) -> Self {
        self.page_with(width, height, content, |_, _| {})
    }

    /// Adds a page and lets the test change its dictionary.
    pub fn page_with(
        mut self,
        width: f64,
        height: f64,
        content: &str,
        change: impl FnOnce(&mut Document, &mut Dictionary),
    ) -> Self {
        let content = self.doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => self.tree, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
            "Resources" => dictionary! {},
        };
        change(&mut self.doc, &mut page);
        let id = self.doc.add_object(page);
        self.pages.push(id);
        self
    }

    /// Finishes the page tree and returns the document, for tests that change more of it.
    pub fn finish(mut self) -> (Document, Vec<ObjectId>) {
        let kids: Vec<Object> = self.pages.iter().map(|&p| p.into()).collect();
        self.doc
            .objects
            .insert(self.tree, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into());
        for page in &self.pages {
            let page = self.doc.get_dictionary_mut(*page).unwrap();
            let resources = page.get_mut(b"Resources").unwrap().as_dict_mut().unwrap();
            if !resources.has(b"Font") {
                resources.set("Font", self.fonts.clone());
            }
        }
        (self.doc, self.pages)
    }

    pub fn build(self) -> Vec<u8> {
        bytes(self.finish().0)
    }
}

pub fn bytes(mut doc: Document) -> Vec<u8> {
    let mut out = vec![];
    doc.save_to(&mut out).unwrap();
    out
}

/// A page that shows one line of text in Helvetica.
pub fn text_page(text: &str) -> String {
    format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET")
}

/// `pages` pages that read "<name> 1", "<name> 2" and so on.
pub fn simple(name: &str, pages: usize) -> Vec<u8> {
    let mut b = PdfBuilder::new().font("F1", "Helvetica");
    for n in 1..=pages {
        b = b.page(612.0, 792.0, &text_page(&format!("{name} {n}")));
    }
    b.build()
}

/// Opens a built file as a document.
pub fn open(bytes: Vec<u8>) -> pdf_core::Document {
    let mut d = pdf_core::Document::default();
    d.insert(0, &pdf_core::Source::from_bytes("test.pdf", bytes, None).unwrap());
    d
}

/// The colour of one pixel as red, green, blue.
pub fn pixel(b: &pdf_core::Bitmap, x: f64, y: f64) -> [u8; 3] {
    let i = (y as usize * b.width as usize + x as usize) * 4;
    [b.bgra[i + 2], b.bgra[i + 1], b.bgra[i]]
}

pub const WHITE: [u8; 3] = [255; 3];
pub const BLACK: [u8; 3] = [0; 3];

/// PDFs made by real programs: the ones in `tests/files`, plus whatever is in the `samples` folder
/// (which isn't in the repository) or listed in `samples/list.txt`.
pub fn real_files() -> Vec<(String, Vec<u8>)> {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let samples = here.join("../../samples");
    let mut paths = vec![];
    for folder in [here.join("tests/files"), samples.clone()] {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            paths.push(entry.path());
        }
    }
    let list = std::fs::read_to_string(samples.join("list.txt")).unwrap_or_default();
    paths.extend(list.lines().map(Into::into));
    paths.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")));
    paths.sort();
    let read = |p: &std::path::PathBuf| Some((p.to_string_lossy().into_owned(), std::fs::read(p).ok()?));
    paths.iter().filter_map(read).collect()
}

/// Runs a check on every real file at once and lists all failures together.
pub fn for_each_real_file(check: impl Fn(&str, Vec<u8>) -> Result<(), String> + Sync) {
    let files = std::sync::Mutex::new(real_files());
    let failures = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            s.spawn(|| {
                while let Some((name, bytes)) = { files.lock().unwrap().pop() } {
                    if let Err(e) = check(&name, bytes) {
                        failures.lock().unwrap().push(format!("{name}: {e}"));
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// What Poppler reads from a PDF, or `None` if it isn't installed.
pub fn poppler_text(pdf: &[u8]) -> Option<String> {
    use std::{io::Write, process::*};
    let mut c = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    c.stdin.take().unwrap().write_all(pdf).ok()?;
    Some(String::from_utf8_lossy(&c.wait_with_output().ok()?.stdout).into_owned())
}

/// A table that says which text each code stands for, as fonts carry it.
pub fn to_unicode(doc: &mut Document, entries: &[(&str, &str)]) -> ObjectId {
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Test def /CMapType 2 def\n",
    );
    let width = entries.first().map_or(2, |e| e.0.len());
    map += &format!("1 begincodespacerange <{}> <{}> endcodespacerange\n", "0".repeat(width), "F".repeat(width));
    map += &format!("{} beginbfchar\n", entries.len());
    for (code, text) in entries {
        let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
        map += &format!("<{code}> <{hex}>\n");
    }
    map += "endbfchar endcmap CMapName currentdict /CMap defineresource pop end end";
    doc.add_object(Stream::new(Dictionary::new(), map.into_bytes()))
}

/// Numbers that look random but are the same on every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}
