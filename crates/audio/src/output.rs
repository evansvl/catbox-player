use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{Error, Result};
use catbox_sound::equalizer::{BANDS, Equalizer, STEP_FRAMES};

/// How long the system may take to open a device, and how many of its calls may
/// hang at a time.
const OPEN_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_OPENING: u32 = 4;
/// How often to look whether another device has become the default.
#[cfg(windows)]
const DEFAULT_CHECK: Duration = Duration::from_millis(500);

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
    /// How often the device has asked for sound.
    pub beats: AtomicU64,
    /// Counts the devices opened. Only the last may play, as one that hangs is
    /// left behind.
    generation: AtomicU64,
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
            beats: AtomicU64::new(0),
            generation: AtomicU64::new(0),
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

    /// The number of a device about to be opened, which silences others.
    pub fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Relaxed) == generation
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
    generation: u64,
    /// Follows the target gain gradually, to avoid clicks.
    gain: f32,
    step: f32,
    equalizer: Equalizer,
}

impl Renderer {
    pub fn new(ring: Consumer<f32>, shared: Arc<Shared>, generation: u64, rate: u32) -> Self {
        Self {
            ring,
            shared,
            generation,
            gain: 0.0,
            // Full scale in 10 ms.
            step: 100.0 / rate as f32,
            equalizer: Equalizer::new(rate),
        }
    }

    /// Produces one stereo frame at a time for `frames` frames.
    pub fn render(&mut self, frames: usize, mut write: impl FnMut(usize, [f32; 2])) {
        if !self.shared.is_current(self.generation) {
            for i in 0..frames {
                write(i, [0.0; 2]);
            }
            return;
        }
        self.shared.beats.fetch_add(1, Ordering::Relaxed);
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
    /// Opens the device elsewhere, as the system may never answer while devices
    /// come and go.
    pub fn open_in_time(shared: &Arc<Shared>) -> Result<Self> {
        static OPENING: AtomicU32 = AtomicU32::new(0);
        if OPENING.load(Ordering::Relaxed) >= MAX_OPENING {
            return Err(Error::DeviceHangs);
        }
        OPENING.fetch_add(1, Ordering::Relaxed);
        let generation = shared.next_generation();
        let shared = shared.clone();
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let output = Self::open(&shared, generation);
            OPENING.fetch_sub(1, Ordering::Relaxed);
            // Closed right away if nobody waits for it any more.
            let _ = sender.send(output);
        });
        let output = receiver.recv_timeout(OPEN_TIMEOUT);
        output.unwrap_or(Err(Error::DeviceHangs))
    }

    /// Closes the device elsewhere, as one that is gone may hang too.
    pub fn abandon(self) {
        std::thread::spawn(move || drop(self));
    }

    fn open(shared: &Arc<Shared>, generation: u64) -> Result<Self> {
        let device = default_device().ok_or(Error::NoDevice)?;
        let supported = device.default_output_config()?;
        let config = supported.config();
        let rate = config.sample_rate;
        let (producer, consumer) = ring(rate);
        let renderer = Renderer::new(consumer, shared.clone(), generation, rate);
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
        #[cfg(windows)]
        follow_default(device.id()?, shared.clone(), generation);
        Ok(Self {
            _stream: Some(stream),
            rate,
            ring: producer,
        })
    }
}

#[cfg(not(windows))]
fn default_device() -> Option<cpal::Device> {
    cpal::default_host().default_output_device()
}

/// The device that is the default now. What cpal calls the default one is opened
/// in a way that Windows may refuse for good once a Bluetooth device has come or
/// gone: "Cannot change thread mode after it is set".
#[cfg(windows)]
fn default_device() -> Option<cpal::Device> {
    let host = cpal::default_host();
    let id = host.default_output_device()?.id().ok()?;
    host.device_by_id(&id)
}

/// Reports the device lost when another becomes the default, as a stream stays
/// with the device it was opened on.
#[cfg(windows)]
fn follow_default(opened: cpal::DeviceId, shared: Arc<Shared>, generation: u64) {
    std::thread::spawn(move || {
        while shared.is_current(generation) {
            std::thread::sleep(DEFAULT_CHECK);
            let device = cpal::default_host().default_output_device();
            // There may be none for a moment while they change.
            let id = device.and_then(|d| d.id().ok());
            if id.is_some_and(|id| id != opened) && shared.is_current(generation) {
                shared.device_lost.store(true, Ordering::Relaxed);
                return;
            }
        }
    });
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut renderer: Renderer,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream> {
    let channels = usize::from(config.channels);
    let shared = shared.clone();
    let generation = renderer.generation;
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
            // These leave the stream running. After any other it may be over.
            if !matches!(error.kind(), Xrun | RealtimeDenied) && shared.is_current(generation) {
                shared.device_lost.store(true, Ordering::Relaxed);
            }
        },
        None,
    )?;
    Ok(stream)
}
