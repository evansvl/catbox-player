use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::equalizer::{BANDS, Equalizer, STEP_FRAMES};
use crate::{Error, Result};

/// State shared by the handle, the engine and the device callback.
pub(crate) struct Shared {
    paused: AtomicBool,
    gain: AtomicU32,
    /// Gains of the equalizer in dB, and the factor that makes room for them.
    bands: [AtomicU32; BANDS],
    headroom: AtomicU32,
    /// How long tracks overlap, in milliseconds.
    crossfade: AtomicU32,
    /// Frames taken out of the ring so far, heard or discarded.
    pub consumed: AtomicU64,
    /// Frames before this one are thrown away unheard.
    pub discard_until: AtomicU64,
    pub device_lost: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            gain: AtomicU32::new(1f32.to_bits()),
            bands: Default::default(),
            headroom: AtomicU32::new(1f32.to_bits()),
            crossfade: AtomicU32::new(0),
            consumed: AtomicU64::new(0),
            discard_until: AtomicU64::new(0),
            device_lost: AtomicBool::new(false),
        }
    }
}

impl Shared {
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn set_bands(&self, gains: &[f32; BANDS], headroom: f32) {
        for (band, gain) in self.bands.iter().zip(gains) {
            band.store(gain.to_bits(), Ordering::Relaxed);
        }
        self.headroom.store(headroom.to_bits(), Ordering::Relaxed);
    }

    pub fn set_crossfade(&self, length: Duration) {
        let length = u32::try_from(length.as_millis()).unwrap_or(u32::MAX);
        self.crossfade.store(length, Ordering::Relaxed);
    }

    pub fn crossfade(&self) -> Duration {
        Duration::from_millis(self.crossfade.load(Ordering::Relaxed).into())
    }

    fn band(&self, index: usize) -> f32 {
        f32::from_bits(self.bands[index].load(Ordering::Relaxed))
    }

    fn gain(&self) -> f32 {
        let headroom = f32::from_bits(self.headroom.load(Ordering::Relaxed));
        f32::from_bits(self.gain.load(Ordering::Relaxed)) * headroom
    }
}

/// Where each queued item starts, in frames of the output stream.
#[derive(Default)]
pub(crate) struct Clock(Mutex<Timeline>);

#[derive(Default)]
pub(crate) struct Timeline {
    pub rate: u32,
    pub marks: VecDeque<Mark>,
}

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub id: u64,
    pub start: u64,
    /// Position within the item at `start`.
    pub offset: Duration,
}

impl Clock {
    pub fn lock(&self) -> MutexGuard<'_, Timeline> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn position(&self, shared: &Shared) -> Duration {
        let timeline = self.lock();
        let consumed = shared.consumed.load(Ordering::Acquire);
        let mark = timeline
            .marks
            .iter()
            .rev()
            .find(|m| m.start <= consumed)
            .or(timeline.marks.front());
        mark.map_or(Duration::ZERO, |m| {
            let frames = consumed.saturating_sub(m.start);
            m.offset + Duration::from_secs_f64(frames as f64 / f64::from(timeline.rate.max(1)))
        })
    }
}

/// The consumer end, run by the device callback: no locks, no allocation.
pub(crate) struct Renderer {
    ring: Consumer<f32>,
    shared: Arc<Shared>,
    /// Follows the target gain gradually, to avoid clicks.
    gain: f32,
    step: f32,
    equalizer: Equalizer,
}

impl Renderer {
    pub fn new(ring: Consumer<f32>, shared: Arc<Shared>, rate: u32) -> Self {
        Self {
            ring,
            shared,
            gain: 0.0,
            // Full scale in 10 ms.
            step: 100.0 / rate as f32,
            equalizer: Equalizer::new(rate),
        }
    }

    /// Produces one stereo frame at a time for `frames` frames.
    pub fn render(&mut self, frames: usize, mut write: impl FnMut(usize, [f32; 2])) {
        self.discard();
        let target = if self.shared.is_paused() {
            0.0
        } else {
            self.shared.gain()
        };
        let paused = self.shared.is_paused();
        let mut taken = 0;
        for i in 0..frames {
            if i % STEP_FRAMES == 0 {
                self.equalizer.follow(|band| self.shared.band(band));
            }
            // Keep playing through the fade out, then hold the position.
            if paused && self.gain == 0.0 {
                write(i, [0.0; 2]);
                continue;
            }
            self.gain += (target - self.gain).clamp(-self.step, self.step);
            // The engine writes whole frames, so two samples come together.
            let frame = match self.ring.read_chunk(2) {
                Ok(chunk) => {
                    let mut samples = chunk.into_iter();
                    taken += 1;
                    let left = samples.next().unwrap_or(0.0);
                    let right = samples.next().unwrap_or(0.0);
                    self.equalizer.process([left, right]).map(|s| s * self.gain)
                }
                Err(_) => [0.0; 2],
            };
            write(i, frame);
        }
        self.shared.consumed.fetch_add(taken, Ordering::Release);
    }

    fn discard(&mut self) {
        let until = self.shared.discard_until.load(Ordering::Acquire);
        let consumed = self.shared.consumed.load(Ordering::Relaxed);
        let available = self.ring.slots() / 2;
        let count = (until.saturating_sub(consumed) as usize).min(available);
        if count > 0
            && let Ok(chunk) = self.ring.read_chunk(count * 2)
        {
            chunk.commit_all();
            self.shared
                .consumed
                .fetch_add(count as u64, Ordering::Release);
            // What follows starts mid-waveform; fade it in.
            self.gain = 0.0;
        }
    }
}

/// About a second: enough to open the next file, or to ride out a slow disk.
pub(crate) fn ring(rate: u32) -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(rate as usize * 2)
}

/// An open device. Dropping it stops the sound.
pub(crate) struct Output {
    /// `None` in tests, which render by hand.
    pub _stream: Option<cpal::Stream>,
    pub rate: u32,
    pub ring: Producer<f32>,
}

impl Output {
    pub fn open(shared: &Arc<Shared>) -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(Error::NoDevice)?;
        let supported = device.default_output_config()?;
        let config = supported.config();
        let rate = config.sample_rate;
        let (producer, consumer) = ring(rate);
        let renderer = Renderer::new(consumer, shared.clone(), rate);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, renderer, shared),
            SampleFormat::I16 => build::<i16>(&device, config, renderer, shared),
            SampleFormat::I32 => build::<i32>(&device, config, renderer, shared),
            SampleFormat::U16 => build::<u16>(&device, config, renderer, shared),
            SampleFormat::U8 => build::<u8>(&device, config, renderer, shared),
            // Any other format: ask the system to convert from the common one.
            _ => build::<f32>(&device, config, renderer, shared),
        }?;
        stream.play()?;
        Ok(Self {
            _stream: Some(stream),
            rate,
            ring: producer,
        })
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut renderer: Renderer,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream> {
    let channels = usize::from(config.channels);
    let shared = shared.clone();
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            renderer.render(data.len() / channels, |i, [left, right]| {
                let out = &mut data[i * channels..][..channels];
                if let [mono] = out {
                    *mono = T::from_sample((left + right) / 2.0);
                } else {
                    out[0] = T::from_sample(left);
                    out[1] = T::from_sample(right);
                    out[2..].fill(T::EQUILIBRIUM);
                }
            });
        },
        move |error| {
            use cpal::ErrorKind::*;
            if matches!(
                error.kind(),
                DeviceNotAvailable | DeviceChanged | StreamInvalidated
            ) {
                shared.device_lost.store(true, Ordering::Relaxed);
            }
        },
        None,
    )?;
    Ok(stream)
}
