use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::names::{self, Field};
use crate::{Error, Result};

/// A file name as catbox assigns it, for example `eh871k.mp3`.
///
/// Names arrive from the network and are used in URLs and in cache paths, so
/// only `[A-Za-z0-9]+.[A-Za-z0-9]+` is accepted.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FileName(String);

impl FileName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn extension(&self) -> &str {
        self.0.rsplit_once('.').map_or("", |(_, ext)| ext)
    }
}

impl fmt::Display for FileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for FileName {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
        match value.split_once('.') {
            Some((stem, ext)) if value.len() <= 64 && ok(stem) && ok(ext) => {
                Ok(Self(value.to_owned()))
            }
            _ => Err(Error::Invalid(format!("bad catbox file name: {value:?}"))),
        }
    }
}

impl TryFrom<String> for FileName {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}

impl From<FileName> for String {
    fn from(value: FileName) -> Self {
        value.0
    }
}

/// How loud a track is, in the terms of ReplayGain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Loudness {
    /// What to change the volume by, in dB, to bring it to -18 LUFS.
    pub gain: f32,
    /// Largest sample; 1.0 is full scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak: Option<f32>,
    /// The same for the whole album, if the tags tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_gain: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_peak: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Also the track's id in likes and playlists.
    pub file: FileName,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// One or several, as the tags have them. An empty one says that the file
    /// was looked at and has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub size: u64,
    /// Lowercase hex SHA-256 of the file.
    pub sha256: String,
    /// When it was added, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    /// Fields written by newer versions, kept so that an edit here does not
    /// drop them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Track {
    /// Everyone who takes part; the main artist comes first.
    pub fn artists(&self) -> Vec<&str> {
        names::artists(self.artist.as_deref(), &self.title)
    }

    /// The one an album belongs to, whoever is a guest on a track of it.
    pub fn main_artist(&self) -> Option<&str> {
        let artist = self.artist.as_deref()?;
        Some(
            names::artists(Some(artist), "")
                .first()
                .copied()
                .unwrap_or(artist),
        )
    }

    pub fn genres(&self) -> Vec<&str> {
        names::genres(self.genre.as_deref().unwrap_or_default())
    }

    /// Whether title, artist, album and genre together contain every word. A
    /// word can be bound to one of them, as in `genre:rock`.
    pub fn matches(&self, query: &str) -> bool {
        let words = names::words(query);
        if words.is_empty() {
            return true;
        }
        let lower = |text: &Option<String>| text.as_deref().unwrap_or_default().to_lowercase();
        let title = self.title.to_lowercase();
        let (artist, album) = (lower(&self.artist), lower(&self.album));
        let genre = lower(&self.genre);
        words.iter().all(|word| {
            let has = |text: &String| text.contains(&word.text);
            match word.field {
                // Guests are often in the title only.
                Some(Field::Artist) => {
                    has(&artist) || self.artists().iter().any(|a| has(&a.to_lowercase()))
                }
                Some(Field::Title) => has(&title),
                Some(Field::Album) => has(&album),
                Some(Field::Genre) => has(&genre),
                None => [&title, &artist, &album, &genre].into_iter().any(has),
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    /// Stored as the record id, not in the value.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tracks: Vec<FileName>,
    /// The public album on catbox it was shared as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_cannot_escape_the_cache() {
        assert!("eh871k.mp3".parse::<FileName>().is_ok());
        for bad in [
            "", "a", ".mp3", "a.", "../a.mp3", "a/b.mp3", "a.b.mp3", "a.mp3?x",
        ] {
            assert!(bad.parse::<FileName>().is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_fields_survive() {
        let json = r#"{"file":"a.mp3","title":"t","sha256":"00","mood":"calm"}"#;
        let track: Track = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_value(&track).unwrap()["mood"], "calm");
    }
}
