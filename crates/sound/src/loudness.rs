//! Measuring how loud a track is, after EBU R128.

pub use ebur128::Error;
use ebur128::{EbuR128, Mode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Of the whole track, in LUFS: 0 is the loudest, music is around -10.
    pub lufs: f32,
    /// Largest sample; 1.0 is full scale.
    pub peak: f32,
}

/// Listens to a track from its start to its end.
pub struct Meter {
    meter: EbuR128,
    channels: u32,
}

impl Meter {
    pub fn new(channels: u32, rate: u32) -> Result<Self, Error> {
        let meter = EbuR128::new(channels, rate, Mode::I | Mode::SAMPLE_PEAK)?;
        Ok(Self { meter, channels })
    }

    /// Samples of all channels in turn.
    pub fn add(&mut self, samples: &[f32]) -> Result<(), Error> {
        self.meter.add_frames_f32(samples)
    }

    pub fn add_i16(&mut self, samples: &[i16]) -> Result<(), Error> {
        self.meter.add_frames_i16(samples)
    }

    /// Silence has no loudness.
    pub fn finish(&self) -> Result<Option<Loudness>, Error> {
        let lufs = self.meter.loudness_global()? as f32;
        let mut peak = 0.0;
        for channel in 0..self.channels {
            peak = self.meter.sample_peak(channel)?.max(peak);
        }
        let peak = peak as f32;
        Ok(lufs.is_finite().then_some(Loudness { lufs, peak }))
    }
}
