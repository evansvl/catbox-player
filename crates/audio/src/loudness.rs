//! Measuring how loud a track is, after EBU R128.

use ebur128::{EbuR128, Mode};

use crate::decode::Decoder;
use crate::{Error, MediaSource, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Of the whole track, in LUFS: 0 is the loudest, music is around -10.
    pub lufs: f32,
    /// Largest sample; 1.0 is full scale.
    pub peak: f32,
}

/// Decodes the whole track, which takes about a second. Silence has no
/// loudness.
pub fn measure(source: Box<dyn MediaSource>, extension: &str) -> Result<Option<Loudness>> {
    let failed = |e: ebur128::Error| Error::Loudness(e.to_string());
    let mut decoder = Decoder::open(source, extension)?;
    let mut meter = EbuR128::new(2, decoder.rate(), Mode::I | Mode::SAMPLE_PEAK).map_err(failed)?;
    let mut block = Vec::new();
    while decoder.next(&mut block)? {
        meter.add_frames_f32(&block).map_err(failed)?;
    }
    let lufs = meter.loudness_global().map_err(failed)? as f32;
    let peak = |channel| meter.sample_peak(channel).map_err(failed);
    let peak = peak(0)?.max(peak(1)?) as f32;
    Ok(lufs.is_finite().then_some(Loudness { lufs, peak }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn fixture(name: &str) -> Loudness {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(path).unwrap();
        let extension = name.rsplit_once('.').unwrap().1;
        measure(Box::new(Cursor::new(data)), extension)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn measures_a_tone_in_any_format() {
        let exact = fixture("tone.flac");
        // By the standard, a low tone in both channels is 0.7 below its peak.
        let expected = 20.0 * exact.peak.log10() - 0.7;
        assert!((exact.lufs - expected).abs() < 0.3, "{exact:?}");
        for name in ["tone.mp3", "tone.ogg", "tone.opus", "tone.m4a"] {
            let lossy = fixture(name);
            assert!((lossy.lufs - exact.lufs).abs() < 0.5, "{name}: {lossy:?}");
        }
    }
}
