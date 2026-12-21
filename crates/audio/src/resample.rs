use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler as _};

use crate::{Error, Result};

const CHUNK: usize = 1024;

/// Streaming stereo sample rate conversion that neither shifts nor pads: `n`
/// input frames become `n * to / from` output frames.
pub(crate) struct Resampler {
    from: u32,
    to: u32,
    /// `None` when the rates match.
    fft: Option<Fft<f32>>,
    pending: Vec<f32>,
    block: Vec<f32>,
    /// Filter delay still to cut from the start.
    delay: usize,
    input_frames: u64,
    output_frames: u64,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Result<Self> {
        let fft = (from != to)
            .then(|| Fft::<f32>::new(from as usize, to as usize, CHUNK, 2, FixedSync::Input))
            .transpose()
            .map_err(|e| Error::Resample(e.to_string()))?;
        Ok(Self {
            from,
            to,
            delay: fft.as_ref().map_or(0, |r| r.output_delay()),
            block: vec![0.0; fft.as_ref().map_or(0, |r| r.output_frames_max() * 2)],
            fft,
            pending: Vec::new(),
            input_frames: 0,
            output_frames: 0,
        })
    }

    pub fn from(&self) -> u32 {
        self.from
    }

    /// Output frame at which the next input frame will be heard.
    pub fn next_output_frame(&self) -> u64 {
        self.input_frames * u64::from(self.to) / u64::from(self.from)
    }

    /// Appends converted audio to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
        self.input_frames += (input.len() / 2) as u64;
        if self.fft.is_none() {
            self.output_frames = self.input_frames;
            out.extend_from_slice(input);
            return Ok(());
        }
        self.pending.extend_from_slice(input);
        self.convert(out)
    }

    /// Appends what the filter still holds. Push nothing afterwards.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<()> {
        let end = self.next_output_frame();
        while self.output_frames < end {
            let need = self.fft.as_ref().map_or(0, |r| r.input_frames_next()) * 2;
            self.pending.resize(need, 0.0);
            let before = out.len();
            self.convert(out)?;
            if self.output_frames > end {
                out.truncate(out.len() - (self.output_frames - end) as usize * 2);
                self.output_frames = end;
            }
            debug_assert!(out.len() > before || self.delay > 0 || self.output_frames == end);
        }
        Ok(())
    }

    fn convert(&mut self, out: &mut Vec<f32>) -> Result<()> {
        let Some(fft) = &mut self.fft else {
            return Ok(());
        };
        let fail = |e: &dyn std::fmt::Display| Error::Resample(e.to_string());
        let mut used = 0;
        loop {
            let need = fft.input_frames_next();
            let rest = &self.pending[used..];
            if rest.len() < need * 2 {
                break;
            }
            let input = InterleavedSlice::new(rest, 2, need).map_err(|e| fail(&e))?;
            let capacity = self.block.len() / 2;
            let mut output =
                InterleavedSlice::new_mut(&mut self.block, 2, capacity).map_err(|e| fail(&e))?;
            let (read, written) = fft
                .process_into_buffer(&input, &mut output, None)
                .map_err(|e| fail(&e))?;
            used += read * 2;
            let cut = self.delay.min(written);
            self.delay -= cut;
            out.extend_from_slice(&self.block[cut * 2..written * 2]);
            self.output_frames += (written - cut) as u64;
        }
        self.pending.drain(..used);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
                [s, -s]
            })
            .collect()
    }

    #[test]
    fn keeps_length_pitch_and_phase() {
        for (from, to) in [(44100, 48000), (96000, 44100), (48000, 48000)] {
            let mut r = Resampler::new(from, to).unwrap();
            let mut out = Vec::new();
            for block in tone(from, from as usize).chunks(1000) {
                r.push(block, &mut out).unwrap();
            }
            r.finish(&mut out).unwrap();
            assert_eq!(out.len(), to as usize * 2, "{from} -> {to}");
            let ideal = tone(to, to as usize);
            // The very ends lack context, as in any filter.
            let middle = 2000..out.len() - 2000;
            let error = out[middle.clone()]
                .iter()
                .zip(&ideal[middle])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            // The filter delay may end in half a sample, which stays as a
            // constant, inaudible shift.
            assert!(error < 0.017, "{from} -> {to}: {error}");
        }
    }
}
