//! Genres of tracks that were added before the library had them.

use std::sync::mpsc::Receiver;

use super::*;

/// Lets the first synchronization finish, as another device may know them.
const DELAY: Duration = Duration::from_secs(15);
/// Each time the list on screen is made anew.
const AT_ONCE: usize = 25;

pub(super) type GenreJob = (Downloader, Vec<Track>);

/// Reads tags one track at a time, not to be in the way of the music.
pub(super) fn find_genres(dir: &Path) -> Sender<GenreJob> {
    let covers = dir.join("covers");
    let (sender, jobs): (_, Receiver<GenreJob>) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut tried = HashSet::new();
        for (downloader, tracks) in jobs {
            let mut found = Vec::new();
            for track in tracks {
                // One that failed gets another chance after a restart.
                if !tried.insert(track.file.clone()) {
                    continue;
                }
                let Ok(embedded) = downloader.peek(&track) else {
                    continue;
                };
                // Saves a download when albums and artists are shown.
                tiles::keep_cover(&covers, &track, embedded.cover);
                found.push((track.file, embedded.genre.unwrap_or_default()));
                if found.len() == AT_ONCE {
                    let found = std::mem::take(&mut found);
                    post(move |app| app.on_genres(found));
                }
            }
            if !found.is_empty() {
                post(move |app| app.on_genres(found));
            }
        }
    });
    sender
}

impl App {
    pub(super) fn find_genres_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.genres_soon
            .start(slint::TimerMode::SingleShot, DELAY, move || {
                if let Some(app) = weak.upgrade() {
                    app.find_genres();
                }
            });
    }

    fn find_genres(&self) {
        let downloader = self.playback.borrow().downloader.clone();
        let (Some(downloader), Ok(mut tracks)) = (downloader, self.library.borrow().tracks())
        else {
            return;
        };
        tracks.retain(|t| t.genre.is_none());
        // Those on disk are done at once.
        tracks.sort_by_key(|t| self.cache.get(&t.file).is_none());
        if !tracks.is_empty() {
            // Fails only if the thread has died; then there are no genres.
            let _ = self.genre_jobs.send((downloader, tracks));
        }
    }

    fn on_genres(self: &Rc<Self>, found: Vec<(FileName, String)>) {
        self.edit(|library| {
            for (file, genre) in found {
                if let Some(mut track) = library.track(&file)?
                    && track.genre.is_none()
                {
                    track.genre = Some(genre);
                    library.update_track(&track)?;
                }
            }
            Ok(())
        });
    }
}
