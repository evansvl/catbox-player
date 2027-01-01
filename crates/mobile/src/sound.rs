//! The sound on its way to the speaker: equalizer, and equal loudness. Samples
//! are those of Android, 16 bits each, the lower byte first.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use catbox_core::leveling::{self, Gains, Mode};
use catbox_core::media::read_loudness;
use catbox_core::{FileName, Loudness};
use catbox_sound::equalizer::{Equalizer, STEP_FRAMES, headroom};
use catbox_sound::{BANDS, FREQUENCIES, MAX_BAND_GAIN, Meter, PRESETS};

use crate::{Core, Result, lock, name};

#[derive(Clone, Copy, Debug, PartialEq, uniffi::Enum)]
pub enum Leveling {
    Off,
    /// Every track is equally loud.
    Track,
    /// Albums are, and keep the differences between their tracks.
    Album,
}

/// A setting of the equalizer, in dB from low to high.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Preset {
    pub name: String,
    pub gains: Vec<f32>,
}

#[uniffi::export]
pub fn presets() -> Vec<Preset> {
    let preset = |(name, gains): &(&str, [f32; BANDS])| Preset {
        name: (*name).to_owned(),
        gains: gains.to_vec(),
    };
    PRESETS.iter().map(preset).collect()
}

/// Of the bands of the equalizer, in Hz.
#[uniffi::export]
pub fn frequencies() -> Vec<f32> {
    FREQUENCIES.to_vec()
}

/// What all sound goes through.
#[derive(uniffi::Object)]
pub struct SoundFilter {
    wanted: Mutex<Wanted>,
    running: Mutex<Running>,
}

#[derive(Clone, Copy)]
struct Wanted {
    bands: [f32; BANDS],
    boost: f32,
}

impl Wanted {
    /// What to multiply the sound by.
    fn factor(&self) -> f32 {
        headroom(&self.bands) * self.boost
    }
}

struct Running {
    equalizer: Equalizer,
    channels: usize,
    /// Makes room for what the equalizer raises, and raises all if wanted.
    factor: f32,
    /// Frames since the last step.
    frame: usize,
}

#[uniffi::export]
impl SoundFilter {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            wanted: Mutex::new(Wanted {
                bands: [0.0; BANDS],
                boost: 1.0,
            }),
            running: Mutex::new(Running {
                equalizer: Equalizer::new(48_000),
                channels: 2,
                factor: 1.0,
                frame: 0,
            }),
        })
    }

    /// Heard as soon as what is buffered has played.
    pub fn set_bands(&self, gains: Vec<f32>) {
        let limited = |gain: f32| gain.clamp(-MAX_BAND_GAIN, MAX_BAND_GAIN);
        let mut wanted = [0.0; BANDS];
        for (band, gain) in wanted.iter_mut().zip(gains) {
            *band = if gain.is_finite() { limited(gain) } else { 0.0 };
        }
        lock(&self.wanted).bands = wanted;
    }

    /// Makes quiet tracks louder than they are. From 1 on.
    pub fn set_boost(&self, factor: f32) {
        lock(&self.wanted).boost = factor.clamp(1.0, 10.0);
    }

    /// Call before sound of another kind comes, or from another place.
    /// `channels` is one or two.
    pub fn start(&self, rate: u32, channels: u32) {
        let wanted = *lock(&self.wanted);
        let mut running = lock(&self.running);
        let mut equalizer = Equalizer::new(rate);
        // Nothing is heard yet, so it need not come softly.
        for _ in 0..(2.0 * MAX_BAND_GAIN) as usize {
            equalizer.follow(|band| wanted.bands[band]);
        }
        *running = Running {
            equalizer,
            channels: channels.clamp(1, 2) as usize,
            factor: wanted.factor(),
            frame: 0,
        };
    }

    pub fn process(&self, mut sound: Vec<u8>) -> Vec<u8> {
        /// Small enough not to click.
        const STEP: f32 = 0.01;
        let wanted = *lock(&self.wanted);
        let mut running = lock(&self.running);
        let Running {
            equalizer,
            channels,
            factor,
            frame,
        } = &mut *running;
        let target = wanted.factor();
        for bytes in sound.chunks_exact_mut(2 * *channels) {
            if frame.is_multiple_of(STEP_FRAMES) {
                equalizer.follow(|band| wanted.bands[band]);
                *factor += (target - *factor).clamp(-STEP, STEP);
            }
            *frame += 1;
            let sample = |at: usize| f32::from(i16::from_le_bytes([bytes[at], bytes[at + 1]]));
            let left = sample(0);
            let right = if *channels == 2 { sample(2) } else { left };
            let out = equalizer.process([left, right]);
            for (bytes, sample) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(out) {
                let sample = (sample * *factor).round() as i16;
                *bytes = sample.to_le_bytes();
            }
        }
        sound
    }
}

/// Factors to play tracks with.
#[derive(uniffi::Object)]
pub struct Levels(Gains);

#[uniffi::export]
impl Levels {
    pub fn of(&self, file: &str) -> f32 {
        name(file).map_or(1.0, |file| self.0.of(&file))
    }
}

/// Listens to a whole track to tell how loud it is.
#[derive(uniffi::Object)]
pub struct LoudnessMeter(Mutex<Meter>);

#[uniffi::export]
impl LoudnessMeter {
    #[uniffi::constructor]
    pub fn new(rate: u32, channels: u32) -> Result<Arc<Self>> {
        let meter = Meter::new(channels, rate).map_err(std::io::Error::other)?;
        Ok(Arc::new(Self(Mutex::new(meter))))
    }

    pub fn add(&self, sound: Vec<u8>) -> Result<()> {
        let (samples, _) = sound.as_chunks::<2>();
        let samples: Vec<i16> = samples.iter().map(|b| i16::from_le_bytes(*b)).collect();
        Ok(lock(&self.0)
            .add_i16(&samples)
            .map_err(std::io::Error::other)?)
    }
}

#[uniffi::export]
impl Core {
    /// `preamp` in dB is added to every track.
    pub fn levels(&self, mode: Leveling, preamp: f32) -> Result<Arc<Levels>> {
        let mode = match mode {
            Leveling::Off => return Ok(Arc::new(Levels(Gains::default()))),
            Leveling::Track => Mode::Track,
            Leveling::Album => Mode::Album,
        };
        let library = lock(&self.library);
        let (tracks, measured) = (library.tracks()?, library.loudness()?);
        Ok(Arc::new(Levels(Gains::new(
            mode, preamp, &tracks, &measured,
        ))))
    }

    /// Path of a track that somebody has to listen to, to know how loud it is.
    /// None if that is known, if its tags tell, or if it is not on the phone.
    pub fn unmeasured(&self, file: &str) -> Result<Option<String>> {
        let file = name(file)?;
        let known: HashMap<FileName, Loudness> = lock(&self.library).loudness()?;
        let path = self.cache.get(&file);
        let Some(path) = path.filter(|_| !known.contains_key(&file)) else {
            return Ok(None);
        };
        if let Some(tagged) = read_loudness(std::fs::File::open(&path)?) {
            lock(&self.library).set_loudness(&file, &tagged)?;
            return Ok(None);
        }
        Ok(Some(crate::path_text(path)))
    }

    /// Writes down what the meter has heard, for all devices.
    pub fn set_measured(&self, file: &str, meter: &LoudnessMeter) -> Result<()> {
        let heard = lock(&meter.0).finish().map_err(std::io::Error::other)?;
        if let Some(heard) = heard {
            let loudness = Loudness {
                gain: leveling::TARGET - heard.lufs,
                peak: Some(heard.peak),
                album_gain: None,
                album_peak: None,
            };
            lock(&self.library).set_loudness(&name(file)?, &loudness)?;
        }
        Ok(())
    }
}
