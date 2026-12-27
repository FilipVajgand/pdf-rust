//! What the app remembers after it's closed, in small files of its own.

use gpui::{App, Global};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

/// Where the look of new text is written down.
const NEW_TEXT: &str = "new-text.json";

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

#[derive(Default)]
struct Kept {
    /// Without a folder, everything is forgotten when the app is closed.
    folder: Option<PathBuf>,
    new_text: TextLook,
}

impl Global for Kept {}

/// Remembers things in this folder from now on, starting with what's there already.
pub fn keep_in(folder: PathBuf, cx: &mut App) {
    let written = fs::read(folder.join(NEW_TEXT)).ok().and_then(|file| serde_json::from_slice(&file).ok());
    let new_text = written.filter(|look: &TextLook| (1.0..=999.).contains(&look.size)).unwrap_or_default();
    cx.set_global(Kept { folder: Some(folder), new_text });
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
    if kept.new_text == look {
        return;
    }
    if let Some(folder) = &kept.folder {
        // If this fails, new text looks different after the next launch. That's not worth a message.
        let write =
            || fs::create_dir_all(folder).and_then(|()| fs::write(folder.join(NEW_TEXT), serde_json::to_vec(&look)?));
        let _ = write();
    }
    kept.new_text = look;
}
