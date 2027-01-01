//! Ties the queue to the audio engine.

use std::time::Duration;

use catbox_audio::{BANDS, Event, Item, Level, MediaSource, Player};
use catbox_core::{Downloader, FileName, Track, TrackReader};

use crate::queue::Queue;
use catbox_core::leveling::Gains;

/// Give up after this many tracks in a row fail, for example when offline.
const MAX_FAILURES: u32 = 5;

pub struct Playback {
    player: Player,
    pub downloader: Option<Downloader>,
    pub queue: Queue,
    last_id: u64,
    current: Option<u64>,
    /// Where to continue a track from an earlier run that is not loaded yet.
    resume: Option<Duration>,
    /// Handed to the engine to follow without a gap: id and queue position.
    upcoming: Option<(u64, usize)>,
    failures: u32,
    /// Whether to pause once the current track ends.
    stop_after: bool,
    gains: Gains,
    /// Levels of the last few items handed to the engine.
    levels: Vec<(FileName, Level)>,
}

/// What the interface has to react to.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    None,
    /// Another track is playing.
    Track,
    Stopped,
    Error(String),
}

impl Playback {
    pub fn new(on_event: impl Fn(Event) + Send + 'static) -> Self {
        Self {
            player: Player::new(on_event),
            downloader: None,
            queue: Queue::default(),
            last_id: 0,
            current: None,
            resume: None,
            upcoming: None,
            failures: 0,
            stop_after: false,
            gains: Gains::default(),
            levels: Vec::new(),
        }
    }

    /// Takes effect on what is playing too.
    pub fn set_gains(&mut self, gains: Gains) {
        for (file, level) in &self.levels {
            level.set(gains.of(file));
        }
        self.gains = gains;
    }

    pub fn set_crossfade(&self, length: Duration) {
        self.player.set_crossfade(length);
    }

    pub fn set_stop_after(&mut self, stop: bool, find: &dyn Fn(&FileName) -> Option<Track>) {
        self.stop_after = stop;
        self.refresh_next(find);
    }

    pub fn stops_after(&self) -> bool {
        self.stop_after
    }

    pub fn set_equalizer(&self, gains: &[f32; BANDS]) {
        self.player.set_equalizer(gains);
    }

    /// The track that follows the current one.
    pub fn next_track(&self) -> Option<&FileName> {
        self.queue.at(self.upcoming?.1)
    }

    /// Brings back the queue of an earlier run, paused.
    pub fn restore(&mut self, queue: Queue, position: Duration) {
        if queue.is_valid() {
            self.queue = queue;
            self.resume = Some(position);
        }
    }

    /// The track that is playing, loading or waiting to be resumed.
    pub fn track(&self) -> Option<&FileName> {
        if self.current.is_some() || self.resume.is_some() {
            self.queue.current()
        } else {
            None
        }
    }

    pub fn is_playing(&self) -> bool {
        self.current.is_some() && !self.player.is_paused()
    }

    pub fn position(&self) -> Duration {
        match self.current {
            Some(_) => self.player.position(),
            None => self.resume.unwrap_or_default(),
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume);
    }

    /// Plays the track at a queue position. `find` looks tracks up by name;
    /// ones that were removed meanwhile are passed over.
    pub fn play_at(&mut self, position: usize, find: &dyn Fn(&FileName) -> Option<Track>) -> bool {
        self.play_from(position, Duration::ZERO, find)
    }

    fn play_from(
        &mut self,
        position: usize,
        mut from: Duration,
        find: &dyn Fn(&FileName) -> Option<Track>,
    ) -> bool {
        let mut position = position;
        self.resume = None;
        for _ in 0..=MAX_FAILURES {
            let item = self.item(position, find);
            if let Some((id, item)) = item {
                self.queue.move_to(position);
                self.current = Some(id);
                self.player.play(item, from);
                self.refresh_next(find);
                return true;
            }
            // Meant for the track that turned out to be missing.
            from = Duration::ZERO;
            match self.queue.after(position, true) {
                Some(next) => position = next,
                None => break,
            }
        }
        self.stop();
        false
    }

    pub fn next(&mut self, find: &dyn Fn(&FileName) -> Option<Track>) -> bool {
        match self.queue.after(self.queue.position(), true) {
            Some(position) => self.play_at(position, find),
            None => {
                self.stop();
                false
            }
        }
    }

    /// Restarts the track, or goes back if it has only just begun.
    pub fn previous(&mut self, find: &dyn Fn(&FileName) -> Option<Track>) {
        let early = self.position() < Duration::from_secs(3);
        match self.queue.before(self.queue.position()) {
            Some(position) if early => {
                self.play_at(position, find);
            }
            _ => self.seek(Duration::ZERO),
        }
    }

    /// Pauses, resumes, or starts the queue over after it ended.
    pub fn toggle(&mut self, find: &dyn Fn(&FileName) -> Option<Track>) {
        if self.current.is_some() {
            self.player.set_paused(!self.player.is_paused());
        } else if self.queue.current().is_some() {
            let from = self.resume.take().unwrap_or_default();
            self.play_from(self.queue.position(), from, find);
        }
    }

    pub fn seek(&mut self, position: Duration) {
        if self.current.is_some() {
            self.player.seek(position);
        } else if let Some(resume) = &mut self.resume {
            *resume = position;
        }
    }

    pub fn stop(&mut self) {
        self.player.stop();
        self.current = None;
        self.resume = None;
        self.upcoming = None;
    }

    /// Call whenever the queue or its order changed.
    pub fn refresh_next(&mut self, find: &dyn Fn(&FileName) -> Option<Track>) {
        if self.current.is_some() {
            self.queue_after(self.queue.position(), false, find);
        }
    }

    fn queue_after(
        &mut self,
        position: usize,
        skip: bool,
        find: &dyn Fn(&FileName) -> Option<Track>,
    ) {
        let next = self.queue.after(position, skip);
        let next = next.filter(|_| !self.stop_after);
        let before = self.queue.at(position).and_then(find);
        let item = next.and_then(|p| Some((p, self.item(p, find)?)));
        self.upcoming = item.as_ref().map(|(p, (id, _))| (*id, *p));
        let after = next.and_then(|p| self.queue.at(p)).and_then(find);
        let gapless = matches!((before, after), (Some(a), Some(b)) if is_continued(&a, &b));
        self.player
            .set_next(item.map(|(_, (_, item))| item.with_gapless(gapless)));
        // Two ahead, so that skipping forward is instant as well.
        if let (Some(downloader), Some(next)) = (&self.downloader, next) {
            // The last one asked for comes first.
            for p in [self.queue.after(next, true), Some(next)]
                .into_iter()
                .flatten()
            {
                if let Some(track) = self.queue.at(p).and_then(find) {
                    downloader.prefetch(&track);
                }
            }
        }
    }

    pub fn handle(&mut self, event: Event, find: &dyn Fn(&FileName) -> Option<Track>) -> Change {
        match event {
            Event::Started(id) => {
                self.failures = 0;
                if let Some((next, position)) = self.upcoming
                    && next == id
                {
                    self.queue.move_to(position);
                    self.current = Some(id);
                    self.refresh_next(find);
                    return Change::Track;
                }
                Change::None
            }
            Event::Finished(id) if self.current == Some(id) => {
                let next = self.queue.after(self.queue.position(), false);
                let paused = std::mem::take(&mut self.stop_after);
                self.stop();
                if let Some(next) = next.filter(|_| paused) {
                    self.queue.move_to(next);
                    self.resume = Some(Duration::ZERO);
                }
                Change::Stopped
            }
            Event::Finished(_) => Change::None,
            Event::Failed(id, message) => {
                self.failures += 1;
                if self.failures > MAX_FAILURES {
                    self.stop();
                } else if self.current == Some(id) {
                    self.next(find);
                } else if let Some((next, position)) = self.upcoming
                    && next == id
                {
                    self.queue_after(position, true, find);
                }
                Change::Error(message)
            }
            Event::NoDevice(message) => Change::Error(message),
        }
    }

    fn item(
        &mut self,
        position: usize,
        find: &dyn Fn(&FileName) -> Option<Track>,
    ) -> Option<(u64, Item)> {
        let downloader = self.downloader.clone()?;
        let track = self.queue.at(position).and_then(find)?;
        self.last_id += 1;
        let extension = track.file.extension().to_owned();
        let level = Level::new(self.gains.of(&track.file));
        // The engine holds two at most; a few more may be on their way.
        self.levels.truncate(7);
        self.levels.insert(0, (track.file.clone(), level.clone()));
        let length = Duration::from_millis(track.duration_ms);
        let item = Item::new(self.last_id, extension, move |cancel| {
            Ok(Box::new(Source(downloader.open(&track, cancel)?)))
        });
        Some((self.last_id, item.with_level(level).with_length(length)))
    }
}

/// Whether `b` comes right after `a` on an album.
fn is_continued(a: &Track, b: &Track) -> bool {
    a.album.is_some()
        && (&a.album, a.disc_number) == (&b.album, b.disc_number)
        && a.main_artist() == b.main_artist()
        && a.track_number
            .is_some_and(|n| b.track_number == Some(n + 1))
}

pub struct Source(pub TrackReader);

impl std::io::Read for Source {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buffer)
    }
}

impl std::io::Seek for Source {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

impl MediaSource for Source {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.0.byte_len())
    }
}
