//! What the app remembers after it's closed, in small files of its own.

use gpui::{App, Global};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    path::{Path, PathBuf},
};

const NEW_TEXT: &str = "new-text.json";
const PENS: &str = "pens.json";

/// How new text looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLook {
    pub family: String,
    pub size: f64,
    pub color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
}

impl Default for TextLook {
    fn default() -> Self {
        Self { family: "Arial".into(), size: 12., color: [0; 3], bold: false, italic: false }
    }
}

/// What the highlighter and the pen draw with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pens {
    pub marker: [u8; 3],
    pub ink: [u8; 3],
    /// How thick the pen is, in points.
    pub width: f64,
}

impl Default for Pens {
    fn default() -> Self {
        Self { marker: [255, 235, 59], ink: [0xD9, 0x2D, 0x20], width: 2. }
    }
}

#[derive(Default)]
struct Kept {
    /// Without a folder, everything is forgotten when the app is closed.
    folder: Option<PathBuf>,
    new_text: TextLook,
    pens: Pens,
}

impl Global for Kept {}

impl Kept {
    /// If this fails, things look different after the next launch. That's not worth a message.
    fn write(&self, name: &str, what: &impl Serialize) {
        let Some(folder) = &self.folder else { return };
        let write =
            || fs::create_dir_all(folder).and_then(|()| fs::write(folder.join(name), serde_json::to_vec(what)?));
        let _ = write();
    }
}

fn read<T: DeserializeOwned>(folder: &Path, name: &str) -> Option<T> {
    serde_json::from_slice(&fs::read(folder.join(name)).ok()?).ok()
}

/// Remembers things in this folder from now on, starting with what's there already.
pub fn keep_in(folder: PathBuf, cx: &mut App) {
    let new_text = read(&folder, NEW_TEXT).filter(|look: &TextLook| (1.0..=999.).contains(&look.size));
    let pens = read(&folder, PENS).filter(|pens: &Pens| (0.1..=99.).contains(&pens.width));
    let (new_text, pens) = (new_text.unwrap_or_default(), pens.unwrap_or_default());
    cx.set_global(Kept { folder: Some(folder), new_text, pens });
}

/// Where things are remembered.
pub fn folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Kept>()?.folder.clone()
}

/// How the next new text starts out.
pub fn new_text(cx: &App) -> TextLook {
    cx.try_global::<Kept>().map(|kept| kept.new_text.clone()).unwrap_or_default()
}

pub fn keep_new_text(look: TextLook, cx: &mut App) {
    let kept = cx.default_global::<Kept>();
    if kept.new_text != look {
        kept.write(NEW_TEXT, &look);
        kept.new_text = look;
    }
}

pub fn pens(cx: &App) -> Pens {
    cx.try_global::<Kept>().map(|kept| kept.pens).unwrap_or_default()
}

pub fn keep_pens(pens: Pens, cx: &mut App) {
    let kept = cx.default_global::<Kept>();
    if kept.pens != pens {
        kept.write(PENS, &pens);
        kept.pens = pens;
    }
}
