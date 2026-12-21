//! Ties the queue to the audio engine.

use std::time::Duration;

use catbox_audio::{Event, Item, MediaSource, Player};
use catbox_core::{Downloader, FileName, Track, TrackReader};

use crate::queue::Queue;

/// Give up after this many tracks in a row fail, for example when offline.
const MAX_FAILURES: u32 = 5;

pub struct Playback {
    player: Player,
    pub downloader: Option<Downloader>,
    pub queue: Queue,
    last_id: u64,
    current: Option<u64>,
    /// Handed to the engine to follow without a gap: id and queue position.
    upcoming: Option<(u64, usize)>,
    failures: u32,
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
            upcoming: None,
            failures: 0,
        }
    }

    /// The track that is playing or loading.
    pub fn track(&self) -> Option<&FileName> {
        self.current.and_then(|_| self.queue.current())
    }

    pub fn is_playing(&self) -> bool {
        self.current.is_some() && !self.player.is_paused()
    }

    pub fn position(&self) -> Duration {
        match self.current {
            Some(_) => self.player.position(),
            None => Duration::ZERO,
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume);
    }

    /// Plays the track at a queue position. `find` looks tracks up by name;
    /// ones that were removed meanwhile are passed over.
    pub fn play_at(&mut self, position: usize, find: &dyn Fn(&FileName) -> Option<Track>) -> bool {
        let mut position = position;
        for _ in 0..=MAX_FAILURES {
            let item = self.item(position, find);
            if let Some((id, item)) = item {
                self.queue.move_to(position);
                self.current = Some(id);
                self.player.play(item, Duration::ZERO);
                self.refresh_next(find);
                return true;
            }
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
            self.play_at(self.queue.position(), find);
        }
    }

    pub fn seek(&self, position: Duration) {
        if self.current.is_some() {
            self.player.seek(position);
        }
    }

    pub fn stop(&mut self) {
        self.player.stop();
        self.current = None;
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
        let item = next.and_then(|p| Some((p, self.item(p, find)?)));
        self.upcoming = item.as_ref().map(|(p, (id, _))| (*id, *p));
        self.player.set_next(item.map(|(_, (_, item))| item));
        // Two ahead, so that skipping forward is instant as well.
        if let (Some(downloader), Some(next)) = (&self.downloader, next) {
            for p in [Some(next), self.queue.after(next, true)]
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
                self.stop();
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
        let item = Item::new(self.last_id, extension, move |cancel| {
            Ok(Box::new(Source(downloader.open(&track, cancel)?)))
        });
        Some((self.last_id, item))
    }
}

struct Source(TrackReader);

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
