//! Playing a track while it is still downloading.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::cache::Cache;
use crate::media::{Embedded, read_embedded, tags_end};
use crate::parts::TURN;
use crate::{Catbox, Error, FileName, Track};

const ATTEMPTS: u32 = 4;

/// Downloads tracks in the background, each at most once at a time.
#[derive(Clone)]
pub struct Downloader {
    inner: Arc<Inner>,
}

struct Inner {
    catbox: Catbox,
    cache: Arc<Cache>,
    active: Mutex<HashMap<FileName, Arc<Progress>>>,
    requests: AtomicU64,
}

impl Inner {
    fn active(&self) -> MutexGuard<'_, HashMap<FileName, Arc<Progress>>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What is being played comes first, then what was asked for last. They do
    /// not share the connection, as it may be just enough for one.
    fn is_first(&self, progress: &Progress) -> bool {
        let rank = progress.rank();
        self.active().values().all(|other| other.rank() <= rank)
    }
}

#[derive(Default)]
struct Progress {
    state: Mutex<State>,
    changed: Condvar,
    /// How many readers play it.
    players: AtomicUsize,
    /// The number of the last request for it. Zero if it is only for later.
    request: AtomicU64,
    /// Whoever wanted it for later does not any more.
    given_up: AtomicBool,
}

#[derive(Default)]
struct State {
    available: u64,
    finished: Option<Result<(), String>>,
}

impl Progress {
    fn rank(&self) -> (bool, u64) {
        let played = self.players.load(Ordering::Relaxed) > 0;
        (played, self.request.load(Ordering::Relaxed))
    }

    fn is_unwanted(&self) -> bool {
        self.given_up.load(Ordering::Relaxed) && self.request.load(Ordering::Relaxed) == 0
    }

    fn check(&self) -> Result<(), Error> {
        match self.is_unwanted() {
            true => Err(Error::Stopped),
            false => Ok(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Not for long, to notice cancellation, which does not notify.
    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait_timeout(state, Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner())
            .0
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

impl Downloader {
    pub fn new(catbox: Catbox, cache: Arc<Cache>) -> Self {
        Self {
            inner: Arc::new(Inner {
                catbox,
                cache,
                active: Mutex::default(),
                requests: AtomicU64::default(),
            }),
        }
    }

    pub fn cache(&self) -> &Cache {
        &self.inner.cache
    }

    /// Tracks on their way that somebody still waits for.
    pub fn running(&self) -> Vec<FileName> {
        let active = self.inner.active();
        let wanted = active
            .iter()
            .filter(|(_, progress)| !progress.is_unwanted());
        wanted.map(|(file, _)| file.clone()).collect()
    }

    /// Starts downloading a track unless it is cached or on its way. It waits
    /// for those that are played and for later requests.
    pub fn prefetch(&self, track: &Track) {
        if self.inner.cache.get(&track.file).is_none() {
            self.start(track);
        }
    }

    /// Downloads a track to have it later, after all that others ask for, and
    /// waits until it is there. Setting `cancel` ends the wait, and the
    /// download too if nobody else wants it.
    pub fn fetch(&self, track: &Track, cancel: &AtomicBool) -> io::Result<()> {
        if self.inner.cache.get(&track.file).is_some() {
            return Ok(());
        }
        let progress = self.start_as(track, 0);
        let mut state = progress.lock();
        loop {
            match &state.finished {
                Some(Ok(())) => return Ok(()),
                Some(Err(message)) => return Err(io::Error::other(message.clone())),
                None if cancel.load(Ordering::Relaxed) => {
                    progress.given_up.store(true, Ordering::Relaxed);
                    return Err(io::Error::other("cancelled"));
                }
                None => state = progress.wait(state),
            }
        }
    }

    /// Opens a track to play it, downloading it before all others if needed.
    /// Reads wait for data that is not there yet; setting `cancel` makes them
    /// fail instead.
    pub fn open(&self, track: &Track, cancel: Arc<AtomicBool>) -> io::Result<TrackReader> {
        let mut reader = self.open_behind(track, cancel)?;
        if let Source::Downloading { progress, .. } = &reader.source {
            progress.players.fetch_add(1, Ordering::Relaxed);
            reader.plays = true;
        }
        Ok(reader)
    }

    /// Opens a track to look into it. Its download lets others go first.
    pub fn open_behind(&self, track: &Track, cancel: Arc<AtomicBool>) -> io::Result<TrackReader> {
        if let Some(path) = self.inner.cache.get(&track.file) {
            self.inner.cache.touch(&track.file);
            let file = File::open(path)?;
            return Ok(TrackReader {
                len: file.metadata()?.len(),
                source: Source::Ready(file),
                position: 0,
                cancel,
                plays: false,
            });
        }
        Ok(TrackReader {
            len: track.size,
            source: Source::Downloading {
                progress: self.start(track),
                part: self.inner.cache.part_path(&track.file),
                file: None,
            },
            position: 0,
            cancel,
            plays: false,
        })
    }

    /// Cover, lyrics and genre of a track. If it is not on disk, only its start is
    /// fetched, which nearly always has them.
    pub fn peek(&self, track: &Track) -> crate::Result<Embedded> {
        const START: u64 = 3 * 1024 * 1024;
        if let Some(path) = self.inner.cache.get(&track.file) {
            let file = File::open(&path).map_err(|e| Error::file(&path, e))?;
            return Ok(read_embedded(file).unwrap_or_default());
        }
        let mut source = self.inner.catbox.open(&track.file)?;
        let mut start = Vec::new();
        // Most of the time, much less than that is enough.
        let mut wanted = 4096;
        loop {
            let missing = wanted - start.len() as u64;
            let got = (&mut source).take(missing).read_to_end(&mut start);
            let over = (got.map_err(Error::Interrupted)? as u64) < missing;
            let end = tags_end(&start).unwrap_or(START).min(START);
            if end > wanted && !over {
                wanted = end;
                continue;
            }
            let found = read_embedded(io::Cursor::new(&start));
            if found.is_some() || over || wanted >= START {
                return Ok(found.unwrap_or_default());
            }
            wanted = START;
        }
    }

    fn start(&self, track: &Track) -> Arc<Progress> {
        let request = self.inner.requests.fetch_add(1, Ordering::Relaxed);
        self.start_as(track, request + 1)
    }

    fn start_as(&self, track: &Track, request: u64) -> Arc<Progress> {
        let mut active = self.inner.active();
        if let Some(progress) = active.get(&track.file) {
            progress.request.fetch_max(request, Ordering::Relaxed);
            progress.given_up.store(false, Ordering::Relaxed);
            return progress.clone();
        }
        let progress = Arc::new(Progress::default());
        progress.request.store(request, Ordering::Relaxed);
        active.insert(track.file.clone(), progress.clone());
        let (inner, track, shared) = (self.inner.clone(), track.clone(), progress.clone());
        thread::spawn(move || {
            let result = loop {
                let result = download(&inner, &track, &shared);
                let mut active = inner.active();
                // Somebody may have asked for it just when it stopped.
                if matches!(result, Err(Error::Stopped)) && !shared.is_unwanted() {
                    continue;
                }
                // Out of the table first, so that a reader seeing the failure
                // can start a new download.
                active.remove(&track.file);
                break result;
            };
            shared.update(|s| s.finished = Some(result.map_err(|e| e.to_string())));
        });
        progress
    }
}

fn download(inner: &Inner, track: &Track, progress: &Progress) -> Result<(), Error> {
    let mut attempt = 1;
    loop {
        while !inner.is_first(progress) {
            progress.check()?;
            thread::sleep(TURN);
        }
        progress.check()?;
        let result = inner.cache.fetch_with(
            &inner.catbox,
            track,
            &|| progress.check().map(|()| inner.is_first(progress)),
            &mut |available| {
                progress.update(|s| s.available = available);
                progress.check()
            },
        );
        match result {
            Err(error) if error.is_transient() && attempt < ATTEMPTS => {
                thread::sleep(Duration::from_millis(500 << attempt));
                attempt += 1;
            }
            other => return other.map(drop),
        }
    }
}

/// A seekable track, complete or still arriving.
pub struct TrackReader {
    source: Source,
    len: u64,
    position: u64,
    cancel: Arc<AtomicBool>,
    /// Counts as a player of the download.
    plays: bool,
}

impl Drop for TrackReader {
    fn drop(&mut self) {
        if let (true, Source::Downloading { progress, .. }) = (self.plays, &self.source) {
            progress.players.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

enum Source {
    Ready(File),
    Downloading {
        progress: Arc<Progress>,
        part: PathBuf,
        /// Stays valid when the finished file is renamed.
        file: Option<File>,
    },
}

impl TrackReader {
    pub fn byte_len(&self) -> u64 {
        self.len
    }
}

impl Read for TrackReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() || self.position >= self.len {
            return Ok(0);
        }
        let (file, limit) = match &mut self.source {
            Source::Ready(file) => (file, u64::MAX),
            Source::Downloading {
                progress,
                part,
                file,
            } => {
                let available = wait_for(progress, self.position, &self.cancel)?;
                let file = match file {
                    Some(file) => file,
                    None => file.insert(open_part(part)?),
                };
                (file, available - self.position)
            }
        };
        file.seek(SeekFrom::Start(self.position))?;
        let n = (buffer.len() as u64).min(limit) as usize;
        let n = file.read(&mut buffer[..n])?;
        self.position += n as u64;
        Ok(n)
    }
}

/// Waits until there is data past `position` and returns how far it reaches.
fn wait_for(progress: &Progress, position: u64, cancel: &AtomicBool) -> io::Result<u64> {
    let mut state = progress.lock();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        if state.available > position {
            return Ok(state.available);
        }
        match &state.finished {
            Some(Ok(())) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Some(Err(message)) => return Err(io::Error::other(message.clone())),
            None => {}
        }
        state = progress.wait(state);
    }
}

/// The file may have been completed and renamed since its data was announced.
fn open_part(part: &std::path::Path) -> io::Result<File> {
    match File::open(part) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => File::open(part.with_extension("")),
        other => other,
    }
}

impl Seek for TrackReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.position.checked_add_signed(n),
        };
        self.position = target.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}
