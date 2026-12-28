//! Puts a file on the disk.

use super::SaveError;
use std::{
    fs::{self, File, FileTimes, Metadata},
    hash::{BuildHasher, DefaultHasher, Hasher, RandomState},
    io::{self, Write},
    path::Path,
    time::SystemTime,
};

/// What a file was like when it was read or written, to notice when something else changes it.
#[derive(Clone, Debug)]
pub struct Stamp {
    size: u64,
    date: Option<SystemTime>,
    /// Only for files that were written here.
    content: Option<u64>,
}

/// What became of a file since then.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Found {
    Same,
    Changed,
    Gone,
}

impl Stamp {
    /// What a file is like now.
    pub(crate) fn of(path: &Path) -> io::Result<Self> {
        let now = fs::metadata(path)?;
        Ok(Self { size: now.len(), date: now.modified().ok(), content: None })
    }

    pub fn check(&self, path: &Path) -> Found {
        let Ok(now) = fs::metadata(path) else { return Found::Gone };
        // Drives in a network may change the date themselves, a little after a file was written.
        let has_same_content =
            || self.content.is_some() && fs::read(path).is_ok_and(|now| Some(checksum(&now)) == self.content);
        let is_same = now.len() == self.size && (now.modified().ok() == self.date || has_same_content());
        if is_same { Found::Same } else { Found::Changed }
    }
}

fn checksum(bytes: &[u8]) -> u64 {
    let mut sum = DefaultHasher::new();
    sum.write(bytes);
    sum.finish()
}

/// Writes a file. The one that's there now is only replaced once the new one is complete.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<Stamp, SaveError> {
    // Write through a link instead of replacing the link itself.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let temporary = path.with_file_name(format!(".pdf-rust-{:x}", RandomState::new().build_hasher().finish()));
    let write = || {
        let mut file = File::create_new(&temporary)?;
        file.write_all(bytes)?;
        if let Ok(old) = fs::metadata(path) {
            keep_details(path, &old, &temporary, &file);
        }
        sync(&file)?;
        let date = file.metadata()?.modified().ok();
        fs::rename(&temporary, path)?;
        Ok(Stamp { size: bytes.len() as u64, date, content: Some(checksum(bytes)) })
    };
    write().map_err(|e: io::Error| {
        let _ = fs::remove_file(&temporary);
        e.into()
    })
}

/// Waits until a file is really on the disk. Drives in a network only know the simpler way.
fn sync(file: &File) -> io::Result<()> {
    file.sync_all().or_else(|_| Ok(rustix::fs::fsync(file)?))
}

/// Gives a new file what the old one has besides its contents: who may read it, when it was made, and the Finder's
/// tags and comments.
fn keep_details(old: &Path, about: &Metadata, new: &Path, file: &File) {
    // Not every drive can store all of this. That's no reason not to save.
    for name in xattr::list(old).into_iter().flatten() {
        // Those with a "#" are the Mac's own, and most of them are only about the old file.
        if let Ok(Some(value)) = xattr::get(old, &name)
            && !name.to_string_lossy().contains('#')
        {
            _ = xattr::set(new, &name, &value);
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(created) = about.created() {
        _ = file.set_times(std::os::darwin::fs::FileTimesExt::set_created(FileTimes::new(), created));
    }
    _ = fs::set_permissions(new, about.permissions());
}

#[cfg(test)]
mod tests {
    /// Some drives can't say when something has really arrived, such as those in a network.
    #[test]
    fn every_drive_can_be_saved_to() {
        // The folder with this Mac's devices is such a place, too.
        let devices = std::fs::File::open("/dev").unwrap();
        assert!(devices.sync_all().is_err());
        super::sync(&devices).unwrap();
    }
}
