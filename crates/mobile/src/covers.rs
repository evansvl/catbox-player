//! Smaller copies of covers on disk. An album has one for all of its tracks.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use catbox_core::Track;

/// Enough for the width of most screens.
const SIZE: u32 = 1000;

/// The picture kept for a track, `Some(None)` if it is known to have none.
pub fn known(dir: &Path, track: &Track) -> Option<Option<PathBuf>> {
    let picture = path(dir, track);
    // It is empty if the phone went off before it was really written.
    if picture.metadata().is_ok_and(|file| file.len() > 0) {
        return Some(Some(picture));
    }
    missing(dir, track).is_file().then_some(None)
}

/// Writes down the cover found in a track, or that there is none.
pub fn keep(dir: &Path, track: &Track, cover: Option<Vec<u8>>) -> std::io::Result<Option<PathBuf>> {
    let picture = cover.and_then(|data| image::load_from_memory(&data).ok());
    let Some(picture) = picture else {
        std::fs::write(missing(dir, track), "")?;
        return Ok(None);
    };
    let small = if picture.width().max(picture.height()) > SIZE {
        picture.thumbnail(SIZE, SIZE)
    } else {
        picture
    };
    // Written aside first, so that nobody sees half of it.
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let draft = dir.join(format!("{}.tmp", LAST.fetch_add(1, Ordering::Relaxed)));
    let path = path(dir, track);
    small
        .to_rgb8()
        .save_with_format(&draft, image::ImageFormat::Jpeg)
        .map_err(std::io::Error::other)?;
    let written = std::fs::OpenOptions::new().append(true).open(&draft)?;
    written.sync_all()?;
    std::fs::rename(&draft, &path)?;
    Ok(Some(path))
}

fn path(dir: &Path, track: &Track) -> PathBuf {
    let name = match track.album.as_deref() {
        Some(album) if !album.is_empty() => {
            // Any text can be in a name, so it is written as numbers.
            let artist = track.main_artist().unwrap_or_default().to_lowercase();
            let hash = crate::hash(&format!("{artist}\n{album}"));
            format!("album-{hash:016x}")
        }
        _ => track.file.to_string(),
    };
    dir.join(format!("{name}.jpg"))
}

fn missing(dir: &Path, track: &Track) -> PathBuf {
    dir.join(format!("{}.none", track.file))
}
