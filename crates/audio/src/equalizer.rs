//! A ten-band graphic equalizer. It runs in the device callback, so changes
//! are heard at once.

use std::f64::consts::TAU;

pub const BANDS: usize = 10;
/// Center of each band in Hz.
pub const FREQUENCIES: [f32; BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
/// Largest boost or cut of a band in dB.
pub const MAX_BAND_GAIN: f32 = 12.0;

/// Frames between steps towards new settings.
pub(crate) const STEP_FRAMES: usize = 64;
/// Small enough not to click.
const STEP_DB: f32 = 0.5;
/// One octave wide.
const Q: f64 = 1.41;

/// Coefficients of a second-order filter, normalized.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    /// Raises or lowers the surroundings of one frequency.
    fn peaking(frequency: f32, gain: f32, rate: u32) -> Self {
        let amplitude = 10f64.powf(f64::from(gain) / 40.0);
        let (sin, cos) = (TAU * f64::from(frequency) / f64::from(rate)).sin_cos();
        let alpha = sin / (2.0 * Q);
        let a0 = 1.0 + alpha / amplitude;
        Self {
            b: [
                (1.0 + alpha * amplitude) / a0,
                -2.0 * cos / a0,
                (1.0 - alpha * amplitude) / a0,
            ],
            a: [-2.0 * cos / a0, (1.0 - alpha / amplitude) / a0],
        }
    }

    /// How much louder a frequency comes out.
    fn response(&self, frequency: f64, rate: u32) -> f64 {
        let w = TAU * frequency / f64::from(rate);
        let power = |[x, y, z]: [f64; 3]| {
            x * x + y * y + z * z + 2.0 * (x * y + y * z) * w.cos() + 2.0 * x * z * (2.0 * w).cos()
        };
        (power(self.b) / power([1.0, self.a[0], self.a[1]])).sqrt()
    }
}

/// Bands above what the rate can carry are left out.
fn fits(frequency: f32, rate: u32) -> bool {
    frequency < rate as f32 * 0.45
}

/// What to multiply the volume by so that boosted bands cannot clip.
pub(crate) fn headroom(gains: &[f32; BANDS]) -> f32 {
    const RATE: u32 = 48000;
    const POINTS: i32 = 300;
    let filters: Vec<_> = FREQUENCIES
        .iter()
        .zip(gains)
        .map(|(f, gain)| Biquad::peaking(*f, *gain, RATE))
        .collect();
    let loudest = (0..=POINTS)
        // From 20 Hz to 20 kHz in even musical steps.
        .map(|i| 20.0 * 1000f64.powf(f64::from(i) / f64::from(POINTS)))
        .map(|f| filters.iter().map(|b| b.response(f, RATE)).product())
        .fold(1.0, f64::max);
    (1.0 / loudest) as f32
}

struct Band {
    gain: f32,
    filter: Biquad,
    /// Memory of the filter for the left and right channels.
    state: [[f64; 2]; 2],
}

pub(crate) struct Equalizer {
    rate: u32,
    bands: [Band; BANDS],
}

impl Equalizer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            bands: FREQUENCIES.map(|frequency| Band {
                gain: 0.0,
                filter: Biquad::peaking(frequency, 0.0, rate),
                state: [[0.0; 2]; 2],
            }),
        }
    }

    /// Moves a little towards these gains. Call every [`STEP_FRAMES`].
    pub fn follow(&mut self, gain: impl Fn(usize) -> f32) {
        for (i, band) in self.bands.iter_mut().enumerate() {
            let target = gain(i);
            if band.gain == target || !fits(FREQUENCIES[i], self.rate) {
                continue;
            }
            band.gain += (target - band.gain).clamp(-STEP_DB, STEP_DB);
            band.filter = Biquad::peaking(FREQUENCIES[i], band.gain, self.rate);
        }
    }

    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let mut frame = frame.map(f64::from);
        let mut touched = false;
        for band in &mut self.bands {
            // A flat band leaves samples exactly as they are.
            if band.gain == 0.0 {
                band.state = [[0.0; 2]; 2];
                continue;
            }
            touched = true;
            let Biquad { b, a } = band.filter;
            for (sample, state) in frame.iter_mut().zip(&mut band.state) {
                let out = b[0] * *sample + state[0];
                state[0] = settle(b[1] * *sample - a[0] * out + state[1]);
                state[1] = settle(b[2] * *sample - a[1] * out);
                *sample = out;
            }
        }
        debug_assert!(touched || frame.iter().all(|s| s.is_finite()));
        frame.map(|s| s as f32)
    }
}

/// Ends the endless tail of silence, which is slow to compute with.
fn settle(value: f64) -> f64 {
    if value.abs() < 1e-20 { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level of a tone after the equalizer, relative to before it.
    fn level(gains: [f32; BANDS], frequency: f32, rate: u32) -> f32 {
        let mut equalizer = Equalizer::new(rate);
        let mut loudest = 0f32;
        for i in 0..rate as usize {
            if i % STEP_FRAMES == 0 {
                equalizer.follow(|b| gains[b]);
            }
            let s = (i as f64 * f64::from(frequency) * TAU / f64::from(rate)).sin() as f32;
            let [left, right] = equalizer.process([s, s]);
            assert_eq!(left, right);
            if i > rate as usize / 2 {
                loudest = loudest.max(left.abs());
            }
        }
        20.0 * loudest.log10()
    }

    #[test]
    fn a_band_changes_its_own_frequency() {
        for rate in [44100, 48000, 96000] {
            let mut gains = [0.0; BANDS];
            gains[5] = 9.0;
            gains[1] = -6.0;
            assert!((level(gains, 1000.0, rate) - 9.0).abs() < 0.1);
            assert!((level(gains, 62.0, rate) + 6.0).abs() < 0.1);
            assert!(level(gains, 9000.0, rate).abs() < 0.3);
        }
    }

    #[test]
    fn flat_changes_nothing() {
        let mut equalizer = Equalizer::new(48000);
        equalizer.follow(|_| 0.0);
        assert_eq!(equalizer.process([0.123, -0.77]), [0.123, -0.77]);
        assert_eq!(headroom(&[0.0; BANDS]), 1.0);
        assert_eq!(headroom(&[-6.0; BANDS]), 1.0);
    }

    #[test]
    fn headroom_covers_the_largest_boost() {
        let mut gains = [0.0; BANDS];
        gains[3] = 12.0;
        let one = 20.0 * headroom(&gains).log10();
        assert!((one + 12.0).abs() < 0.1, "{one}");
        // Neighbours add up.
        gains[4] = 12.0;
        assert!(20.0 * headroom(&gains).log10() < -13.0);
    }

    #[test]
    fn low_rates_do_without_high_bands() {
        assert!(level([12.0; BANDS], 440.0, 8000).is_finite());
    }
}
