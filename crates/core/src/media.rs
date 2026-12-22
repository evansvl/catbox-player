//! Reading local audio files.

use std::fmt::Write as _;
use std::io::{Read, Seek};
use std::path::Path;

use lofty::prelude::*;
use sha2::{Digest, Sha256};

use crate::{Error, Loudness, Result};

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

/// What an audio file carries besides sound.
#[derive(Debug, Default)]
pub struct Embedded {
    /// The front cover, or another picture, as an encoded image.
    pub cover: Option<Vec<u8>>,
    /// Timestamps may be included.
    pub lyrics: Option<String>,
}

pub fn read_embedded(source: impl Read + Seek) -> Option<Embedded> {
    let file = lofty::probe::Probe::new(std::io::BufReader::new(source))
        .guess_file_type()
        .ok()?
        // These need the whole file, which may not be there.
        .options(lofty::config::ParseOptions::new().read_properties(false))
        .read()
        .ok()?;
    let pictures = || file.tags().iter().flat_map(|tag| tag.pictures());
    let front = pictures().find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront);
    let cover = front
        .or_else(|| pictures().next())
        .map(|picture| picture.data().to_vec());
    let mut lyrics: Vec<&str> = [ItemKey::Lyrics, ItemKey::UnsyncLyrics]
        .into_iter()
        .flat_map(|key| file.tags().iter().filter_map(move |t| t.get_string(key)))
        .filter(|text| !text.trim().is_empty())
        .collect();
    // Those with timestamps are worth more.
    lyrics.sort_by_key(|text| crate::lyrics::parse(text).iter().all(|l| l.time.is_none()));
    let lyrics = lyrics.first().map(|text| (*text).to_owned());
    Some(Embedded { cover, lyrics })
}

/// ReplayGain tags, if there are any.
pub fn read_loudness(source: impl Read + Seek) -> Option<Loudness> {
    let file = lofty::probe::Probe::new(std::io::BufReader::new(source))
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let number = |key: ItemKey| {
        let text = file.tags().iter().find_map(|t| t.get_string(key))?;
        parse_decibels(text)
    };
    Some(Loudness {
        gain: number(ItemKey::ReplayGainTrackGain)?,
        peak: number(ItemKey::ReplayGainTrackPeak),
        album_gain: number(ItemKey::ReplayGainAlbumGain),
        album_peak: number(ItemKey::ReplayGainAlbumPeak),
    })
}

/// `-7.32 dB`, also without the unit.
fn parse_decibels(text: &str) -> Option<f32> {
    let number = text.trim().trim_end_matches(['d', 'D', 'b', 'B']).trim();
    let number: f32 = number.replace(',', ".").parse().ok()?;
    (number.abs() < 100.0).then_some(number)
}

#[cfg(test)]
#[test]
fn reads_replay_gain_numbers() {
    assert_eq!(parse_decibels("-7.32 dB"), Some(-7.32));
    assert_eq!(parse_decibels("+1,5"), Some(1.5));
    assert_eq!(parse_decibels("0.988"), Some(0.988));
    for wrong in ["", "dB", "NaN", "inf dB", "1e9"] {
        assert_eq!(parse_decibels(wrong), None, "{wrong}");
    }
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
