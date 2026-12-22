//! Playing a track while it is still downloading.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::cache::Cache;
use crate::media::{Embedded, read_embedded, tags_end};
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
}

#[derive(Default)]
struct Progress {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    available: u64,
    finished: Option<Result<(), String>>,
}

impl Progress {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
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
            }),
        }
    }

    pub fn cache(&self) -> &Cache {
        &self.inner.cache
    }

    /// Starts downloading a track unless it is cached or on its way.
    pub fn prefetch(&self, track: &Track) {
        if self.inner.cache.get(&track.file).is_none() {
            self.start(track);
        }
    }

    /// Opens a track for reading, downloading it if needed. Reads wait for data
    /// that is not there yet; setting `cancel` makes them fail instead.
    pub fn open(&self, track: &Track, cancel: Arc<AtomicBool>) -> io::Result<TrackReader> {
        if let Some(path) = self.inner.cache.get(&track.file) {
            self.inner.cache.touch(&track.file);
            let file = File::open(path)?;
            return Ok(TrackReader {
                len: file.metadata()?.len(),
                source: Source::Ready(file),
                position: 0,
                cancel,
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
        let mut active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(progress) = active.get(&track.file) {
            return progress.clone();
        }
        let progress = Arc::new(Progress::default());
        active.insert(track.file.clone(), progress.clone());
        let (inner, track, shared) = (self.inner.clone(), track.clone(), progress.clone());
        thread::spawn(move || {
            let result = download(&inner, &track, &shared);
            // Out of the table first, so that a reader seeing the failure can
            // start a new download.
            inner
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&track.file);
            shared.update(|s| s.finished = Some(result.map_err(|e| e.to_string())));
        });
        progress
    }
}

fn download(inner: &Inner, track: &Track, progress: &Progress) -> Result<(), Error> {
    let mut attempt = 1;
    loop {
        let result = inner
            .cache
            .fetch_with(&inner.catbox, track, &mut |available| {
                progress.update(|s| s.available = available)
            });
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
        // The timeout is for noticing cancellation, which does not notify.
        state = progress
            .changed
            .wait_timeout(state, Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner())
            .0;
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
