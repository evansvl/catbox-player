use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::decode::Decoder;
use crate::output::{Clock, Mark, Output, Shared};
use crate::resample::Resampler;
use crate::{Event, Item, Result};

/// How often the engine tops up the buffer and looks at the clock.
const TICK: Duration = Duration::from_millis(30);
const DEVICE_RETRY: Duration = Duration::from_secs(1);
/// A device that asks for no sound this long has silently stopped. Bluetooth
/// ones may take a second or two to begin.
const DEVICE_STALL: Duration = Duration::from_secs(4);
/// A device that fails before asking for sound this often is not opened again
/// at once.
const STEADY_BEATS: u64 = 10;
/// How far the level of an item moves per frame when it is changed.
const LEVEL_STEP: f32 = 1.0 / 4800.0;

pub(crate) enum Command {
    Play(Item, Duration),
    SetNext(Option<Item>),
    Seek(Duration),
    Stop,
}

type OpenOutput = Box<dyn Fn(&Arc<Shared>) -> Result<Output> + Send>;

pub(crate) struct Engine {
    commands: Receiver<Command>,
    shared: Arc<Shared>,
    clock: Arc<Clock>,
    on_event: Box<dyn Fn(Event) + Send>,
    open_output: OpenOutput,
    output: Option<Output>,
    last_device_attempt: Option<Instant>,
    /// How often the device had asked for sound when it was opened, and when
    /// last looked at, with the time of the last change.
    beats_at_open: u64,
    last_beat: (u64, Instant),
    mixer: Mixer,
}

/// Turns a chain of items into one continuous stream of samples.
#[derive(Default)]
struct Mixer {
    decoder: Option<(Item, Decoder)>,
    /// Kept while samples of it may still be unheard, for seeking back and for
    /// moving to another device.
    queued: Vec<Item>,
    next: Option<Item>,
    resampler: Option<Resampler>,
    /// Output frame at which `resampler` began.
    resampler_start: u64,
    /// Converted samples that did not fit into the ring yet.
    ready: Vec<f32>,
    /// Converted samples on their way to `ready`.
    fresh: Vec<f32>,
    /// The end of an item, held back to be mixed with the start of the next.
    held: VecDeque<f32>,
    /// While `held` fades out: frames done, and all there were.
    fade: Option<(usize, usize)>,
    /// Seconds of the current item decoded so far.
    decoded: f64,
    /// Frames put into the ring so far.
    written: u64,
    /// The item last announced as started.
    announced: Option<u64>,
    active: bool,
    block: Vec<f32>,
    /// What `block` was last multiplied by.
    level: f32,
}

impl Engine {
    pub fn new(
        commands: Receiver<Command>,
        shared: Arc<Shared>,
        clock: Arc<Clock>,
        on_event: Box<dyn Fn(Event) + Send>,
        open_output: OpenOutput,
    ) -> Self {
        Self {
            commands,
            shared,
            clock,
            on_event,
            open_output,
            output: None,
            last_device_attempt: None,
            beats_at_open: 0,
            last_beat: (0, Instant::now()),
            mixer: Mixer::default(),
        }
    }

    pub fn run(mut self) {
        loop {
            // Nothing to do while idle, so sleep until told otherwise.
            let received = if self.mixer.active {
                self.commands.recv_timeout(TICK)
            } else {
                self.commands
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected)
            };
            match received {
                Ok(command) => {
                    self.handle(command);
                    while let Ok(command) = self.commands.try_recv() {
                        self.handle(command);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if self.ensure_output() {
                self.fill();
            }
            self.report();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Play(item, from) => {
                self.mixer.next = None;
                self.start(item, from);
            }
            Command::SetNext(item) => self.mixer.next = item,
            Command::Seek(position) => {
                let Some(item) = self.current_item() else {
                    return;
                };
                self.unqueue_after(item.id);
                self.start(item, position);
            }
            Command::Stop => {
                self.reset();
                self.mixer.next = None;
                self.mixer.active = false;
                // Lets the device sleep.
                self.close_output();
                self.shared.device_lost.store(false, Ordering::Relaxed);
            }
        }
    }

    /// The item being heard.
    fn current_item(&self) -> Option<Item> {
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let timeline = self.clock.lock();
        let mark = timeline
            .marks
            .iter()
            .rev()
            .find(|m| m.start <= consumed)
            .or(timeline.marks.front())?;
        self.mixer.queued.iter().find(|i| i.id == mark.id).cloned()
    }

    /// Makes an item that was buffered but not heard the next one again.
    fn unqueue_after(&mut self, id: u64) {
        let position = self.mixer.queued.iter().position(|i| i.id == id);
        if let Some(following) = position.and_then(|p| self.mixer.queued.get(p + 1)) {
            self.mixer.next = Some(following.clone());
        }
    }

    /// Drops everything not heard yet.
    fn reset(&mut self) {
        let m = &mut self.mixer;
        m.decoder = None;
        m.resampler = None;
        m.ready.clear();
        m.held.clear();
        m.fade = None;
        m.queued.clear();
        self.clock.lock().marks.clear();
        self.shared
            .discard_until
            .store(m.written, Ordering::Release);
    }

    fn start(&mut self, item: Item, from: Duration) {
        self.reset();
        self.mixer.level = item.level.get();
        self.mixer.decoded = from.as_secs_f64();
        self.mixer.active = true;
        self.mixer.queued.push(item.clone());
        self.clock.lock().marks.push_back(Mark {
            id: item.id,
            start: self.mixer.written,
            offset: from,
        });
        match open(&item, from) {
            Ok(decoder) => self.mixer.decoder = Some((item, decoder)),
            Err(error) => {
                self.clock.lock().marks.clear();
                self.mixer.queued.clear();
                self.mixer.active = self.mixer.next.is_some();
                self.fail(&item, &error);
            }
        }
    }

    fn fail(&self, item: &Item, error: &crate::Error) {
        if !item.cancelled() {
            (self.on_event)(Event::Failed(item.id, error.to_string()));
        }
    }

    fn close_output(&mut self) {
        if let Some(output) = self.output.take() {
            // Nothing it does or says from here on counts.
            self.shared.next_generation();
            output.abandon();
        }
    }

    /// Opens the device if needed. Returns whether there is one.
    fn ensure_output(&mut self) -> bool {
        if !self.mixer.active {
            return false;
        }
        let beats = self.shared.beats.load(Ordering::Relaxed);
        if beats != self.last_beat.0 {
            self.last_beat = (beats, Instant::now());
        }
        let stalled = self.output.is_some() && self.last_beat.1.elapsed() >= DEVICE_STALL;
        if self.shared.device_lost.load(Ordering::Relaxed) || stalled {
            if self.output.is_some() && beats - self.beats_at_open < STEADY_BEATS {
                self.last_device_attempt = Some(Instant::now());
            }
            self.close_output();
            self.shared.device_lost.store(false, Ordering::Relaxed);
        }
        if self.output.is_some() {
            return true;
        }
        if self
            .last_device_attempt
            .is_some_and(|t| t.elapsed() < DEVICE_RETRY)
        {
            return false;
        }
        let first_failure = self.last_device_attempt.is_none();
        self.last_device_attempt = Some(Instant::now());
        match (self.open_output)(&self.shared) {
            Ok(output) => {
                self.last_device_attempt = None;
                self.beats_at_open = self.shared.beats.load(Ordering::Relaxed);
                self.last_beat = (self.beats_at_open, Instant::now());
                // Samples in the old ring are gone and the rate may differ:
                // continue from what was heard last.
                let position = self.clock.position(&self.shared);
                // Untouched so far when the device opens for a new play.
                let fresh = self.mixer.ready.is_empty()
                    && self.mixer.held.is_empty()
                    && (self.clock.lock().marks.front())
                        .is_none_or(|m| m.start == self.mixer.written);
                let current = self.current_item();
                self.shared
                    .consumed
                    .store(self.mixer.written, Ordering::Release);
                self.clock.lock().rate = output.rate;
                self.output = Some(output);
                if let Some(item) = current
                    && !fresh
                {
                    self.unqueue_after(item.id);
                    self.start(item, position);
                }
                true
            }
            Err(error) => {
                if first_failure {
                    (self.on_event)(Event::NoDevice(error.to_string()));
                }
                false
            }
        }
    }

    /// Tops up the ring.
    fn fill(&mut self) {
        let Some(mut output) = self.output.take() else {
            return;
        };
        loop {
            self.mixer.flush(&mut output.ring);
            if !self.mixer.ready.is_empty() || !self.decode_some(output.rate) {
                break;
            }
            // Stay responsive while decoding outpaces playback at the start.
            if self.shared.device_lost.load(Ordering::Relaxed) {
                break;
            }
        }
        self.output = Some(output);
    }

    /// Decodes one block into `ready`. Returns false when there is no more.
    fn decode_some(&mut self, rate: u32) -> bool {
        let Some((item, mut decoder)) = self.mixer.decoder.take() else {
            return self.advance();
        };
        let m = &mut self.mixer;
        let crossfade = self.shared.crossfade();
        let result = decoder.next(&mut m.block).and_then(|more| {
            if more {
                m.scale(item.level.get());
                m.decoded += (m.block.len() / 2) as f64 / f64::from(decoder.rate());
                m.convert(decoder.rate(), rate)?;
                let ending = !item.length.is_zero()
                    && m.decoded + crossfade.as_secs_f64() >= item.length.as_secs_f64();
                let keep = if ending { crossfade.as_secs_f64() } else { 0.0 };
                m.route((keep * f64::from(rate)) as usize);
            }
            Ok(more)
        });
        match result {
            Ok(true) => m.decoder = Some((item, decoder)),
            Ok(false) => {}
            Err(error) => self.fail(&item, &error),
        }
        true
    }

    /// Goes on to the next item, or lets out the last samples if none is set.
    fn advance(&mut self) -> bool {
        let Some(item) = self.mixer.next.take() else {
            return self.mixer.finish();
        };
        match open(&item, Duration::ZERO) {
            Ok(decoder) => {
                let m = &mut self.mixer;
                // An item shorter than the overlap may end within it.
                if m.fade.is_some() {
                    m.finish();
                } else if !item.gapless && !m.held.is_empty() {
                    m.finish_resampler(true);
                    m.fade = Some((0, m.held.len() / 2));
                }
                // The same rate goes through the same filter without a seam.
                if m.resampler
                    .as_ref()
                    .is_some_and(|r| r.from() != decoder.rate())
                {
                    m.finish_resampler(false);
                }
                let start = match &m.resampler {
                    Some(r) => m.resampler_start + r.next_output_frame(),
                    None => m.end(),
                };
                self.clock.lock().marks.push_back(Mark {
                    id: item.id,
                    start,
                    offset: Duration::ZERO,
                });
                m.queued.push(item.clone());
                m.level = item.level.get();
                m.decoded = 0.0;
                m.decoder = Some((item, decoder));
            }
            Err(error) => self.fail(&item, &error),
        }
        true
    }

    /// Announces what the listener has reached.
    fn report(&mut self) {
        if !self.mixer.active {
            return;
        }
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let heard = {
            let mut timeline = self.clock.lock();
            // Keep the mark being heard; earlier ones are history.
            while timeline.marks.get(1).is_some_and(|m| m.start <= consumed) {
                timeline.marks.pop_front();
            }
            timeline.marks.front().copied()
        };
        if let Some(Mark { id, start, .. }) = heard
            && self.output.is_some()
            && consumed > start
            && self.mixer.announced != Some(id)
        {
            self.mixer.announced = Some(id);
            if let Some(at) = self.mixer.queued.iter().position(|i| i.id == id) {
                self.mixer.queued.drain(..at);
            }
            (self.on_event)(Event::Started(id));
        }
        let m = &self.mixer;
        let drained = m.decoder.is_none()
            && m.next.is_none()
            && m.resampler.is_none()
            && m.ready.is_empty()
            && m.held.is_empty()
            && consumed >= m.written;
        if drained && self.output.is_some() {
            self.reset();
            self.mixer.active = false;
            self.close_output();
            if let Some(mark) = heard {
                (self.on_event)(Event::Finished(mark.id));
            }
        }
    }
}

fn open(item: &Item, from: Duration) -> Result<Decoder> {
    let mut decoder = Decoder::open((item.open)(item.cancel.clone())?, &item.extension)?;
    if !from.is_zero() {
        decoder.seek(from)?;
    }
    Ok(decoder)
}

impl Mixer {
    /// Brings `block` to the level of its item.
    fn scale(&mut self, target: f32) {
        if self.level == 1.0 && target == 1.0 {
            return;
        }
        for frame in self.block.as_chunks_mut::<2>().0 {
            self.level += (target - self.level).clamp(-LEVEL_STEP, LEVEL_STEP);
            frame[0] *= self.level;
            frame[1] *= self.level;
        }
    }

    /// The output frame at which the next sample would be heard.
    fn end(&self) -> u64 {
        let held = if self.fade.is_none() {
            self.held.len()
        } else {
            0
        };
        self.written + ((self.ready.len() + held) / 2) as u64
    }

    /// Resamples `block` into `fresh`.
    fn convert(&mut self, from: u32, to: u32) -> Result<()> {
        if self.resampler.as_ref().is_some_and(|r| r.from() != from) {
            self.finish_resampler(false);
        }
        let start = self.end();
        let resampler = match &mut self.resampler {
            Some(resampler) => resampler,
            None => {
                self.resampler_start = start;
                self.resampler.insert(Resampler::new(from, to)?)
            }
        };
        resampler.push(&self.block, &mut self.fresh)
    }

    /// Moves `fresh` on, mixed with what fades out. Up to `keep` frames stay
    /// behind for the next item.
    fn route(&mut self, keep: usize) {
        for frame in self.fresh.as_chunks::<2>().0 {
            let Some((done, all)) = &mut self.fade else {
                self.held.extend(frame);
                continue;
            };
            // Even in power, so that the sum does not sound quieter midway.
            let (up, down) = (*done as f32 / *all as f32 * FRAC_PI_2).sin_cos();
            for sample in frame {
                let old = self.held.pop_front().unwrap_or_default();
                self.ready.push(old * down + sample * up);
            }
            *done += 1;
            if *done >= *all {
                self.fade = None;
            }
        }
        self.fresh.clear();
        if self.fade.is_none() {
            let more = self.held.len().saturating_sub(keep * 2);
            self.ready.extend(self.held.drain(..more));
        }
    }

    /// Lets everything out when nothing follows. Returns whether there was any.
    fn finish(&mut self) -> bool {
        let finished = self.finish_resampler(false);
        let some = !self.held.is_empty();
        if let Some((done, all)) = self.fade.take() {
            for (i, frame) in self
                .held
                .make_contiguous()
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .enumerate()
            {
                let down = ((done + i) as f32 / all as f32 * FRAC_PI_2).cos();
                *frame = frame.map(|sample| sample * down);
            }
        }
        self.ready.extend(self.held.drain(..));
        finished || some
    }

    /// Returns whether there was a resampler to finish.
    fn finish_resampler(&mut self, hold: bool) -> bool {
        match self.resampler.take() {
            Some(mut resampler) => {
                // On an error only the last few milliseconds are lost.
                let _ = resampler.finish(&mut self.fresh);
                let held = self.held.len() / 2;
                self.route(if hold { held } else { 0 });
                true
            }
            None => false,
        }
    }

    fn flush(&mut self, ring: &mut rtrb::Producer<f32>) {
        let n = (ring.slots() & !1).min(self.ready.len());
        if n == 0 {
            return;
        }
        if let Ok(chunk) = ring.write_chunk_uninit(n) {
            chunk.fill_from_iter(self.ready.drain(..n));
            self.written += (n / 2) as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Mutex;
    use std::sync::mpsc::{Sender, channel};

    use super::*;
    use crate::output::{Renderer, ring};

    const RATE: u32 = 48000;

    /// An engine driven step by step, with a fake device.
    struct Rig {
        engine: Engine,
        renderers: Receiver<Renderer>,
        renderer: Option<Renderer>,
        events: Arc<Mutex<Vec<Event>>>,
        _commands: Sender<Command>,
    }

    impl Rig {
        fn new() -> Self {
            let (commands, receiver) = channel();
            let (send, renderers) = channel();
            let events = Arc::<Mutex<Vec<Event>>>::default();
            let log = events.clone();
            let engine = Engine::new(
                receiver,
                Arc::default(),
                Arc::default(),
                Box::new(move |e| log.lock().unwrap().push(e)),
                Box::new(move |shared| {
                    let (producer, consumer) = ring(RATE);
                    let generation = shared.next_generation();
                    let _ = send.send(Renderer::new(consumer, shared.clone(), generation, RATE));
                    Ok(Output {
                        _stream: None,
                        rate: RATE,
                        ring: producer,
                    })
                }),
            );
            Self {
                engine,
                renderers,
                renderer: None,
                events,
                _commands: commands,
            }
        }

        fn step(&mut self) {
            if self.engine.ensure_output() {
                self.engine.fill();
            }
            self.engine.report();
            if let Some(renderer) = self.renderers.try_iter().last() {
                self.renderer = Some(renderer);
            }
        }

        /// Plays for this many frames and returns the left channel.
        fn listen(&mut self, frames: usize) -> Vec<f32> {
            let mut heard = Vec::new();
            while heard.len() < frames {
                self.step();
                let n = (frames - heard.len()).min(480);
                if let Some(r) = &mut self.renderer {
                    r.render(n, |_, [left, _]| heard.push(left));
                }
            }
            self.step();
            heard
        }

        fn events(&self) -> Vec<Event> {
            std::mem::take(&mut self.events.lock().unwrap())
        }

        fn position_ms(&self) -> u128 {
            self.engine.clock.position(&self.engine.shared).as_millis()
        }
    }

    fn item(id: u64, extension: &str, data: Vec<u8>) -> Item {
        Item::new(id, extension, move |_| {
            Ok(Box::new(Cursor::new(data.clone())))
        })
    }

    /// A slice of an endless 440 Hz tone as a 16-bit WAV.
    fn tone(rate: u32, frames: std::ops::Range<u32>) -> Vec<u8> {
        let mut data = Vec::new();
        for i in frames {
            let s = (f64::from(i) * 440.0 * std::f64::consts::TAU / f64::from(rate)).sin();
            let s = ((s * 16000.0) as i16).to_le_bytes();
            data.extend([s, s].concat());
        }
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * 4).to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    /// Largest departure from a pure 440 Hz tone, found through the identity
    /// `x[n+1] + x[n-1] = 2 cos(w) x[n]`. Any gap or jump sticks out.
    fn roughness(samples: &[f32]) -> f32 {
        let k = 2.0 * (440.0 * std::f64::consts::TAU / f64::from(RATE)).cos();
        samples
            .windows(3)
            .map(|w| (f64::from(w[2]) + f64::from(w[0]) - k * f64::from(w[1])).abs() as f32)
            .fold(0.0, f32::max)
    }

    #[test]
    fn consecutive_tracks_join_without_a_seam() {
        for rate in [48000, 44100] {
            let mut rig = Rig::new();
            // Split at an odd place, mid-wave.
            let (split, end) = (rate / 2 + 137, rate);
            rig.engine.handle(Command::Play(
                item(1, "wav", tone(rate, 0..split)),
                Duration::ZERO,
            ));
            rig.engine.handle(Command::SetNext(Some(item(
                2,
                "wav",
                tone(rate, split..end),
            ))));
            let heard = rig.listen(RATE as usize);
            // Leave out the fade in and the filter's edge at the very end.
            let rough = roughness(&heard[2000..RATE as usize - 2000]);
            assert!(rough < 0.001, "{rate}: {rough}");
            rig.listen(4800);
            assert_eq!(
                rig.events(),
                [Event::Started(1), Event::Started(2), Event::Finished(2)],
                "{rate}"
            );
        }
    }

    #[test]
    fn position_follows_what_is_heard() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(44100, 0..44100)),
            Duration::ZERO,
        ));
        rig.engine.handle(Command::SetNext(Some(item(
            2,
            "wav",
            tone(44100, 0..44100),
        ))));
        rig.listen(24000);
        assert_eq!(rig.position_ms(), 500);
        // The second track is in the buffer by now but is not playing yet.
        rig.engine.handle(Command::Seek(Duration::from_millis(900)));
        assert_eq!(rig.position_ms(), 900);
        // The device plays one empty block (10 ms) before the new audio is in.
        rig.listen(480 + 2400);
        assert_eq!(rig.position_ms(), 950);
        rig.listen(12000);
        assert_eq!(rig.position_ms(), 200);
        assert_eq!(rig.events(), [Event::Started(1), Event::Started(2)]);
    }

    #[test]
    fn each_item_has_its_own_level() {
        let peak = |samples: &[f32]| samples.iter().fold(0f32, |a, s| a.max(s.abs()));
        let full = 16000.0 / 32768.0;
        let mut rig = Rig::new();
        let quiet = crate::Level::new(0.5);
        let one = item(1, "wav", tone(48000, 0..48000)).with_level(quiet.clone());
        rig.engine.handle(Command::Play(one, Duration::ZERO));
        rig.engine.handle(Command::SetNext(Some(item(
            2,
            "wav",
            tone(48000, 0..96000),
        ))));
        let heard = rig.listen(48000 + 9600);
        assert!((peak(&heard[4800..47000]) - full * 0.5).abs() < 0.001);
        assert!((peak(&heard[48500..]) - full).abs() < 0.001);

        // Changed on the way, it moves without a jump.
        let slow = item(3, "wav", tone(48000, 0..480_000)).with_level(quiet.clone());
        rig.engine.handle(Command::Play(slow, Duration::ZERO));
        rig.listen(9600);
        quiet.set(0.1);
        let heard = rig.listen(96000);
        assert!(roughness(&heard) < 0.001);
        assert!((peak(&heard[90000..]) - full * 0.1).abs() < 0.001);
    }

    /// A constant level, to tell how items are mixed.
    fn constant(rate: u32, frames: u32, level: f32) -> Vec<u8> {
        let mut out = tone(rate, 0..frames);
        let sample = ((level * 32768.0) as i16).to_le_bytes();
        for old in out[44..].as_chunks_mut::<2>().0 {
            *old = sample;
        }
        out
    }

    #[test]
    fn items_overlap_when_wanted() {
        // The second needs resampling, the third belongs to its album.
        for rate in [48000, 44100] {
            let mut rig = Rig::new();
            let second = Duration::from_secs(1);
            rig.engine.shared.set_crossfade(second);
            let two = Duration::from_secs(2);
            let first = item(1, "wav", constant(48000, 96000, 0.5)).with_length(two);
            rig.engine.handle(Command::Play(first, Duration::ZERO));
            let next = item(2, "wav", constant(rate, rate * 2, 0.25)).with_length(two);
            rig.engine.handle(Command::SetNext(Some(next)));
            let heard = rig.listen(48000 + 2400);
            assert_eq!(rig.position_ms(), 50, "the second starts a second early");
            assert_eq!(rig.events(), [Event::Started(1), Event::Started(2)]);
            let last = item(3, "wav", constant(48000, 48000, 0.25)).with_length(second);
            rig.engine
                .handle(Command::SetNext(Some(last.with_gapless(true))));
            let rest = rig.listen(96000 - 2400 + 48000 + 9600);
            let heard: Vec<f32> = heard.into_iter().chain(rest).collect();

            let near = |at: usize, level: f32| {
                assert!((heard[at] - level).abs() < 0.01, "{at}: {}", heard[at]);
            };
            near(47000, 0.5);
            near(72000, 0.75 * 0.5f32.sqrt());
            near(97000, 0.25);
            // Two seconds from its start, the album goes on at once.
            for at in [143_500, 143_990, 144_010, 144_500, 191_000] {
                near(at, 0.25);
            }
            near(192_100, 0.0);
            assert_eq!(rig.events(), [Event::Started(3), Event::Finished(3)]);
        }
    }

    #[test]
    fn an_item_shorter_than_the_overlap_is_heard_whole() {
        let mut rig = Rig::new();
        rig.engine.shared.set_crossfade(Duration::from_secs(1));
        let first = item(1, "wav", constant(48000, 96000, 0.5)).with_length(Duration::from_secs(2));
        rig.engine.handle(Command::Play(first, Duration::ZERO));
        let short = Duration::from_millis(500);
        let next = item(2, "wav", constant(48000, 24000, 0.25)).with_length(short);
        rig.engine.handle(Command::SetNext(Some(next)));
        rig.listen(48000 + 2400);
        assert_eq!(rig.events(), [Event::Started(1), Event::Started(2)]);
        let heard = rig.listen(48000);
        assert!(heard[44000] > 0.0, "the first fades out to its end");
        assert_eq!(heard[46000], 0.0);
        assert_eq!(rig.events(), [Event::Finished(2)]);
    }

    #[test]
    fn the_equalizer_is_heard_at_once_and_cannot_clip() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..480_000)),
            Duration::ZERO,
        ));
        rig.listen(9600);
        let mut gains = [0.0; crate::BANDS];
        gains[8] = 12.0;
        let headroom = catbox_sound::equalizer::headroom(&gains);
        rig.engine.shared.set_bands(&gains, headroom);
        // The tone is far below the band, so only the room made is heard.
        let heard = rig.listen(9600);
        let peak = heard[4800..].iter().fold(0f32, |a, s| a.max(s.abs()));
        let expected = 16000.0 / 32768.0 * headroom;
        assert!((peak - expected).abs() < 0.005, "{peak}, not {expected}");
    }

    #[test]
    fn pause_holds_the_position() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..96000)),
            Duration::ZERO,
        ));
        rig.listen(4800);
        rig.engine.shared.set_paused(true);
        let fade = rig.listen(960);
        assert_eq!(fade[959], 0.0);
        let position = rig.position_ms();
        assert!((100..=110).contains(&position), "{position}");
        assert!(rig.listen(4800).iter().all(|s| *s == 0.0));
        assert_eq!(rig.position_ms(), position);
        rig.engine.shared.set_paused(false);
        rig.listen(4800);
        assert_eq!(rig.position_ms(), position + 100);
    }

    #[test]
    fn a_broken_file_is_skipped() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..4800)),
            Duration::ZERO,
        ));
        rig.engine
            .handle(Command::SetNext(Some(item(2, "mp3", b"nonsense".to_vec()))));
        rig.listen(1000);
        assert!(matches!(
            rig.events()[..],
            [Event::Failed(2, _), Event::Started(1)] | [Event::Started(1), Event::Failed(2, _)]
        ));
        rig.engine
            .handle(Command::SetNext(Some(item(3, "wav", tone(48000, 0..4800)))));
        rig.listen(9600);
        assert_eq!(rig.events(), [Event::Started(3), Event::Finished(3)]);

        // As the only item it fails without a stray "finished".
        rig.engine.handle(Command::Play(
            item(4, "mp3", b"nonsense".to_vec()),
            Duration::ZERO,
        ));
        rig.step();
        assert!(matches!(rig.events()[..], [Event::Failed(4, _)]));
    }

    #[test]
    fn a_new_device_continues_from_the_same_place() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..48000)),
            Duration::ZERO,
        ));
        rig.engine.handle(Command::SetNext(Some(item(
            2,
            "wav",
            tone(48000, 0..48000),
        ))));
        rig.listen(24000);
        rig.engine.shared.device_lost.store(true, Ordering::Relaxed);
        rig.step();
        assert_eq!(rig.position_ms(), 500);
        rig.listen(28800);
        assert_eq!(rig.position_ms(), 100);
        assert_eq!(rig.events(), [Event::Started(1), Event::Started(2)]);
    }

    #[test]
    fn a_device_that_stops_asking_is_opened_again() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..48000)),
            Duration::ZERO,
        ));
        rig.listen(24000);
        rig.renderer = None;
        rig.step();
        assert!(rig.renderer.is_none(), "it may just be slow");
        rig.engine.last_beat.1 = Instant::now().checked_sub(DEVICE_STALL).unwrap();
        rig.step();
        assert!(rig.renderer.is_some());
        assert_eq!(rig.position_ms(), 500);
        rig.listen(4800);
        assert_eq!(rig.position_ms(), 600);
    }

    #[test]
    fn a_device_left_behind_stays_silent() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..48000)),
            Duration::ZERO,
        ));
        rig.listen(24000);
        let mut old = rig.renderer.take().unwrap();
        rig.engine.shared.device_lost.store(true, Ordering::Relaxed);
        rig.step();
        old.render(480, |_, frame| assert_eq!(frame, [0.0; 2]));
        assert_eq!(rig.position_ms(), 500);
        let heard = rig.listen(4800);
        assert!(heard.iter().any(|s| s.abs() > 0.1));
        assert_eq!(rig.position_ms(), 600);
    }

    #[test]
    fn a_device_that_keeps_failing_is_given_time() {
        let mut rig = Rig::new();
        rig.engine.handle(Command::Play(
            item(1, "wav", tone(48000, 0..48000)),
            Duration::ZERO,
        ));
        rig.listen(480);
        rig.renderer = None;
        rig.engine.shared.device_lost.store(true, Ordering::Relaxed);
        rig.step();
        assert!(rig.renderer.is_none());
        rig.engine.last_device_attempt = Instant::now().checked_sub(DEVICE_RETRY);
        rig.step();
        assert!(rig.renderer.is_some());
        rig.listen(4800);
        assert_eq!(rig.position_ms(), 110);
    }

    /// One second of a 440 Hz tone in each format users are likely to have.
    #[test]
    fn decodes_every_format_at_its_exact_length() {
        for (name, tolerance) in [
            ("tone.mp3", 0),
            ("tone.flac", 0),
            ("tone.ogg", 0),
            // Timestamps include the encoder delay of 6.5 ms.
            ("tone.opus", 312),
            ("tone.m4a", 2048),
        ] {
            let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
            let extension = name.rsplit_once('.').unwrap().1;
            let data = std::fs::read(path).unwrap();
            let open = || Decoder::open(Box::new(Cursor::new(data.clone())), extension).unwrap();
            let count = |mut decoder: Decoder| {
                let (mut frames, mut block) = (0, Vec::new());
                while decoder.next(&mut block).unwrap() {
                    frames += block.len() / 2;
                }
                frames
            };
            let rate = open().rate();
            let frames = count(open());
            assert!(
                frames.abs_diff(rate as usize) <= tolerance,
                "{name}: {frames} frames at {rate}"
            );
            let mut decoder = open();
            decoder.seek(Duration::from_millis(600)).unwrap();
            let rest = count(decoder);
            let expected = frames - rate as usize * 6 / 10;
            assert!(
                rest.abs_diff(expected) <= tolerance.max(2),
                "{name}: {rest} left after seeking, expected {expected}"
            );
        }
    }
}
