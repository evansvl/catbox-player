//! Connects the interface to the library, the worker and playback. Lives on the
//! interface thread.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::Result;
use catbox_audio::Event;
use catbox_core::cache::Cache;
use catbox_core::media::read_cover;
use catbox_core::{Account, Downloader, Endpoints, FileName, Library, Track};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, VecModel};
use souvlaki::{MediaControlEvent, SeekDirection};

use crate::media_keys::MediaKeys;
use crate::playback::{Change, Playback};
use crate::queue::Repeat;
use crate::worker::{self, Job, Update};
use crate::{AppWindow, Page, PlaylistRow, TrackRow, View};

const CACHE_LIMIT: u64 = 5 * 1024 * 1024 * 1024;
/// Quiet time after an edit before it is sent, so that a series goes at once.
const SYNC_DELAY: Duration = Duration::from_secs(5);
const SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Runs something with the app on the interface thread, from any thread.
fn post(action: impl FnOnce(&Rc<App>) + Send + 'static) {
    // Fails only when the interface is already gone.
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = APP.with_borrow(Clone::clone) {
            action(&app);
        }
    });
}

pub struct App {
    ui: AppWindow,
    library: RefCell<Library>,
    playback: RefCell<Playback>,
    media_keys: RefCell<MediaKeys>,
    jobs: Sender<Job>,
    cache: Arc<Cache>,
    account: RefCell<Option<Account>>,
    /// Files behind the rows on screen.
    rows: RefCell<Vec<FileName>>,
    /// The track whose cover is shown or being loaded.
    cover_of: RefCell<Option<FileName>>,
    sync_soon: Timer,
    sync_regularly: Timer,
    progress: Timer,
}

pub fn run(dir: &Path, endpoints: Endpoints) -> Result<()> {
    let ui = AppWindow::new()?;
    let jobs = worker::start(dir, endpoints, |update| {
        post(move |app| app.on_update(update))
    })?;
    let app = Rc::new(App {
        library: RefCell::new(Library::open(&dir.join("library.db"))?),
        playback: RefCell::new(Playback::new(|event| post(move |app| app.on_event(event)))),
        media_keys: RefCell::default(),
        jobs,
        cache: Arc::new(Cache::open(dir.join("tracks"))?),
        account: RefCell::default(),
        rows: RefCell::default(),
        cover_of: RefCell::default(),
        sync_soon: Timer::default(),
        sync_regularly: Timer::default(),
        progress: Timer::default(),
        ui,
    });
    app.connect();
    app.restore_settings();
    app.reload();
    APP.set(Some(app.clone()));
    app.send(Job::LoadAccount);
    app.ui.show()?;
    // The system panel needs the window to be on screen.
    Timer::single_shot(Duration::from_millis(200), || {
        post(|app| {
            let keys = MediaKeys::new(app.ui.window(), |event| {
                post(move |app| app.on_media_key(event));
            });
            *app.media_keys.borrow_mut() = keys;
            app.show_playback();
        });
    });
    slint::run_event_loop()?;
    APP.set(None);
    Ok(())
}

impl App {
    fn connect(self: &Rc<Self>) {
        /// Registers a callback that holds the app weakly.
        macro_rules! on {
            ($register:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                self.ui.$register(move |$($arg),*| {
                    if let Some($app) = weak.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(on_show, |app, view, id| {
            app.ui.set_view(view);
            app.ui.set_playlist_id(id);
            app.ui.set_selected(-1);
            app.reload();
        });
        on!(on_search, |app, _query| {
            app.ui.set_selected(-1);
            app.reload();
        });
        on!(on_play, |app, row| app.play_row(row as usize));
        on!(on_play_next, |app, file| app.play_next(&file));
        on!(on_toggle, |app| app.control(|p, find| p.toggle(find)));
        on!(on_next, |app| app.control(|p, find| {
            p.next(find);
        }));
        on!(on_previous, |app| app.control(|p, find| p.previous(find)));
        on!(on_seek, |app, value| app.seek(value));
        on!(on_set_volume, |app, value| {
            app.ui.set_volume(value);
            app.playback.borrow().set_volume(value);
            app.remember("volume", &value);
        });
        on!(on_toggle_shuffle, |app| {
            app.control(|p, find| {
                p.queue.set_shuffle(!p.queue.shuffle());
                p.refresh_next(find);
            });
            app.show_modes();
        });
        on!(on_cycle_repeat, |app| {
            app.control(|p, find| {
                p.queue.repeat = match p.queue.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                p.refresh_next(find);
            });
            app.show_modes();
        });
        on!(on_like, |app, file| app.edit(|library| {
            let file = file.parse()?;
            let liked = library.is_liked(&file)?;
            library.set_liked(&file, !liked)
        }));
        on!(on_add_to_playlist, |app, id, file| app.edit(|library| {
            let file = file.parse()?;
            if let Some(mut playlist) = playlist(library, &id)? {
                playlist.tracks.push(file);
                library.save_playlist(&playlist)?;
            }
            Ok(())
        }));
        on!(on_take_out_of_playlist, |app, row| {
            let file = app.rows.borrow().get(row as usize).cloned();
            let id = app.ui.get_playlist_id();
            app.edit(|library| {
                if let (Some(file), Some(mut playlist)) = (file, playlist(library, &id)?) {
                    playlist.tracks.retain(|f| *f != file);
                    library.save_playlist(&playlist)?;
                }
                Ok(())
            });
        });
        on!(on_create_playlist, |app, name| app.edit(|library| {
            library.create_playlist(name.trim()).map(drop)
        }));
        on!(on_remove_playlist, |app, id| {
            if app.ui.get_playlist_id() == id {
                app.ui.set_view(View::All);
                app.ui.set_playlist_id("".into());
            }
            app.edit(|library| library.remove_playlist(&id));
        });
        on!(on_remove_track, |app, file| {
            if app.playback.borrow().track().map(FileName::as_str) == Some(file.as_str()) {
                app.control(|p, find| {
                    p.next(find);
                });
            }
            app.edit(|library| library.remove_track(&file.parse()?));
            app.control(|p, find| p.refresh_next(find));
        });
        on!(on_add_files, |app| app.choose(|dialog| dialog
            .add_filter(
                "Музыка",
                &[
                    "mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "aiff"
                ]
            )
            .pick_files()));
        on!(on_add_folder, |app| app
            .choose(rfd::FileDialog::pick_folders));
        on!(on_sync, |app| app.sync_now());
        on!(on_create_library, |app, hash| {
            app.ui.set_busy(true);
            app.send(Job::Create(hash.into()));
        });
        on!(on_join_library, |app, code| {
            app.ui.set_busy(true);
            app.send(Job::Join(code.into()));
        });
        on!(on_show_pairing, |app| app.show_pairing());

        let weak = Rc::downgrade(self);
        self.sync_regularly
            .start(slint::TimerMode::Repeated, SYNC_INTERVAL, move || {
                if let Some(app) = weak.upgrade() {
                    app.sync_now();
                }
            });
        let weak = Rc::downgrade(self);
        self.progress
            .start(slint::TimerMode::Repeated, PROGRESS_INTERVAL, move || {
                if let Some(app) = weak.upgrade() {
                    app.show_progress();
                }
            });
        self.progress.stop();
    }

    fn send(&self, job: Job) {
        // The worker lives as long as the app.
        let _ = self.jobs.send(job);
    }

    // Library

    /// Changes the library, refreshes the screen and schedules a sync.
    fn edit(self: &Rc<Self>, change: impl FnOnce(&mut Library) -> catbox_core::Result<()>) {
        let result = change(&mut self.library.borrow_mut());
        match result {
            Ok(()) => {
                self.reload();
                self.sync_later();
            }
            Err(error) => self.show_status(&error.to_string(), true),
        }
    }

    fn sync_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.sync_soon
            .start(slint::TimerMode::SingleShot, SYNC_DELAY, move || {
                if let Some(app) = weak.upgrade() {
                    app.sync_now();
                }
            });
    }

    fn sync_now(self: &Rc<Self>) {
        self.sync_soon.stop();
        if self.account.borrow().is_none() {
            return;
        }
        if self.ui.get_busy() {
            // Try again once the current job may be over.
            self.sync_later();
        } else {
            self.ui.set_busy(true);
            self.send(Job::Sync);
        }
    }

    fn reload(&self) {
        if let Err(error) = self.try_reload() {
            self.show_status(&error.to_string(), true);
        }
    }

    fn try_reload(&self) -> Result<()> {
        let library = self.library.borrow();
        let all = library.tracks()?;
        let liked = library.liked()?;
        let playlists = library.playlists()?;
        self.ui.set_library_size(all.len() as i32);
        self.ui
            .set_liked_count(all.iter().filter(|t| liked.contains(&t.file)).count() as i32);

        let mut shown: Vec<Track> = match self.ui.get_view() {
            View::All => all,
            View::Liked => all
                .into_iter()
                .filter(|t| liked.contains(&t.file))
                .collect(),
            View::Playlist => {
                let by_file: std::collections::HashMap<_, _> =
                    all.into_iter().map(|t| (t.file.clone(), t)).collect();
                let id = self.ui.get_playlist_id();
                playlists
                    .iter()
                    .filter(|p| p.id == id.as_str())
                    .flat_map(|p| &p.tracks)
                    .filter_map(|file| by_file.get(file).cloned())
                    .collect()
            }
        };
        let query = self.ui.get_query();
        shown.retain(|t| t.matches(&query));

        let minutes = shown.iter().map(|t| t.duration_ms).sum::<u64>() / 60_000;
        self.ui.set_summary(
            format!(
                "Треков: {}, {} ч {} мин",
                shown.len(),
                minutes / 60,
                minutes % 60
            )
            .into(),
        );
        let rows: Vec<TrackRow> = shown
            .iter()
            .map(|t| track_row(t, liked.contains(&t.file)))
            .collect();
        *self.rows.borrow_mut() = shown.into_iter().map(|t| t.file).collect();
        self.ui.set_tracks(ModelRc::new(VecModel::from(rows)));
        let playlists: Vec<PlaylistRow> = playlists
            .into_iter()
            .map(|p| PlaylistRow {
                id: p.id.into(),
                name: p.name.into(),
                count: p.tracks.len() as i32,
            })
            .collect();
        self.ui
            .set_playlists(ModelRc::new(VecModel::from(playlists)));
        drop(library);
        self.show_now();
        Ok(())
    }

    fn on_update(self: &Rc<Self>, update: Update) {
        match update {
            Update::Account(Some((account, catbox))) => {
                let downloader = Downloader::new(catbox, self.cache.clone());
                self.playback.borrow_mut().downloader = Some(downloader);
                *self.account.borrow_mut() = Some(account);
                self.ui.set_busy(false);
                self.ui.set_page(Page::None);
                self.sync_now();
            }
            Update::Account(None) => self.ui.set_page(Page::Welcome),
            Update::LibraryChanged => self.reload(),
            Update::NeedsSync => self.sync_later(),
            Update::Status(text) => {
                // Work reports end without an ellipsis when done.
                self.ui.set_busy(text.ends_with('…'));
                self.show_status(&text, false);
            }
            Update::Failed(text) => {
                self.ui.set_busy(false);
                self.show_status(&text, true);
            }
        }
    }

    fn choose(&self, pick: impl FnOnce(rfd::FileDialog) -> Option<Vec<PathBuf>> + Send + 'static) {
        // The dialog blocks, so it gets a thread of its own.
        std::thread::spawn(move || {
            if let Some(paths) = pick(rfd::FileDialog::new()) {
                post(move |app| app.send(Job::Upload(paths)));
            }
        });
    }

    fn show_status(&self, text: &str, is_error: bool) {
        self.ui.set_status(text.into());
        self.ui.set_status_is_error(is_error);
    }

    fn show_pairing(&self) {
        let Some(account) = &*self.account.borrow() else {
            return;
        };
        let code = account.pair_code();
        if let Some(qr) = qr_image(&code) {
            self.ui.set_pair_qr(qr);
        }
        self.ui.set_pair_code(code.into());
        self.ui.set_page(Page::Pair);
    }

    // Playback

    /// Runs a playback command and shows the result.
    fn control(&self, command: impl FnOnce(&mut Playback, &dyn Fn(&FileName) -> Option<Track>)) {
        {
            let library = self.library.borrow();
            let find = |file: &FileName| library.track(file).ok().flatten();
            command(&mut self.playback.borrow_mut(), &find);
        }
        self.show_playback();
    }

    fn play_row(&self, row: usize) {
        let files = self.rows.borrow().clone();
        if row < files.len() {
            self.control(|p, find| {
                p.queue.replace(files, row);
                p.play_at(p.queue.position(), find);
            });
        }
    }

    fn play_next(&self, file: &str) {
        if let Ok(file) = file.parse() {
            self.control(|p, find| {
                p.queue.play_next(file);
                p.refresh_next(find);
            });
        }
    }

    fn seek(&self, fraction: f32) {
        let Some(track) = self.current_track() else {
            return;
        };
        let fraction = f64::from(fraction.clamp(0.0, 1.0));
        self.seek_to(Duration::from_secs_f64(
            track.duration_ms as f64 / 1000.0 * fraction,
        ));
    }

    fn seek_to(&self, position: Duration) {
        let Some(track) = self.current_track() else {
            return;
        };
        // Stop just short of the end: there is nothing to decode at it.
        let last = Duration::from_millis(track.duration_ms.saturating_sub(200));
        self.control(|p, _| p.seek(position.min(last)));
    }

    fn on_event(&self, event: Event) {
        let mut change = Change::None;
        self.control(|p, find| change = p.handle(event, find));
        if let Change::Error(message) = change {
            self.show_status(&message, true);
        }
    }

    fn on_media_key(&self, event: MediaControlEvent) {
        let playing = self.playback.borrow().is_playing();
        let position = self.playback.borrow().position();
        match event {
            MediaControlEvent::Play if playing => {}
            MediaControlEvent::Pause if !playing => {}
            MediaControlEvent::Play | MediaControlEvent::Pause | MediaControlEvent::Toggle => {
                self.control(|p, find| p.toggle(find));
            }
            MediaControlEvent::Next => self.control(|p, find| {
                p.next(find);
            }),
            MediaControlEvent::Previous => self.control(|p, find| p.previous(find)),
            MediaControlEvent::Stop => self.control(|p, _| p.stop()),
            MediaControlEvent::SetPosition(target) => self.seek_to(target.0),
            MediaControlEvent::SeekBy(direction, by) => self.seek_to(match direction {
                SeekDirection::Forward => position + by,
                SeekDirection::Backward => position.saturating_sub(by),
            }),
            MediaControlEvent::Quit => {
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
    }

    fn current_track(&self) -> Option<Track> {
        let file = self.playback.borrow().track()?.clone();
        self.library.borrow().track(&file).ok().flatten()
    }

    fn show_playback(&self) {
        self.show_now();
        let track = self.current_track();
        let playing = self.playback.borrow().is_playing();
        let position = self.playback.borrow().position();
        self.ui.set_playing(playing);
        if playing {
            self.progress.restart();
        } else {
            self.progress.stop();
        }
        let mut keys = self.media_keys.borrow_mut();
        let file = track.as_ref().map(|t| t.file.clone());
        if *self.cover_of.borrow() != file {
            keys.show_track(track.as_ref());
            self.load_cover(track.as_ref());
            let keep: Vec<_> = file.iter().cloned().collect();
            let cache = self.cache.clone();
            std::thread::spawn(move || cache.trim(CACHE_LIMIT, &keep));
            *self.cover_of.borrow_mut() = file;
        }
        keys.show_state(track.is_none(), playing, position);
    }

    /// The panel at the bottom.
    fn show_now(&self) {
        let track = self.current_track();
        let seconds = track.as_ref().map_or(0, |t| t.duration_ms / 1000);
        self.ui.set_now_seconds(seconds as i32);
        self.ui.set_now(track.map_or_else(TrackRow::default, |t| {
            let liked = self.library.borrow().is_liked(&t.file).unwrap_or(false);
            track_row(&t, liked)
        }));
        self.show_progress();
    }

    fn show_progress(&self) {
        let seconds = self.ui.get_now_seconds().max(1) as f32;
        let position = self.playback.borrow().position().as_secs_f32();
        self.ui.set_progress((position / seconds).min(1.0));
    }

    fn load_cover(&self, track: Option<&Track>) {
        self.ui.set_cover(Image::default());
        let downloader = self.playback.borrow().downloader.clone();
        let (Some(track), Some(downloader)) = (track.cloned(), downloader) else {
            return;
        };
        std::thread::spawn(move || {
            let picture = downloader
                .open(&track, Arc::default())
                .ok()
                .and_then(read_cover)
                .and_then(|data| image::load_from_memory(&data).ok());
            let Some(picture) = picture else { return };
            let small = picture.thumbnail(256, 256).to_rgba8();
            let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                small.as_raw(),
                small.width(),
                small.height(),
            );
            post(move |app| {
                // Another track may have started meanwhile.
                if app.cover_of.borrow().as_ref() == Some(&track.file) {
                    app.ui.set_cover(Image::from_rgba8(pixels));
                }
            });
        });
    }

    // Settings

    fn restore_settings(&self) {
        let library = self.library.borrow();
        let volume: f32 = library.setting("volume").ok().flatten().unwrap_or(1.0);
        let shuffle = library.setting("shuffle").ok().flatten().unwrap_or(false);
        let repeat: u8 = library.setting("repeat").ok().flatten().unwrap_or(0);
        self.ui.set_volume(volume);
        let mut playback = self.playback.borrow_mut();
        playback.set_volume(volume);
        playback.queue.set_shuffle(shuffle);
        playback.queue.repeat = [Repeat::Off, Repeat::All, Repeat::One][usize::from(repeat.min(2))];
        self.ui.set_shuffle(shuffle);
        self.ui.set_repeat(repeat.min(2).into());
    }

    fn show_modes(&self) {
        let playback = self.playback.borrow();
        let shuffle = playback.queue.shuffle();
        let repeat = playback.queue.repeat as u8;
        self.ui.set_shuffle(shuffle);
        self.ui.set_repeat(repeat.into());
        self.remember("shuffle", &shuffle);
        self.remember("repeat", &repeat);
    }

    fn remember(&self, name: &str, value: &impl serde::Serialize) {
        // A preference is not worth an error message.
        let _ = self.library.borrow().set_setting(name, value);
    }
}

fn playlist(library: &Library, id: &str) -> catbox_core::Result<Option<catbox_core::Playlist>> {
    Ok(library.playlists()?.into_iter().find(|p| p.id == id))
}

fn track_row(track: &Track, liked: bool) -> TrackRow {
    let seconds = track.duration_ms / 1000;
    TrackRow {
        file: track.file.as_str().into(),
        title: track.title.as_str().into(),
        artist: track.artist.as_deref().unwrap_or_default().into(),
        album: track.album.as_deref().unwrap_or_default().into(),
        duration: format!("{}:{:02}", seconds / 60, seconds % 60).into(),
        liked,
    }
}

/// One pixel per module, with the quiet border scanners need.
fn qr_image(text: &str) -> Option<Image> {
    const BORDER: usize = 4;
    let code = qrcode::QrCode::new(text).ok()?;
    let width = code.width();
    let full = width + BORDER * 2;
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(full as u32, full as u32);
    pixels
        .make_mut_slice()
        .fill(Rgba8Pixel::new(255, 255, 255, 255));
    for (i, color) in code.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            let (x, y) = (i % width + BORDER, i / width + BORDER);
            pixels.make_mut_slice()[y * full + x] = Rgba8Pixel::new(0, 0, 0, 255);
        }
    }
    Some(Image::from_rgba8(pixels))
}
