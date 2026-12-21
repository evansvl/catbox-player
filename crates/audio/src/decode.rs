use std::sync::LazyLock;
use std::time::Duration;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

use crate::{Error, Result};

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut registry = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut registry);
    registry.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
    registry
});

/// Damaged packets tolerated in a row before giving up on a file.
const MAX_BAD_PACKETS: u32 = 100;

/// Lossy codecs need some audio before the target to settle; 80 ms for Opus.
const PREROLL: Duration = Duration::from_millis(100);

/// Decodes a file to interleaved stereo.
pub(crate) struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    time_base: Option<TimeBase>,
    /// Audio before this is dropped, to land exactly on a seek target.
    start: Option<Duration>,
    /// First block, decoded early to learn the real sample rate.
    first: Vec<f32>,
    raw: Vec<f32>,
}

impl Decoder {
    pub fn open(source: Box<dyn MediaSource>, extension: &str) -> Result<Self> {
        let stream = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        hint.with_extension(extension);
        let format = symphonia::default::get_probe().probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or(Error::NoAudio)?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or(Error::NoAudio)?;
        let decoder = CODECS.make_audio_decoder(params, &AudioDecoderOptions::default())?;
        let mut this = Self {
            track: track.id,
            time_base: track.time_base,
            decoder,
            format,
            rate: 0,
            start: None,
            first: Vec::new(),
            raw: Vec::new(),
        };
        let mut first = Vec::new();
        if !this.next(&mut first)? {
            return Err(Error::NoAudio);
        }
        this.first = first;
        Ok(this)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Replaces `out` with the next block. Returns false at the end.
    pub fn next(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        out.clear();
        if !self.first.is_empty() {
            std::mem::swap(out, &mut self.first);
            return Ok(true);
        }
        let mut bad = 0;
        loop {
            let Some(packet) = self.format.next_packet()? else {
                return Ok(false);
            };
            if packet.track_id != self.track {
                continue;
            }
            let audio = match self.decoder.decode(&packet) {
                Ok(audio) => audio,
                Err(SymphoniaError::DecodeError(_)) if bad < MAX_BAD_PACKETS => {
                    bad += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let channels = audio.spec().channels().count();
            self.rate = audio.spec().rate();
            audio.copy_to_vec_interleaved(&mut self.raw);
            let frames = self.raw.len() / channels.max(1);
            let skip = match (self.start, self.time_base) {
                (Some(start), Some(base)) => {
                    // Decoders may swallow the beginning of the first packet
                    // after a seek, so count back from the packet's end.
                    let end = base
                        .calc_time_saturating(packet.pts.saturating_add(packet.dur))
                        .as_secs_f64();
                    let wanted = (end - start.as_secs_f64()) * f64::from(self.rate);
                    frames.saturating_sub(wanted.round().max(0.0) as usize)
                }
                _ => 0,
            };
            if skip < frames {
                self.start = None;
            }
            to_stereo(&self.raw[skip * channels..], channels, out);
            if !out.is_empty() {
                return Ok(true);
            }
        }
    }

    pub fn seek(&mut self, position: Duration) -> Result<()> {
        let early = position.saturating_sub(PREROLL);
        let time = Time::try_from_nanos_u128(early.as_nanos()).unwrap_or_default();
        let to = SeekTo::Time {
            time,
            track_id: Some(self.track),
        };
        self.format.seek(SeekMode::Accurate, to)?;
        self.decoder.reset();
        self.first.clear();
        self.start = Some(position);
        Ok(())
    }
}

/// Channel order for multichannel audio is FL FR FC LFE and then surrounds.
fn to_stereo(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match channels {
        0 => {}
        1 => out.extend(input.iter().flat_map(|&s| [s, s])),
        2 => out.extend_from_slice(input),
        _ => {
            for frame in input.chunks_exact(channels) {
                let center = frame[2] * HALF_POWER;
                let (mut left, mut right) = (frame[0] + center, frame[1] + center);
                let mut weight = 1.0 + HALF_POWER;
                for pair in frame.get(4..).unwrap_or_default().as_chunks::<2>().0 {
                    left += pair[0] * HALF_POWER;
                    right += pair[1] * HALF_POWER;
                    weight += HALF_POWER;
                }
                out.extend([left / weight, right / weight]);
            }
        }
    }
}
