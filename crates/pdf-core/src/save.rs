//! Writing the document to a new file.

mod copy;
mod forms;
mod layers;
mod names;
mod outline;
mod used;

use crate::{
    Document, EditError, Shrink,
    objects::{get, get_dict},
    shrink::shrink,
};
use copy::{Copier, Scope};
use lopdf::{Dictionary, Object, StringFormat, dictionary};
use std::{
    collections::BTreeMap,
    fmt, fs,
    hash::{BuildHasher, Hasher, RandomState},
    io::Write,
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// There are no pages.
    Empty,
    /// The file couldn't be written.
    Write(String),
    Edit(EditError),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("There are no pages to save."),
            Self::Write(why) => write!(f, "The file couldn't be saved ({why})."),
            Self::Edit(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<std::io::Error> for SaveError {
    fn from(e: std::io::Error) -> Self {
        Self::Write(e.to_string())
    }
}

/// What a file should be like.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    pub shrink: Shrink,
}

/// Builds the finished PDF. Nothing of removed pages or replaced text goes in.
pub fn to_bytes(document: &Document) -> Result<Vec<u8>, SaveError> {
    write(&mut build(document)?)
}

/// The same, with some wishes.
pub fn to_bytes_with(document: &Document, options: &SaveOptions) -> Result<Vec<u8>, SaveError> {
    let mut file = build(document)?;
    if let Some(goal) = options.shrink.goal() {
        shrink(&mut file, &goal)?;
    }
    write(&mut file)
}

pub(crate) fn write(file: &mut lopdf::Document) -> Result<Vec<u8>, SaveError> {
    let mut bytes = Vec::new();
    let options = lopdf::SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build();
    file.save_with_options(&mut bytes, options).map_err(|e| SaveError::Write(e.to_string()))?;
    Ok(bytes)
}

fn build(document: &Document) -> Result<lopdf::Document, SaveError> {
    if document.pages.is_empty() {
        return Err(SaveError::Empty);
    }
    let deltas: Result<Vec<_>, _> = document.pages.iter().map(|p| p.delta()).collect();
    let deltas = deltas.map_err(SaveError::Edit)?;
    let mut copier = Copier::new(document, &deltas);
    forms::choose(&mut copier);

    let tree = copier.out.new_object_id();
    let pages: Vec<Object> = (0..copier.pages.len()).map(|i| copier.page(i, tree).into()).collect();
    copier.out.set_object(tree, dictionary! { "Type" => "Pages", "Count" => pages.len() as i64, "Kids" => pages });

    let mut catalog = dictionary! { "Type" => "Catalog", "Pages" => tree };
    let first = copier.sources[0].doc;
    if let Ok(root) = first.catalog() {
        for key in [&b"Lang"[..], b"ViewerPreferences", b"PageLayout", b"PageMode"] {
            if let Some(value) = get(first, root, key) {
                catalog.set(key, copier.copy(Scope::Shared(0), value));
            }
        }
        // Colour profiles describe one file's colours, so they only fit when there's one file.
        if copier.sources.len() == 1
            && let Some(intents) = get(first, root, b"OutputIntents")
        {
            catalog.set("OutputIntents", copier.copy(Scope::Shared(0), intents));
        }
    }
    let parts = [
        ("Outlines", outline::write(&mut copier)),
        ("AcroForm", forms::write(&mut copier)),
        ("OCProperties", layers::write(&mut copier)),
        ("Names", named_items(&mut copier)),
    ];
    for (key, value) in parts {
        if let Some(value) = value {
            catalog.set(key, value);
        }
    }
    let info = info(first);
    copier.finish();
    forms::rename_clashes(&mut copier);

    let mut out = copier.out;
    let (root, info) = (out.add_object(catalog), out.add_object(info));
    out.trailer.set("Root", root);
    out.trailer.set("Info", info);
    out.trailer.set("ID", vec![random_id(), random_id()]);
    Ok(out)
}

/// Saves to `path`. The file there is only replaced once the new one is completely written.
pub fn save(document: &Document, path: &Path) -> Result<(), SaveError> {
    write_file(path, &to_bytes(document)?)
}

pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    // Write through a link instead of replacing the link itself.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.{:x}", RandomState::new().build_hasher().finish()));
    let write = || {
        let mut file = fs::File::create_new(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(old) = fs::metadata(path) {
            fs::set_permissions(&temporary, old.permissions())?;
        }
        fs::rename(&temporary, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&temporary);
        e.into()
    })
}

/// Attached files and document scripts, from every file.
fn named_items(copier: &mut Copier) -> Option<Object> {
    let mut all = Dictionary::new();
    for kind in [&b"EmbeddedFiles"[..], b"JavaScript"] {
        let mut merged = BTreeMap::new();
        for source in 0..copier.sources.len() {
            let doc = copier.sources[source].doc;
            let tree = doc.catalog().ok().and_then(|c| get(doc, get_dict(doc, c, b"Names")?, kind));
            for (name, value) in tree.map(|t| names::entries(doc, t)).unwrap_or_default() {
                let mut key = name.to_vec();
                for n in 2.. {
                    if !merged.contains_key(&key) {
                        break;
                    }
                    key = [name, format!("_{n}").as_bytes()].concat();
                }
                merged.insert(key, copier.copy(Scope::Shared(source), value));
            }
        }
        if !merged.is_empty() {
            let list = merged.into_iter().flat_map(|(k, v)| [Object::String(k, StringFormat::Literal), v]);
            all.set(kind, dictionary! { "Names" => list.collect::<Vec<_>>() });
        }
    }
    (!all.is_empty()).then(|| all.into())
}

/// Title, author and so on, from the first file.
fn info(doc: &lopdf::Document) -> Dictionary {
    let mut info = dictionary! { "Producer" => Object::string_literal("PDF Rust") };
    if let Some(old) = get_dict(doc, &doc.trailer, b"Info") {
        for key in [&b"Title"[..], b"Author", b"Subject", b"Keywords", b"Creator", b"CreationDate"] {
            if let Some(value @ Object::String(..)) = get(doc, old, key) {
                info.set(key, value.clone());
            }
        }
    }
    info
}

fn random_id() -> Object {
    let half = || RandomState::new().build_hasher().finish().to_be_bytes();
    Object::String([half(), half()].concat(), StringFormat::Hexadecimal)
}
