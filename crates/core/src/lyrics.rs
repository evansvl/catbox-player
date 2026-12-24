//! Song lyrics: making sense of the text and finding it online.

use std::collections::HashSet;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::RETRY_AFTER;
use serde::Deserialize;

use crate::{Error, Result, Track};

const SERVICE: &str = "https://lrclib.net/api/search";
/// How far a recording may differ in length and still count as the same.
const SAME_LENGTH_S: f64 = 3.0;
/// The same for lyrics with timestamps if there are no closer ones. Most often
/// only the silence at the end differs.
const NEARLY_SAME_LENGTH_S: f64 = 8.0;
/// Another version of a song has other words, or the same at other times.
const VERSIONS: [&str; 12] = [
    "remix",
    "live",
    "acoustic",
    "instrumental",
    "karaoke",
    "cover",
    "slowed",
    "sped",
    "nightcore",
    "demo",
    "edit",
    "mix",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// When the line is sung, if known.
    pub time: Option<Duration>,
    pub text: String,
}

/// Splits lyrics into lines, understanding LRC timestamps. Either all lines
/// have a time, in order, or none does.
pub fn parse(text: &str) -> Vec<Line> {
    let mut timed = Vec::new();
    let mut plain = Vec::new();
    let mut offset_ms = 0i64;
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some((inside, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(time) = parse_time(inside) else {
                break;
            };
            times.push(time);
            rest = after.trim_start();
        }
        if times.is_empty() {
            match parse_tag(rest) {
                Some(("offset", value)) => offset_ms = value.parse().unwrap_or(0),
                Some(_) => {}
                None => plain.push(Line {
                    time: None,
                    text: rest.to_owned(),
                }),
            }
            continue;
        }
        let text = without_word_times(rest);
        timed.extend(times.into_iter().map(|time| (time, text.clone())));
    }
    if timed.is_empty() {
        let blank = |line: &Line| line.text.is_empty();
        let start = plain.iter().take_while(|l| blank(l)).count();
        plain.drain(..start);
        let end = plain.iter().rev().take_while(|l| blank(l)).count();
        plain.truncate(plain.len() - end);
        return plain;
    }
    timed.sort_by_key(|(time, _)| *time);
    timed
        .into_iter()
        .map(|(time, text)| Line {
            // A positive offset makes lyrics appear sooner.
            time: Some(Duration::from_millis(
                (time.as_millis() as i64 - offset_ms).max(0) as u64,
            )),
            text,
        })
        .collect()
}

/// `mm:ss`, `mm:ss.xx` or `mm:ss:xx`.
fn parse_time(text: &str) -> Option<Duration> {
    let (minutes, seconds) = text.trim().split_once(':')?;
    let seconds = seconds.replacen(':', ".", 1);
    if !seconds.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let minutes: u32 = minutes.parse().ok()?;
    let seconds: f64 = seconds.parse().ok()?;
    Duration::try_from_secs_f64(f64::from(minutes) * 60.0 + seconds).ok()
}

/// A line like `[ar:Someone]`. Headings such as `[Verse 1: Someone]` are text.
fn parse_tag(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.strip_prefix('[')?.strip_suffix(']')?.split_once(':')?;
    [
        "ar", "ti", "al", "au", "lr", "by", "re", "ve", "tool", "length", "offset", "la", "id", "#",
    ]
    .into_iter()
    .find(|known| known.eq_ignore_ascii_case(name.trim()))
    .map(|known| (known, value.trim()))
}

/// Removes the `<mm:ss.xx>` marks some files have before every word.
fn without_word_times(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        rest = match from[1..].split_once('>') {
            Some((inside, after)) if parse_time(inside).is_some() => after,
            _ => {
                out.push('<');
                &from[1..]
            }
        };
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lyrics offered by the online service.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: f64,
    /// Whether `text` has timestamps.
    pub synced: bool,
    pub text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    track_name: Option<String>,
    artist_name: Option<String>,
    album_name: Option<String>,
    duration: Option<f64>,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Answer {
    /// `None` for recordings without words.
    fn into_found(self) -> Option<Found> {
        let given = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
        let (synced, text) = match given(self.synced_lyrics) {
            Some(text) => (true, text),
            None => (false, given(self.plain_lyrics)?),
        };
        Some(Found {
            title: self.track_name.unwrap_or_default(),
            artist: self.artist_name.unwrap_or_default(),
            album: self.album_name.unwrap_or_default(),
            seconds: self.duration.unwrap_or_default(),
            synced,
            text,
        })
    }
}

/// Client for <https://lrclib.net>, a free lyrics database. It is told what is
/// searched for and nothing else.
#[derive(Clone)]
pub struct Finder {
    http: Client,
}

impl Finder {
    pub fn new() -> Result<Self> {
        let http = crate::http::builder()
            .user_agent(concat!("music-player/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { http })
    }

    /// Looks for any of the words in titles, artists and albums.
    pub fn search(&self, query: &str) -> Result<Vec<Found>> {
        self.ask(&[("q", query)])
    }

    /// Lyrics of this very recording, or nothing rather than a wrong guess.
    /// Those with timestamps are looked for in more than one way.
    pub fn find(&self, track: &Track) -> Result<Option<Found>> {
        let Some(artist) = track.artist.as_deref() else {
            return Ok(None);
        };
        let seconds = track.duration_ms as f64 / 1000.0;
        let mut found = self.ask(&[("track_name", &track.title), ("artist_name", artist)])?;
        let first = best(&found, seconds);
        if first.as_ref().is_some_and(|f| f.synced) {
            return Ok(first);
        }
        // Artists are often written in another way, or guests are left out.
        let query = format!(
            "{} {}",
            bare(&track.title),
            track.main_artist().unwrap_or(artist)
        );
        match self.search(&query) {
            Ok(more) => found.extend(more.into_iter().filter(|f| is_of(f, track))),
            Err(error) if first.is_none() => return Err(error),
            Err(_) => {}
        }
        Ok(best(&found, seconds))
    }

    fn ask(&self, parameters: &[(&str, &str)]) -> Result<Vec<Found>> {
        let url = reqwest::Url::parse_with_params(SERVICE, parameters)
            .map_err(|e| Error::Lyrics(e.to_string()))?;
        let response = self.http.get(url).send()?;
        match response.status() {
            status if status.is_success() => {}
            StatusCode::TOO_MANY_REQUESTS => {
                let wait = response.headers().get(RETRY_AFTER);
                let wait = wait.and_then(|v| v.to_str().ok()).unwrap_or("60");
                return Err(Error::Lyrics(format!(
                    "too many searches, try again in {wait} s"
                )));
            }
            status => return Err(Error::Lyrics(format!("answered {}", status.as_u16()))),
        }
        let answers: Vec<Answer> = serde_json::from_str(&response.text()?)?;
        Ok(answers.into_iter().filter_map(Answer::into_found).collect())
    }
}

/// Of the recordings of the right length, one with timestamps if possible,
/// then the closest.
fn best(found: &[Found], seconds: f64) -> Option<Found> {
    let off = |f: &Found| (f.seconds - seconds).abs();
    let rank = |f: &Found| match f.synced {
        true if off(f) <= SAME_LENGTH_S => Some(0),
        true if off(f) <= NEARLY_SAME_LENGTH_S => Some(1),
        false if off(f) <= SAME_LENGTH_S => Some(2),
        _ => None,
    };
    let fitting = found.iter().filter_map(|f| Some((rank(f)?, f)));
    let best = fitting.min_by(|(a, f), (b, g)| a.cmp(b).then(off(f).total_cmp(&off(g))));
    best.map(|(_, f)| f.clone())
}

fn words(text: &str) -> HashSet<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

/// A title without what is in brackets, such as guests or "Official Video".
fn bare(title: &str) -> &str {
    let end = title.find(['(', '[']).unwrap_or(title.len());
    let start = title[..end].trim();
    if start.is_empty() { title } else { start }
}

/// Whether a free search has found the song that was meant.
fn is_of(found: &Found, track: &Track) -> bool {
    let (title, all) = (words(&found.title), words(&track.title));
    let named = title.union(&words(&found.artist)).cloned().collect();
    let artist = words(track.main_artist().unwrap_or_default());
    // Both ways, or "Song" would be "Song of Another".
    let known: HashSet<_> = track.artists().into_iter().flat_map(words).collect();
    let version = |word: &str| title.contains(word) != all.contains(word);
    words(bare(&track.title)).is_subset(&named)
        && artist.is_subset(&named)
        && words(bare(&found.title))
            .iter()
            .all(|w| all.contains(w) || known.contains(w))
        && !VERSIONS.iter().any(|word| version(word))
}

/// Whether two texts are the lyrics of one song, maybe with small differences.
pub fn same_words(a: &str, b: &str) -> bool {
    let words = |text| -> HashSet<String> {
        let lines = parse(text);
        lines.iter().flat_map(|line| words(&line.text)).collect()
    };
    let (a, b) = (words(a), words(b));
    let common = a.intersection(&b).count();
    common > 0 && common * 10 >= a.len().max(b.len()) * 6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<(Option<u128>, String)> {
        parse(text)
            .into_iter()
            .map(|l| (l.time.map(|t| t.as_millis()), l.text))
            .collect()
    }

    #[test]
    fn timed_lyrics_are_sorted_and_cleaned() {
        let text = "[ar:Someone]\n[offset:+500]\n[01:02.50][00:10.00]Chorus\n\
                    [00:05:25]<00:05.25>One <00:06.00>two\n[00:20]\nnot timed\n";
        assert_eq!(
            lines(text),
            [
                (Some(4750), "One two".into()),
                (Some(9500), "Chorus".into()),
                (Some(19500), String::new()),
                (Some(62000), "Chorus".into()),
            ]
        );
    }

    #[test]
    fn plain_lyrics_keep_headings_and_gaps() {
        let text = "\n[Verse 1: Someone]\r\nI <3 you\n\n[Chorus]\nla\n\n";
        let expected = ["[Verse 1: Someone]", "I <3 you", "", "[Chorus]", "la"];
        assert_eq!(lines(text), expected.map(|l| (None, l.to_owned())));
        assert!(parse(" \n").is_empty());
    }

    #[test]
    fn the_right_recording_is_preferred() {
        let json = r#"[
            {"trackName":"far","duration":300,"syncedLyrics":"[00:01.00]x"},
            {"trackName":"plain","duration":200,"plainLyrics":"x"},
            {"trackName":"synced","duration":202,"plainLyrics":"x","syncedLyrics":"[00:01.00]x"},
            {"trackName":"none","duration":200,"plainLyrics":null,"syncedLyrics":null}
        ]"#;
        let answers: Vec<Answer> = serde_json::from_str(json).unwrap();
        let found: Vec<_> = answers.into_iter().filter_map(Answer::into_found).collect();
        assert_eq!(found.len(), 3);
        assert_eq!(best(&found, 200.0).unwrap().title, "synced");
        assert_eq!(best(&found, 100.0), None);
        // A little off, but with times.
        assert_eq!(best(&found[..2], 200.0).unwrap().title, "plain");
        assert_eq!(best(&found[..2], 295.0).unwrap().title, "far");
        assert_eq!(best(&found[1..], 196.0).unwrap().title, "synced");
    }

    #[test]
    fn a_free_search_does_not_bring_another_song() {
        let track: Track = serde_json::from_value(serde_json::json!({
            "file": "a.mp3", "sha256": "", "title": "Sunny Day (feat. C)", "artist": "The A, B",
        }))
        .unwrap();
        let fits = |title: &str, artist: &str| {
            let found = Found {
                title: title.into(),
                artist: artist.into(),
                album: String::new(),
                seconds: 1.0,
                synced: true,
                text: String::new(),
            };
            is_of(&found, &track)
        };
        assert!(fits("Sunny Day", "The A & B"));
        assert!(fits("The A, B - Sunny Day (Official Video)", "Uploader"));
        assert!(!fits("Sunny Day (Remix)", "The A"));
        assert!(!fits("Sunny Day", "Somebody"));
        assert!(!fits("Sunny Day Blues", "The A"));
        assert!(!fits("Sunny", "The A"));
    }

    #[test]
    fn the_same_words_are_recognized() {
        let plain = "One two three\nfour, five";
        assert!(same_words(
            plain,
            "[00:01.00]one two three\n[00:02.00]four five six"
        ));
        assert!(!same_words(plain, "[00:01.00]something else one"));
        assert!(!same_words("", ""));
    }
}
