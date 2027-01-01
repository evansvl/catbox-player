//! Gapless audio playback.
//!
//! An engine thread decodes, resamples to the device rate and fills a ring
//! buffer about a second long. The device callback only copies from that buffer,
//! so it never blocks or allocates. Consecutive tracks go into the buffer back
//! to back, which is what makes playback gapless, or overlap if that is wanted.

mod decode;
mod engine;
mod loudness;
mod output;
mod resample;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub use catbox_sound::{BANDS, FREQUENCIES, Loudness, MAX_BAND_GAIN, PRESETS};
pub use loudness::measure;
pub use symphonia::core::io::MediaSource;

use catbox_sound::equalizer;
use engine::{Command, Engine};
use output::{Clock, Output, Shared};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot decode: {0}")]
    Decode(#[from] symphonia::core::errors::Error),
    #[error("there is no audio in the file")]
    NoAudio,
    #[error("audio device: {0}")]
    Device(#[from] cpal::Error),
    #[error("no audio device found")]
    NoDevice,
    #[error("the sound device does not answer")]
    DeviceHangs,
    #[error("resampling: {0}")]
    Resample(String),
    #[error("measuring loudness: {0}")]
    Loudness(#[from] catbox_sound::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

type Opener = dyn Fn(Arc<AtomicBool>) -> std::io::Result<Box<dyn MediaSource>> + Send + Sync;

/// A factor for the samples of an item, which can be changed while it plays.
/// That is heard within a second, once the buffer has played.
#[derive(Clone)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    pub fn new(factor: f32) -> Self {
        Self(Arc::new(AtomicU32::new(factor.to_bits())))
    }

    pub fn set(&self, factor: f32) {
        self.0.store(factor.to_bits(), Ordering::Relaxed);
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Something to play.
#[derive(Clone)]
pub struct Item {
    /// Chosen by the caller and returned in events. Give each queued play its
    /// own id, even when a track repeats.
    pub id: u64,
    extension: String,
    open: Arc<Opener>,
    length: Duration,
    gapless: bool,
    level: Level,
    cancel: Arc<AtomicBool>,
}

impl Item {
    /// `open` may be called more than once, on the engine thread. Its sources
    /// should fail pending reads when the given flag is set.
    pub fn new(
        id: u64,
        extension: impl Into<String>,
        open: impl Fn(Arc<AtomicBool>) -> std::io::Result<Box<dyn MediaSource>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            id,
            extension: extension.into(),
            open: Arc::new(open),
            length: Duration::ZERO,
            gapless: false,
            level: Level::new(1.0),
            cancel: Arc::default(),
        }
    }

    pub fn with_level(self, level: Level) -> Self {
        Self { level, ..self }
    }

    /// Needed for the item to fade into the next one.
    pub fn with_length(self, length: Duration) -> Self {
        Self { length, ..self }
    }

    /// Has it follow the item before without an overlap, as on an album.
    pub fn with_gapless(self, gapless: bool) -> Self {
        Self { gapless, ..self }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The first samples of this item are being heard.
    Started(u64),
    /// This item has been played to the end and nothing was set to follow it.
    Finished(u64),
    /// The item cannot be played (any further) and was dropped.
    Failed(u64, String),
    /// There is no working audio device. Playback resumes when one appears.
    NoDevice(String),
}

/// Handle to the engine thread, which stops when this is dropped.
pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    clock: Arc<Clock>,
    /// Flags of items the engine may be reading.
    pending: Vec<Arc<AtomicBool>>,
}

impl Player {
    /// `on_event` runs on the engine thread and must not block.
    pub fn new(on_event: impl Fn(Event) + Send + 'static) -> Self {
        let (commands, receiver) = std::sync::mpsc::channel();
        let shared = Arc::<Shared>::default();
        let clock = Arc::<Clock>::default();
        let (s, c) = (shared.clone(), clock.clone());
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                Engine::new(
                    receiver,
                    s,
                    c,
                    Box::new(on_event),
                    Box::new(Output::open_in_time),
                )
                .run()
            })
            .expect("spawn audio thread");
        Self {
            commands,
            shared,
            clock,
            pending: Vec::new(),
        }
    }

    /// Replaces whatever is playing and forgets the next item.
    pub fn play(&mut self, item: Item, from: Duration) {
        self.cancel_pending();
        self.pending.push(item.cancel.clone());
        self.shared.set_paused(false);
        self.send(Command::Play(item, from));
    }

    /// Sets what follows the current item without a gap. Has no effect if the
    /// item set before is already in the buffer; `Started` tells which one won.
    pub fn set_next(&mut self, item: Option<Item>) {
        self.pending.retain(|flag| Arc::strong_count(flag) > 1);
        self.pending.extend(item.as_ref().map(|i| i.cancel.clone()));
        self.send(Command::SetNext(item));
    }

    pub fn seek(&self, position: Duration) {
        self.send(Command::Seek(position));
    }

    pub fn stop(&mut self) {
        self.cancel_pending();
        self.send(Command::Stop);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.set_paused(paused);
    }

    pub fn is_paused(&self) -> bool {
        self.shared.is_paused()
    }

    /// 0.0 to 1.0, on a scale that sounds even.
    pub fn set_volume(&self, volume: f32) {
        self.shared.set_gain(volume.clamp(0.0, 1.0).powi(3));
    }

    /// Has the end of each item overlap with the start of the next. Zero turns
    /// that off.
    pub fn set_crossfade(&self, length: Duration) {
        self.shared.set_crossfade(length);
    }

    /// Boosts or cuts each of [`FREQUENCIES`] by this many dB. The whole gets
    /// quieter by as much as boosts could make it clip.
    pub fn set_equalizer(&self, gains: &[f32; BANDS]) {
        let gains = gains.map(|g| g.clamp(-MAX_BAND_GAIN, MAX_BAND_GAIN));
        self.shared.set_bands(&gains, equalizer::headroom(&gains));
    }

    /// Position within the item being heard.
    pub fn position(&self) -> Duration {
        self.clock.position(&self.shared)
    }

    fn cancel_pending(&mut self) {
        for flag in self.pending.drain(..) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn send(&self, command: Command) {
        // The engine only stops when this handle is gone.
        let _ = self.commands.send(command);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.cancel_pending();
    }
}
