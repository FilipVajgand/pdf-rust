//! Opening PDF files.

mod looks;
mod repair;

use crate::{NotAPicture, PageBox, PageText, Picture, Stamp, read_file};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Permissions};
use repair::Missing;
use std::{
    collections::HashSet,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

/// An opened PDF file. It never changes after opening: edits live in the page list.
pub struct Source {
    /// The file's name, without its folder.
    pub name: String,
    pub path: Option<PathBuf>,
    /// What the file was like then.
    pub stamp: Option<Stamp>,
    /// The file without its encryption. This is what gets drawn.
    pub bytes: Arc<Vec<u8>>,
    /// The same file as a tree of objects. This is what gets copied when saving.
    pub doc: Document,
    pub pdf: Pdf,
    pub page_ids: Vec<ObjectId>,
    /// What it took to open it.
    pub password: Option<String>,
    /// The author marked the file as not to be changed.
    pub restricted: bool,
    /// The file has a digital signature.
    pub signed: bool,
    /// The text of each page, once somebody asked for it.
    pub(crate) texts: Vec<OnceLock<Arc<PageText>>>,
    /// The text boxes of each page as they are in the file.
    pub(crate) boxes: Vec<OnceLock<Vec<PageBox>>>,
    /// Lists of fonts and pictures that several pages have in common.
    pub(crate) shared_lists: OnceLock<HashSet<ObjectId>>,
    /// The notes and form fields of all pages.
    pub(crate) notes: OnceLock<HashSet<ObjectId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    NeedsPassword,
    WrongPassword,
    /// It's a PNG or JPEG file.
    Picture,
    /// It's a picture, but not one of those.
    OtherPicture,
    /// The file itself couldn't be read, and why.
    NoFile(String),
    Unreadable(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NeedsPassword => f.write_str("This PDF needs a password."),
            Self::WrongPassword => f.write_str("That password didn't open the PDF."),
            Self::Picture => f.write_str("This is a picture. To put it in a PDF, open the PDF and drop it on a page."),
            Self::OtherPicture => NotAPicture::OtherKind.fmt(f),
            Self::NoFile(why) => f.write_str(why),
            Self::Unreadable(why) => write!(f, "This file can't be read as a PDF ({why})."),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<lopdf::Error> for OpenError {
    fn from(e: lopdf::Error) -> Self {
        match e {
            lopdf::Error::InvalidPassword => Self::WrongPassword,
            e => Self::Unreadable(e.to_string()),
        }
    }
}

impl From<std::io::Error> for OpenError {
    fn from(e: std::io::Error) -> Self {
        Self::Unreadable(e.to_string())
    }
}

impl Source {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Arc<Self>, OpenError> {
        // If something changes it while it's read, it counts as changed.
        let stamp = Stamp::of(path);
        let bytes = read_file(path).map_err(OpenError::NoFile)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut source = Self::read(&name, bytes, password)?;
        (source.path, source.stamp) = (Some(path.to_owned()), stamp);
        Ok(Arc::new(source))
    }

    pub fn from_bytes(name: &str, bytes: Vec<u8>, password: Option<&str>) -> Result<Arc<Self>, OpenError> {
        Self::read(name, bytes, password).map(Arc::new)
    }

    fn read(name: &str, bytes: Vec<u8>, password: Option<&str>) -> Result<Self, OpenError> {
        if Picture::is_picture(&bytes) {
            return Err(OpenError::Picture);
        }
        if Picture::is_other_kind(&bytes) {
            return Err(OpenError::OtherPicture);
        }
        let mut bytes = Arc::new(bytes);
        let Loaded { mut doc, had_password, restricted } = match Loaded::read(&bytes, password) {
            Err(OpenError::Unreadable(why)) => Loaded::search(&bytes, password, OpenError::Unreadable(why))?,
            loaded => loaded?,
        };
        let missing = repair::missing(&doc);
        let is_changed = doc.was_encrypted() || missing == Missing::Deleted;
        if missing == Missing::Lost {
            // The drawing engine often finds what's missing.
            let pdf = Pdf::new_with_password(bytes.clone(), password.unwrap_or_default());
            let found = pdf.ok().map(|pdf| repair::as_drawn(&pdf, Some(&doc.trailer)));
            if let Some(found) = found.filter(|found| found.page_iter().next().is_some()) {
                doc = found;
            }
        }
        repair::separate(&mut doc);
        let page_ids: Vec<ObjectId> = doc.page_iter().collect();
        if page_ids.is_empty() {
            return Err(OpenError::Unreadable("it has no pages".into()));
        }
        if shorten_patterns(&mut doc) | looks::complete(&mut doc) || is_changed {
            bytes = Arc::new(rewrite(&mut doc)?);
        }
        let mut pdf = Pdf::new(bytes.clone()).ok().filter(|p| p.pages().len() == page_ids.len());
        if pdf.is_none() {
            // The two readers disagree about a damaged file, so both get a cleaned-up copy.
            bytes = Arc::new(rewrite(&mut doc)?);
            pdf = Pdf::new(bytes.clone()).ok().filter(|p| p.pages().len() == page_ids.len());
        }
        let pdf = pdf.ok_or_else(|| OpenError::Unreadable("its pages are damaged".into()))?;
        let signed = doc.objects.values().any(is_filled_signature);
        let texts = page_ids.iter().map(|_| OnceLock::new()).collect();
        let boxes = page_ids.iter().map(|_| OnceLock::new()).collect();
        let (shared_lists, notes) = Default::default();
        let password = password.filter(|_| had_password).map(Into::into);
        Ok(Self {
            name: name.into(),
            path: None,
            stamp: None,
            bytes,
            doc,
            pdf,
            page_ids,
            password,
            restricted,
            signed,
            texts,
            boxes,
            shared_lists,
            notes,
        })
    }
}

struct Loaded {
    doc: Document,
    had_password: bool,
    restricted: bool,
}

impl Loaded {
    fn read(bytes: &[u8], password: Option<&str>) -> Result<Self, OpenError> {
        // Files that only need the empty password come out of this already decrypted.
        let mut doc = Document::load_mem(bytes)?;
        let had_password = doc.is_encrypted();
        let mut is_owner = false;
        if had_password {
            let password = password.ok_or(OpenError::NeedsPassword)?;
            is_owner = doc.authenticate_owner_password(password).is_ok();
            doc = Document::load_mem_with_options(bytes, LoadOptions::with_password(password))?;
        }
        let may_change = |p: Permissions| p.contains(Permissions::MODIFIABLE);
        let restricted = !is_owner && doc.encryption_state.as_ref().is_some_and(|s| !may_change(s.permissions()));
        Ok(Self { doc, had_password, restricted })
    }

    /// The same for a file that's too damaged for that. The drawing engine can often still show it.
    fn search(bytes: &Arc<Vec<u8>>, password: Option<&str>, why: OpenError) -> Result<Self, OpenError> {
        let is_locked = |e| matches!(e, LoadPdfError::Decryption(DecryptionError::PasswordProtected));
        let (pdf, had_password) = match Pdf::new(bytes.clone()) {
            Err(e) if is_locked(e) => {
                let password = password.ok_or(OpenError::NeedsPassword)?;
                let pdf = Pdf::new_with_password(bytes.clone(), password);
                (pdf.map_err(|e| if is_locked(e) { OpenError::WrongPassword } else { why.clone() }), true)
            }
            pdf => (pdf.map_err(|_| why.clone()), false),
        };
        Ok(Self { doc: repair::as_drawn(&pdf?, None), had_password, restricted: false })
    }
}

fn rewrite(doc: &mut Document) -> Result<Vec<u8>, OpenError> {
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// Cuts patterns that are far larger than the steps they repeat in. Every step draws one more copy on top of the
/// others, so a damaged number can ask for billions of them. Returns whether there were any.
fn shorten_patterns(doc: &mut Document) -> bool {
    const MOST_COPIES: f64 = 100.0;
    let number = |o: &Object| Some(doc.dereference(o).ok()?.1.as_float().ok()? as f64);
    let shorter = |object: &Object| {
        let pattern = &object.as_stream().ok()?.dict;
        if number(pattern.get(b"PatternType").ok()?)? != 1.0 {
            return None;
        }
        let area = doc.dereference(pattern.get(b"BBox").ok()?).ok()?.1.as_array().ok()?;
        let area: Vec<f64> = area.iter().filter_map(number).collect();
        let &[x0, y0, x1, y1] = &area[..] else { return None };
        let side = |a: f64, b: f64, step: &[u8]| {
            let (start, end) = (a.min(b), a.max(b));
            let step = Some(number(pattern.get(step).ok()?)?.abs()).filter(|&step| step > 0.0)?;
            let most = MOST_COPIES * step;
            // What's drawn is usually near the origin.
            let start = if end - start > most { (-most / 2.0).clamp(start, end - most) } else { start };
            Some((start, end.min(start + most)))
        };
        let ((left, right), (bottom, top)) = (side(x0, x1, b"XStep")?, side(y0, y1, b"YStep")?);
        let is_shorter = right - left < (x1 - x0).abs() || top - bottom < (y1 - y0).abs();
        is_shorter.then(|| [left, bottom, right, top].map(Object::from).to_vec())
    };
    let areas: Vec<_> = doc.objects.iter().filter_map(|(&id, object)| Some((id, shorter(object)?))).collect();
    let any = !areas.is_empty();
    for (id, area) in areas {
        if let Some(Object::Stream(pattern)) = doc.objects.get_mut(&id) {
            pattern.dict.set("BBox", area);
        }
    }
    any
}

fn is_filled_signature(object: &Object) -> bool {
    let is = |d: &Dictionary| d.get(b"FT").and_then(Object::as_name).is_ok_and(|n| n == b"Sig") && d.has(b"V");
    object.as_dict().is_ok_and(is)
}
