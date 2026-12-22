//! Makes tracks equally loud: decides by how much to change each, and measures
//! those nothing is known about.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

use catbox_core::media::read_loudness;
use catbox_core::{Downloader, FileName, Loudness, Track};

use crate::playback::Source;

/// What ReplayGain aims at, in LUFS.
const TARGET: f32 = -18.0;
/// For a track not measured yet when nothing else is known: recordings of the
/// last decades are about this much louder than the target.
const USUAL_GAIN: f32 = -8.0;
const MAX_PREAMP: f32 = 12.0;
/// Near silence is not worth raising further: only its noise would be heard.
const MAX_BOOST: f32 = 15.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Off,
    /// Every track is equally loud.
    Track,
    /// Albums are, and keep the differences between their tracks.
    Album,
}

impl Mode {
    /// As numbered in the interface.
    pub fn from_number(number: i32) -> Self {
        match number {
            1 => Self::Track,
            2 => Self::Album,
            _ => Self::Off,
        }
    }
}

/// Factors to play tracks with.
pub struct Gains {
    known: HashMap<FileName, f32>,
    other: f32,
}

impl Default for Gains {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            other: 1.0,
        }
    }
}

impl Gains {
    /// `preamp` in dB is added to every track.
    pub fn new(
        mode: Mode,
        preamp: f32,
        tracks: &[Track],
        measured: &HashMap<FileName, Loudness>,
    ) -> Self {
        if mode == Mode::Off {
            return Self::default();
        }
        let preamp = preamp.clamp(-MAX_PREAMP, MAX_PREAMP);
        let albums = match mode {
            Mode::Album => albums(tracks, measured),
            _ => HashMap::new(),
        };
        let mut sum = 0.0;
        let known: HashMap<_, _> = tracks
            .iter()
            .filter_map(|track| {
                let own = measured.get(&track.file)?;
                let (gain, peak) = album_of(track)
                    .and_then(|album| albums.get(&album).copied())
                    .unwrap_or((own.gain, own.peak.unwrap_or(1.0)));
                sum += gain;
                Some((track.file.clone(), factor(gain + preamp, peak)))
            })
            .collect();
        let usual = match known.len() {
            0 => USUAL_GAIN,
            count => sum / count as f32,
        };
        Self {
            other: factor(usual + preamp, 1.0),
            known,
        }
    }

    pub fn of(&self, file: &FileName) -> f32 {
        self.known.get(file).copied().unwrap_or(self.other)
    }
}

/// Quiet tracks are only raised as far as their peaks allow.
fn factor(gain: f32, peak: f32) -> f32 {
    let most = 1.0 / peak.clamp(0.01, 4.0);
    10f32.powf(gain.clamp(-40.0, MAX_BOOST) / 20.0).min(most)
}

type Album<'a> = (Option<&'a str>, &'a str);

fn album_of(track: &Track) -> Option<Album<'_>> {
    Some((track.main_artist(), track.album.as_deref()?))
}

/// Gain and peak of each album, from the tags or from its measured tracks.
fn albums<'a>(
    tracks: &'a [Track],
    measured: &HashMap<FileName, Loudness>,
) -> HashMap<Album<'a>, (f32, f32)> {
    let mut parts: HashMap<_, Vec<(&Track, &Loudness)>> = HashMap::new();
    for track in tracks {
        if let (Some(album), Some(loudness)) = (album_of(track), measured.get(&track.file)) {
            parts.entry(album).or_default().push((track, loudness));
        }
    }
    let whole = |parts: Vec<(&Track, &Loudness)>| {
        let largest = |peaks: &mut dyn Iterator<Item = f32>| peaks.reduce(f32::max);
        let peak = largest(&mut parts.iter().filter_map(|(_, l)| l.album_peak))
            .or_else(|| largest(&mut parts.iter().filter_map(|(_, l)| l.peak)));
        let tagged = parts.iter().find_map(|(_, l)| l.album_gain);
        let gain = tagged.unwrap_or_else(|| {
            // The average is over energy, and long tracks count for more.
            let (mut energy, mut length) = (0.0, 0.0);
            for (track, loudness) in &parts {
                let duration = track.duration_ms.max(1) as f32;
                energy += 10f32.powf((TARGET - loudness.gain) / 10.0) * duration;
                length += duration;
            }
            TARGET - 10.0 * (energy / length).log10()
        });
        (gain, peak.unwrap_or(1.0))
    };
    let albums = parts.into_iter();
    albums.map(|(album, parts)| (album, whole(parts))).collect()
}

struct Request {
    track: Track,
    downloader: Downloader,
    /// Otherwise only if it is on disk already.
    wait_for_download: bool,
}

/// A thread that measures one track at a time.
pub struct Measurer {
    waiting: Arc<(Mutex<VecDeque<Request>>, Condvar)>,
}

impl Measurer {
    /// `on_done` runs on that thread.
    pub fn start(on_done: impl Fn(FileName, Loudness) + Send + 'static) -> Self {
        let waiting = Arc::<(Mutex<VecDeque<Request>>, Condvar)>::default();
        let queue = waiting.clone();
        std::thread::spawn(move || {
            loop {
                let request = {
                    let (requests, added) = &*queue;
                    let mut requests = requests.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        match requests.pop_front() {
                            Some(request) => break request,
                            None => {
                                requests = added.wait(requests).unwrap_or_else(|e| e.into_inner());
                            }
                        }
                    }
                };
                if let Some(loudness) = examine(&request) {
                    on_done(request.track.file, loudness);
                }
            }
        });
        Self { waiting }
    }

    /// Measures a track that is about to be heard before all others.
    pub fn soon(&self, track: Track, downloader: Downloader) {
        self.add(track, downloader, true);
    }

    /// Measures a track once there is nothing better to do.
    pub fn later(&self, track: Track, downloader: Downloader) {
        self.add(track, downloader, false);
    }

    fn add(&self, track: Track, downloader: Downloader, soon: bool) {
        let (requests, added) = &*self.waiting;
        let mut requests = requests.lock().unwrap_or_else(|e| e.into_inner());
        requests.retain(|r| r.track.file != track.file);
        let request = Request {
            track,
            downloader,
            wait_for_download: soon,
        };
        if soon {
            requests.push_front(request);
        } else {
            requests.push_back(request);
        }
        added.notify_one();
    }
}

/// Trusts the tags, and listens to the track if there are none.
fn examine(request: &Request) -> Option<Loudness> {
    let Request {
        track, downloader, ..
    } = request;
    if !request.wait_for_download && downloader.cache().get(&track.file).is_none() {
        return None;
    }
    let open = || downloader.open_behind(track, Arc::default()).ok();
    if let Some(tagged) = read_loudness(open()?) {
        return Some(tagged);
    }
    let source = Box::new(Source(open()?));
    let measured = catbox_audio::measure(source, track.file.extension()).ok()??;
    Some(Loudness {
        gain: TARGET - measured.lufs,
        peak: Some(measured.peak),
        album_gain: None,
        album_peak: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(name: &str, album: Option<&str>, minutes: u64) -> Track {
        serde_json::from_value(serde_json::json!({
            "file": name, "title": name, "album": album,
            "duration_ms": minutes * 60_000, "sha256": "",
        }))
        .unwrap()
    }

    fn loudness(gain: f32, peak: f32) -> Loudness {
        Loudness {
            gain,
            peak: Some(peak),
            album_gain: None,
            album_peak: None,
        }
    }

    fn decibels(gains: &Gains, name: &str) -> f32 {
        20.0 * gains.of(&name.parse().unwrap()).log10()
    }

    #[test]
    fn every_mode_does_its_own() {
        let tracks = [
            track("aaaaaa.mp3", Some("A"), 1),
            track("bbbbbb.mp3", Some("A"), 1),
            track("cccccc.mp3", None, 1),
            track("dddddd.mp3", None, 1),
        ];
        let measured = HashMap::from([
            ("aaaaaa.mp3".parse().unwrap(), loudness(-10.0, 1.0)),
            ("bbbbbb.mp3".parse().unwrap(), loudness(-4.0, 1.0)),
            ("cccccc.mp3".parse().unwrap(), loudness(6.0, 0.7)),
        ]);
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.05, "{a} is not {b}");

        let off = Gains::new(Mode::Off, 6.0, &tracks, &measured);
        assert_eq!(off.of(&tracks[0].file), 1.0);

        let by_track = Gains::new(Mode::Track, 2.0, &tracks, &measured);
        near(decibels(&by_track, "aaaaaa.mp3"), -8.0);
        near(decibels(&by_track, "bbbbbb.mp3"), -2.0);
        // Limited by the peak: 6 + 2 dB would clip.
        near(decibels(&by_track, "cccccc.mp3"), 3.1);
        // Not measured, so like the others on average.
        near(decibels(&by_track, "dddddd.mp3"), -8.0 / 3.0 + 2.0);

        let by_album = Gains::new(Mode::Album, 0.0, &tracks, &measured);
        // Between the two, closer to the louder one.
        near(decibels(&by_album, "aaaaaa.mp3"), -7.96);
        near(decibels(&by_album, "bbbbbb.mp3"), -7.96);
        near(decibels(&by_album, "cccccc.mp3"), 3.1);
    }

    #[test]
    fn nothing_measured_yet() {
        let gains = Gains::new(Mode::Track, 0.0, &[], &HashMap::new());
        assert!((decibels(&gains, "aaaaaa.mp3") - USUAL_GAIN).abs() < 0.01);
    }
}
