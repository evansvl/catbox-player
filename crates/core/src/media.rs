//! Reading local audio files.

use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

use lofty::prelude::*;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

const AUDIO_EXTENSIONS: [&str; 9] = [
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "aiff",
];

/// Lowercase extension if this looks like a supported audio file.
pub fn audio_extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    AUDIO_EXTENSIONS
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(ext))
}

#[derive(Debug, Default)]
pub(crate) struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub duration_ms: u64,
}

pub(crate) fn read_tags(path: &Path) -> Result<Tags> {
    let file = lofty::read_from_path(path).map_err(|e| Error::Tags {
        path: path.into(),
        message: e.to_string(),
    })?;
    let mut tags = Tags {
        duration_ms: file.properties().duration().as_millis() as u64,
        ..Tags::default()
    };
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        let text = |value: Option<std::borrow::Cow<'_, str>>| {
            value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
        };
        tags.title = text(tag.title());
        tags.artist = text(tag.artist());
        tags.album = text(tag.album());
        tags.track_number = tag.track();
        tags.disc_number = tag.disk();
    }
    Ok(tags)
}

/// Hex SHA-256 and size of a file.
pub(crate) fn hash_file(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::file(path, e))?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| Error::file(path, e))?;
        if n == 0 {
            return Ok((hex(&hash.finalize()), size));
        }
        hash.update(&buffer[..n]);
        size += n as u64;
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
