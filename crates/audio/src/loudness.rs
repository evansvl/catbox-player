//! Measuring how loud a track is.

use catbox_sound::{Loudness, Meter};

use crate::decode::Decoder;
use crate::{MediaSource, Result};

/// Decodes the whole track, which takes about a second. Silence has no
/// loudness.
pub fn measure(source: Box<dyn MediaSource>, extension: &str) -> Result<Option<Loudness>> {
    let mut decoder = Decoder::open(source, extension)?;
    let mut meter = Meter::new(2, decoder.rate())?;
    let mut block = Vec::new();
    while decoder.next(&mut block)? {
        meter.add(&block)?;
    }
    Ok(meter.finish()?)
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
