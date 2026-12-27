//! The fonts installed on this Mac.

use super::opened::Opened;
use fontdb::{Database, ID, Style};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

pub type FontData = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Names one installed font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceId(usize);

pub struct Face {
    id: ID,
    pub postscript: String,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub mono: bool,
    normal_width: bool,
    opened: OnceLock<Option<Opened>>,
    /// The fonts that look most like it, best first.
    pub(super) ranked: OnceLock<Vec<FaceId>>,
}

impl Face {
    pub fn is_bold(&self) -> bool {
        self.weight >= 600
    }

    /// macOS's own fonts for its windows, and one that only draws boxes for unknown characters.
    fn is_hidden(&self) -> bool {
        self.family.starts_with('.') || self.family.contains("LastResort")
    }
}

pub struct InstalledFonts {
    faces: Vec<Face>,
    by_postscript: HashMap<String, FaceId>,
    by_family: HashMap<String, Vec<FaceId>>,
    db: Mutex<Database>,
}

/// All installed fonts. The first call reads them, which takes about a quarter of a second.
pub fn installed() -> &'static InstalledFonts {
    static FONTS: OnceLock<InstalledFonts> = OnceLock::new();
    FONTS.get_or_init(InstalledFonts::load)
}

impl InstalledFonts {
    fn load() -> Self {
        let mut db = Database::new();
        db.load_system_fonts();
        let faces: Vec<Face> = db
            .faces()
            .filter_map(|f| {
                Some(Face {
                    id: f.id,
                    postscript: f.post_script_name.clone(),
                    family: f.families.first()?.0.clone(),
                    weight: f.weight.0,
                    italic: f.style != Style::Normal,
                    mono: f.monospaced,
                    normal_width: f.stretch == fontdb::Stretch::Normal,
                    opened: OnceLock::new(),
                    ranked: OnceLock::new(),
                })
            })
            .collect();
        let (mut by_postscript, mut by_family) = (HashMap::new(), HashMap::<_, Vec<_>>::new());
        for (i, face) in faces.iter().enumerate() {
            by_postscript.entry(face.postscript.clone()).or_insert(FaceId(i));
            by_family.entry(simplified(&face.family)).or_default().push(FaceId(i));
        }
        Self { faces, by_postscript, by_family, db: Mutex::new(db) }
    }

    pub fn face(&self, id: FaceId) -> &Face {
        &self.faces[id.0]
    }

    /// Family names for a font menu.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<_> = self.faces.iter().filter(|f| !f.is_hidden()).map(|f| f.family.clone()).collect();
        names.sort_by_key(|n| (n.to_lowercase(), n.clone()));
        names.dedup();
        names
    }

    /// Finds a font by the one name that no other font has.
    pub(super) fn by_exact_name(&self, name: &str) -> Option<FaceId> {
        self.by_postscript.get(name).copied()
    }

    /// All fonts of a family.
    pub(super) fn family(&self, name: &str) -> &[FaceId] {
        self.by_family.get(&simplified(name)).map_or(&[], Vec::as_slice)
    }

    /// Finds a font by any name a PDF might use: "Georgia-Bold", "Georgia,Bold", "ABCDEF+ArialMT",
    /// "Times New Roman". `bold` and `italic` add to what the name says.
    pub fn by_name(&self, name: &str, bold: bool, italic: bool) -> Option<FaceId> {
        let name = without_subset_tag(name);
        let exact = self.by_postscript.get(name).copied();
        if let Some(id) = exact
            && (self.face(id).is_bold() || !bold)
            && (self.face(id).italic || !italic)
        {
            return Some(id);
        }
        let (base, style) = name.split_once([',', '-']).unwrap_or((name, ""));
        let mut key = exact.map_or_else(|| simplified(base), |id| simplified(&self.face(id).family));
        let mut style = style.to_lowercase();
        // Take off endings such as "MT" or "Bold" until a family fits.
        while !self.by_family.contains_key(&key) {
            const ENDINGS: [&str; 8] = ["mt", "ps", "bold", "italic", "oblique", "regular", "light", "medium"];
            let ending = ENDINGS.into_iter().find(|e| key.len() > e.len() && key.ends_with(e))?;
            key.truncate(key.len() - ending.len());
            style.push_str(ending);
        }
        self.closest(&self.by_family[&key], weight_from(&style, bold), italic || is_italic(&style))
    }

    /// The font of a family that comes closest to a look.
    pub(super) fn in_family(&self, name: &str, bold: bool, italic: bool) -> Option<FaceId> {
        self.closest(self.family(name), if bold { 700 } else { 400 }, italic)
    }

    fn closest(&self, faces: &[FaceId], weight: u16, italic: bool) -> Option<FaceId> {
        faces.iter().copied().min_by_key(|&id| {
            let f = self.face(id);
            (f.italic != italic, !f.normal_width, f.weight.abs_diff(weight))
        })
    }

    /// The font file's contents, and which font inside that file it is.
    pub fn data(&self, id: FaceId) -> Option<(FontData, u32)> {
        let mut db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        // Safety: the file is mapped, not copied. macOS keeps system fonts read-only, and
        // replacing a user's font writes a new file instead of changing the open one.
        unsafe { db.make_shared_face_data(self.face(id).id) }
    }
}

impl InstalledFonts {
    /// A font to write text with, or `None` if that isn't possible or not allowed.
    pub(crate) fn open(&self, id: FaceId) -> Option<&Opened> {
        let open = || self.data(id).and_then(|(data, index)| Opened::new(data, index));
        self.face(id).opened.get_or_init(open).as_ref()
    }

    /// The name people know, such as "Georgia Bold".
    pub fn name(&self, id: FaceId) -> String {
        let family = || self.face(id).family.clone();
        let name = self.open(id).and_then(Opened::name).unwrap_or_else(family);
        name.strip_suffix(" Regular").map_or(name.clone(), str::to_owned)
    }

    /// All fonts for which a check succeeds.
    pub(crate) fn all_with(&self, check: impl Fn(&ttf_parser::Face<'_>) -> bool) -> Vec<FaceId> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        let ok = |face: &Face| {
            let read = |data: &[u8], index| ttf_parser::Face::parse(data, index).is_ok_and(|f| check(&f));
            !face.is_hidden() && db.with_face_data(face.id, read) == Some(true)
        };
        (0..self.faces.len()).filter(|&i| ok(&self.faces[i])).map(FaceId).collect()
    }
}

/// "ABCDEF+Arial" names a cut-down copy of Arial.
pub fn without_subset_tag(name: &str) -> &str {
    match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

fn simplified(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn is_italic(style: &str) -> bool {
    style.contains("italic") || style.contains("oblique")
}

fn weight_from(style: &str, bold: bool) -> u16 {
    const WEIGHTS: [(&str, u16); 10] = [
        ("black", 900),
        ("heavy", 900),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("semi", 600),
        ("demi", 600),
        ("bold", 700),
        ("medium", 500),
        ("light", 300),
        ("thin", 100),
    ];
    let named = WEIGHTS.into_iter().find(|(word, _)| style.contains(word)).map_or(400, |w| w.1);
    if bold { named.max(700) } else { named }
}
