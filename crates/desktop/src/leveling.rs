//! Measures how loud tracks are that nothing is known about.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use catbox_core::leveling::TARGET;
use catbox_core::media::read_loudness;
use catbox_core::{Downloader, FileName, Loudness, Track};

use crate::playback::Source;

struct Request {
    track: Track,
    downloader: Downloader,
    /// Otherwise only if it is on disk already.
    wait_for_download: bool,
}

/// A thread that measures one track at a time.
pub struct Measurer {
    waiting: Arc<(Mutex<VecDeque<Request>>, Condvar)>,
}

impl Measurer {
    /// `on_done` runs on that thread.
    pub fn start(on_done: impl Fn(FileName, Loudness) + Send + 'static) -> Self {
        let waiting = Arc::<(Mutex<VecDeque<Request>>, Condvar)>::default();
        let queue = waiting.clone();
        std::thread::spawn(move || {
            loop {
                let request = {
                    let (requests, added) = &*queue;
                    let mut requests = requests.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        match requests.pop_front() {
                            Some(request) => break request,
                            None => {
                                requests = added.wait(requests).unwrap_or_else(|e| e.into_inner());
                            }
                        }
                    }
                };
                if let Some(loudness) = examine(&request) {
                    on_done(request.track.file, loudness);
                }
            }
        });
        Self { waiting }
    }

    /// Measures a track that is about to be heard before all others.
    pub fn soon(&self, track: Track, downloader: Downloader) {
        self.add(track, downloader, true);
    }

    /// Measures a track once there is nothing better to do.
    pub fn later(&self, track: Track, downloader: Downloader) {
        self.add(track, downloader, false);
    }

    fn add(&self, track: Track, downloader: Downloader, soon: bool) {
        let (requests, added) = &*self.waiting;
        let mut requests = requests.lock().unwrap_or_else(|e| e.into_inner());
        requests.retain(|r| r.track.file != track.file);
        let request = Request {
            track,
            downloader,
            wait_for_download: soon,
        };
        if soon {
            requests.push_front(request);
        } else {
            requests.push_back(request);
        }
        added.notify_one();
    }
}

/// Trusts the tags, and listens to the track if there are none.
fn examine(request: &Request) -> Option<Loudness> {
    let Request {
        track, downloader, ..
    } = request;
    if !request.wait_for_download && downloader.cache().get(&track.file).is_none() {
        return None;
    }
    let open = || downloader.open_behind(track, Arc::default()).ok();
    if let Some(tagged) = read_loudness(open()?) {
        return Some(tagged);
    }
    let source = Box::new(Source(open()?));
    let measured = catbox_audio::measure(source, track.file.extension()).ok()??;
    Some(Loudness {
        gain: TARGET - measured.lufs,
        peak: Some(measured.peak),
        album_gain: None,
        album_peak: None,
    })
}
