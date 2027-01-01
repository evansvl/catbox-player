//! Files that come from other sites without tags.

use std::path::Path;

use catbox_core::imported;
use catbox_core::media::{self, NewTags};

use crate::Result;

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Named {
    pub title: String,
    pub artist: String,
}

/// What a track is called, from its title on another site and who put it there.
#[uniffi::export]
pub fn upload_names(title: &str, uploader: &str) -> Named {
    let (artist, title) = imported::names(title, uploader);
    Named { title, artist }
}

/// Writes tags into a file. `cover` is the path of a JPEG.
#[uniffi::export]
pub fn tag(path: &str, title: &str, artist: &str, cover: Option<String>) -> Result<()> {
    let tags = NewTags {
        title: title.to_owned(),
        artist: artist.to_owned(),
        cover: cover.map(std::fs::read).transpose()?,
        ..NewTags::default()
    };
    Ok(media::write_tags(Path::new(path), &tags)?)
}
