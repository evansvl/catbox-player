//! Connects the interface to the library, the worker and playback. Lives on the
//! interface thread.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::Result;
use catbox_audio::{BANDS, Event};
use catbox_core::cache::Cache;
use catbox_core::lyrics::{self, Finder, Found};
use catbox_core::media::read_embedded;
use catbox_core::{Account, Downloader, Endpoints, FileName, Library, Loudness, Track};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, LogicalSize, ModelRc, Rgba8Pixel,
    SharedPixelBuffer, Timer, VecModel,
};
use souvlaki::{MediaControlEvent, SeekDirection};

use crate::leveling::{Gains, Measurer, Mode};
use crate::looks::{self, Look, Looks};
use crate::media_keys::MediaKeys;
use crate::playback::{Change, Playback};
use crate::queue::{Queue, Repeat};
use crate::style::{self, Accent, Action, AlbumTitles, Shortcut, Style, Wallpaper};
use crate::worker::{self, Job, Update};
use crate::{AppWindow, FoundRow, LyricLine, Page, PlaylistRow, TrackRow, View};

pub const CACHE_LIMIT: u64 = 5 * 1024 * 1024 * 1024;
/// Quiet time after an edit before it is sent, so that a series goes at once.
const SYNC_DELAY: Duration = Duration::from_secs(5);
const SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// Lyrics are lit slightly early, as the eye needs a moment to find them.
const LYRICS_LEAD: Duration = Duration::from_millis(200);
/// How often the file with the look is checked for changes made elsewhere.
const LOOK_INTERVAL: Duration = Duration::from_secs(1);
const LOOK_SAVE_DELAY: Duration = Duration::from_millis(400);
const SEEK_STEP: Duration = Duration::from_secs(5);

/// Gains in dB from low to high. The last entry is for anything else.
const PRESETS: [(&str, [f32; BANDS]); 9] = [
    ("Flat", [0.0; BANDS]),
    ("Bass", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    (
        "Less bass",
        [-6.0, -5.0, -4.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 5.0, 6.0]),
    (
        "Voice",
        [-3.0, -2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0],
    ),
    ("Rock", [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 1.0, 2.0, 3.0, 4.0]),
    (
        "Electronic",
        [5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 1.0, 4.0, 5.0],
    ),
    (
        "Quiet listening",
        [6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 4.0],
    ),
    ("Custom", [f32::NAN; BANDS]),
];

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
    /// Files behind the rows on screen; album titles have none.
    rows: RefCell<Vec<Option<FileName>>>,
    /// Queue positions behind the rows, while the queue is on screen.
    positions: RefCell<Vec<usize>>,
    /// Picture for the system panel, which only takes files.
    cover_file: PathBuf,
    /// The track whose cover is shown or being loaded.
    cover_of: RefCell<Option<FileName>>,
    /// Lyrics found inside the current file.
    embedded_lyrics: RefCell<Option<String>>,
    /// Start of each line on screen, if they are known.
    lyric_times: RefCell<Vec<Duration>>,
    /// The track lyrics are being searched for, and what was found.
    lyrics_for: RefCell<Option<Track>>,
    found: RefCell<Vec<Found>>,
    looks: Looks,
    /// Looks behind the list in the editor.
    look_list: RefCell<Vec<Look>>,
    style: RefCell<Style>,
    /// The current cover, for looks that take their colors from it.
    picture: RefCell<Option<Arc<image::RgbaImage>>>,
    /// What the wallpaper on screen was made of.
    wallpaper_of: RefCell<Option<(Wallpaper, f32, Option<FileName>)>>,
    /// Gains of the equalizer, as shown.
    bands: Rc<VecModel<f32>>,
    measurer: Measurer,
    /// Tracks handed to it in this run; each is tried once.
    measuring: RefCell<HashSet<FileName>>,
    leveling: Cell<(Mode, f32)>,
    look_save: Timer,
    look_check: Timer,
    sync_soon: Timer,
    sync_regularly: Timer,
    progress: Timer,
}

pub fn run(dir: &Path, endpoints: Endpoints) -> Result<()> {
    let ui = AppWindow::new()?;
    let cache = Arc::new(Cache::open(dir.join("tracks"))?);
    let jobs = worker::start(dir, endpoints, cache.clone(), |update| {
        post(move |app| app.on_update(update))
    })?;
    let app = Rc::new(App {
        library: RefCell::new(Library::open(&dir.join("library.db"))?),
        playback: RefCell::new(Playback::new(|event| post(move |app| app.on_event(event)))),
        media_keys: RefCell::default(),
        jobs,
        cache,
        account: RefCell::default(),
        rows: RefCell::default(),
        positions: RefCell::default(),
        cover_file: std::path::absolute(dir)?.join("cover.png"),
        cover_of: RefCell::default(),
        embedded_lyrics: RefCell::default(),
        lyric_times: RefCell::default(),
        lyrics_for: RefCell::default(),
        found: RefCell::default(),
        looks: Looks::new(dir),
        look_list: RefCell::default(),
        style: RefCell::default(),
        picture: RefCell::default(),
        wallpaper_of: RefCell::default(),
        bands: Rc::new(VecModel::from(vec![0.0; BANDS])),
        measurer: Measurer::start(|file, loudness| {
            post(move |app| app.on_measured(&file, &loudness));
        }),
        measuring: RefCell::default(),
        leveling: Cell::default(),
        look_save: Timer::default(),
        look_check: Timer::default(),
        sync_soon: Timer::default(),
        sync_regularly: Timer::default(),
        progress: Timer::default(),
        ui,
    });
    app.connect();
    app.show_look(app.looks.current());
    app.restore_settings();
    app.reload();
    APP.set(Some(app.clone()));
    app.send(Job::LoadAccount);
    app.ui.show()?;
    // The native window appears once the loop runs.
    Timer::single_shot(Duration::ZERO, || {
        post(|app| looks::shape_window(&app.style.borrow(), &app.ui));
    });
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
        on!(on_play_next, |app, file| app.enqueue(&file, true));
        on!(on_add_to_queue, |app, file| app.enqueue(&file, false));
        on!(on_take_out_of_queue, |app, row| {
            let position = app.positions.borrow().get(row as usize).copied();
            if let Some(position) = position {
                app.control(|p, find| {
                    p.queue.remove(position);
                    p.refresh_next(find);
                });
            }
        });
        on!(on_window_button, |app, button| match button {
            0 => app.act(Action::Minimize),
            1 => app.act(Action::Maximize),
            _ => app.act(Action::Close),
        });
        on!(on_toggle_panel, |app| {
            let shown = !app.ui.get_show_panel();
            app.ui.set_show_panel(shown);
            app.remember("panel", &shown);
        });
        let weak = Rc::downgrade(self);
        self.ui.on_key(move |text, ctrl, shift, alt| {
            let app = weak.upgrade();
            app.is_some_and(|app| app.on_key(&text, ctrl, shift, alt))
        });
        self.ui.set_bands(ModelRc::from(self.bands.clone()));
        let names = PRESETS.iter().map(|(name, _)| (*name).into());
        self.ui
            .set_presets(ModelRc::new(names.collect::<VecModel<_>>()));
        on!(on_set_leveling, |app, mode| {
            app.set_leveling(mode, app.ui.get_preamp())
        });
        on!(on_set_preamp, |app, preamp| {
            app.set_leveling(app.ui.get_leveling(), preamp)
        });
        on!(on_set_equalizer, |app, on| {
            app.set_equalizer(on, app.band_gains())
        });
        on!(on_set_band, |app, band, gain| {
            let mut gains = app.band_gains();
            if let Some(band) = gains.get_mut(band as usize) {
                *band = gain;
            }
            app.set_equalizer(true, gains);
        });
        on!(on_choose_preset, |app, preset| {
            match PRESETS.get(preset as usize) {
                Some((_, gains)) if !gains[0].is_nan() => app.set_equalizer(true, *gains),
                _ => app.set_equalizer(true, app.band_gains()),
            }
        });
        on!(on_customize, |app| app.act(Action::Customize));
        on!(on_look_edited, |app, text| {
            app.apply_look(&text);
            app.save_look_later();
        });
        on!(on_choose_look, |app, row| {
            let text = app
                .look_list
                .borrow()
                .get(row as usize)
                .map(|l| l.text.clone());
            if let Some(text) = text {
                app.replace_look(&text);
            }
        });
        on!(on_import_look, |_app| {
            std::thread::spawn(|| {
                let dialog = rfd::FileDialog::new().add_filter("Look", &["conf", "txt"]);
                if let Some(path) = dialog.pick_file() {
                    post(move |app| match app.looks.import(&path) {
                        Ok(text) => app.replace_look(&text),
                        Err(error) => app.show_status(&error.to_string(), true),
                    });
                }
            });
        });
        on!(on_save_look, |app| {
            let dir = app.looks.dir.clone();
            let text = app.ui.get_look_text();
            std::thread::spawn(move || {
                let _ = std::fs::create_dir_all(&dir);
                let dialog = rfd::FileDialog::new()
                    .add_filter("Look", &["conf"])
                    .set_directory(&dir)
                    .set_file_name("My look.conf");
                if let Some(path) = dialog.save_file() {
                    let result = std::fs::write(path, text.as_str());
                    post(move |app| match result {
                        Ok(()) => app.list_looks(),
                        Err(error) => app.show_status(&error.to_string(), true),
                    });
                }
            });
        });
        on!(on_toggle_auto_lyrics, |app| {
            let automatic = !app.ui.get_auto_lyrics();
            app.ui.set_auto_lyrics(automatic);
            app.remember("auto_lyrics", &automatic);
            if automatic {
                app.find_missing_lyrics();
            }
        });
        on!(on_find_lyrics, |app, file| app.open_lyrics_search(&file));
        on!(on_search_lyrics, |app, query| app.search_lyrics(&query));
        on!(on_choose_lyrics, |app, row| {
            let text = app.found.borrow().get(row as usize).map(|f| f.text.clone());
            app.save_lyrics(text.as_deref());
        });
        on!(on_remove_lyrics, |app| app.save_lyrics(None));
        on!(on_seek_to_line, |app, line| {
            let time = app.lyric_times.borrow().get(line as usize).copied();
            if let Some(time) = time {
                app.seek_to(time);
            }
        });
        on!(on_sort_by, |app, column| {
            let (current, descending) = (app.ui.get_sort(), app.ui.get_sort_descending());
            // The same choice again turns the order around.
            let descending = column != 0 && column == current && !descending;
            app.ui.set_sort(column);
            app.ui.set_sort_descending(descending);
            app.remember("sort", &(column, descending));
            app.reload();
        });
        on!(on_edit_track, |app, file, title, artist, album| {
            app.edit_track(&file, &title, &artist, &album)
        });
        on!(on_rename_playlist, |app, id, name| app.edit(|library| {
            if let Some(mut playlist) = playlist(library, &id)? {
                playlist.name = name.trim().to_owned();
                library.save_playlist(&playlist)?;
            }
            Ok(())
        }));
        on!(on_toggle, |app| app.control(|p, find| p.toggle(find)));
        on!(on_next, |app| app.control(|p, find| {
            p.next(find);
        }));
        on!(on_previous, |app| app.control(|p, find| p.previous(find)));
        on!(on_seek, |app, value| app.seek(value));
        on!(on_set_volume, |app, value| app.set_volume(value));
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
            if let Some(mut playlist) = playlist(library, &id)?
                && !playlist.tracks.contains(&file)
            {
                playlist.tracks.push(file);
                library.save_playlist(&playlist)?;
            }
            Ok(())
        }));
        on!(on_take_out_of_playlist, |app, row| {
            let file = app.rows.borrow().get(row as usize).cloned().flatten();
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
            if app.is_current(&file) {
                app.control(|p, find| {
                    if p.is_playing() {
                        p.next(find);
                    } else {
                        p.stop();
                    }
                });
            }
            app.edit(|library| library.remove_track(&file.parse()?));
            app.control(|p, find| p.refresh_next(find));
        });
        on!(on_add_files, |app| app.choose(|dialog| dialog
            .add_filter(
                "Music",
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
        self.ui.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                app.save_session();
            }
            CloseRequestResponse::HideWindow
        });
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
        let weak = Rc::downgrade(self);
        self.look_check
            .start(slint::TimerMode::Repeated, LOOK_INTERVAL, move || {
                if let Some(app) = weak.upgrade() {
                    app.check_look();
                }
            });
    }

    // Sound

    fn band_gains(&self) -> [f32; BANDS] {
        use slint::Model;
        std::array::from_fn(|i| self.bands.row_data(i).unwrap_or_default())
    }

    fn set_equalizer(&self, on: bool, gains: [f32; BANDS]) {
        use slint::Model;
        for (i, gain) in gains.into_iter().enumerate() {
            self.bands.set_row_data(i, gain);
        }
        let preset = PRESETS.iter().position(|(_, preset)| *preset == gains);
        self.ui
            .set_preset(preset.unwrap_or(PRESETS.len() - 1) as i32);
        self.ui.set_equalizer(on);
        let heard = if on { gains } else { [0.0; BANDS] };
        self.playback.borrow().set_equalizer(&heard);
        self.remember("equalizer", &(on, gains));
    }

    fn set_leveling(&self, mode: i32, preamp: f32) {
        self.ui.set_leveling(mode);
        self.ui.set_preamp(preamp);
        self.leveling.set((Mode::from_number(mode), preamp));
        self.remember("leveling", &(mode, preamp));
        self.update_gains();
        self.measure_missing();
    }

    fn update_gains(&self) {
        let (mode, preamp) = self.leveling.get();
        let library = self.library.borrow();
        let gains = if mode == Mode::Off {
            Gains::default()
        } else if let (Ok(tracks), Ok(known)) = (library.tracks(), library.loudness()) {
            Gains::new(mode, preamp, &tracks, &known)
        } else {
            return;
        };
        self.playback.borrow_mut().set_gains(gains);
    }

    /// Has tracks measured that nothing is known about: first the current and
    /// the next one, then those that are on disk.
    fn measure_missing(&self) {
        let downloader = self.playback.borrow().downloader.clone();
        let (Some(downloader), true) = (downloader, self.leveling.get().0 != Mode::Off) else {
            return;
        };
        let library = self.library.borrow();
        let (Ok(tracks), Ok(known)) = (library.tracks(), library.loudness()) else {
            return;
        };
        let soon: Vec<FileName> = {
            let playback = self.playback.borrow();
            let next = playback.next_track().into_iter();
            next.chain(playback.track()).cloned().collect()
        };
        let mut measuring = self.measuring.borrow_mut();
        let missing = tracks.into_iter().filter(|t| !known.contains_key(&t.file));
        let (first, rest): (Vec<_>, Vec<_>) = missing.partition(|t| soon.contains(&t.file));
        for track in rest {
            if self.cache.get(&track.file).is_some() && measuring.insert(track.file.clone()) {
                self.measurer.later(track, downloader.clone());
            }
        }
        for track in first {
            if measuring.insert(track.file.clone()) {
                self.measurer.soon(track, downloader.clone());
            }
        }
    }

    fn on_measured(self: &Rc<Self>, file: &FileName, loudness: &Loudness) {
        // Fails if the track was removed meanwhile.
        let saved = self.library.borrow_mut().set_loudness(file, loudness);
        if saved.is_ok() {
            self.update_gains();
            self.sync_later();
        }
    }

    // Look and keys

    /// Shows a look, and its text in the editor.
    fn show_look(&self, text: String) {
        self.apply_look(&text);
        self.ui.set_look_text(text.into());
    }

    fn apply_look(&self, text: &str) {
        let (style, mut problems) = Style::parse(text);
        let more = problems.len().saturating_sub(3);
        problems.truncate(3);
        if more > 0 {
            problems.push(format!("And {more} more"));
        }
        self.ui.set_look_problems(problems.join("\n").into());
        looks::apply(&style, &self.ui);
        let regroup = (self.style.borrow().album_titles == AlbumTitles::None)
            != (style.album_titles == AlbumTitles::None);
        *self.style.borrow_mut() = style;
        self.color_from_cover();
        if regroup {
            self.reload();
        }
    }

    /// The parts of a look that may depend on the cover.
    fn color_from_cover(&self) {
        let style = self.style.borrow();
        let picture = self.picture.borrow().clone();
        let accent = match style.accent {
            Accent::Fixed(accent) => accent,
            Accent::Cover(usual) => picture
                .as_ref()
                .and_then(|p| looks::vivid_color(p, style.is_light()))
                .unwrap_or(usual),
        };
        self.ui.set_accent(looks::color(accent));

        let cover_of = match style.wallpaper {
            Wallpaper::Cover if picture.is_some() => self.cover_of.borrow().clone(),
            _ => None,
        };
        let source = (style.wallpaper.clone(), style.wallpaper_blur, cover_of);
        if self.wallpaper_of.borrow().as_ref() == Some(&source) {
            return;
        }
        *self.wallpaper_of.borrow_mut() = Some(source.clone());
        let file = match &style.wallpaper {
            Wallpaper::None => None,
            Wallpaper::Cover => None,
            Wallpaper::File(name) => Some(self.looks.dir.join(name)),
        };
        let picture = picture.filter(|_| style.wallpaper == Wallpaper::Cover);
        let blur = style.wallpaper_blur;
        std::thread::spawn(move || {
            let picture = match file {
                Some(file) => image::open(file).ok().map(|p| Arc::new(p.to_rgba8())),
                None => picture,
            };
            let pixels = picture.map(|p| looks::wallpaper(&p, blur));
            post(move |app| {
                // The look or the track may have changed meanwhile.
                if app.wallpaper_of.borrow().as_ref() == Some(&source) {
                    let image = pixels.map(Image::from_rgba8);
                    app.ui.set_wallpaper(image.unwrap_or_default());
                }
            });
        });
    }

    /// Puts another look in place of the current one.
    fn replace_look(self: &Rc<Self>, text: &str) {
        let old = self.ui.get_look_text();
        if let Err(error) = self.looks.keep(&old, !style::has_keys(text)) {
            // Better no change than a lost look.
            self.show_status(&format!("Cannot keep the current look: {error}"), true);
            return;
        }
        self.show_look(style::keep_keys(&old, text));
        self.list_looks();
        self.save_look();
    }

    fn list_looks(&self) {
        let list = self.looks.list();
        let rows: Vec<_> = list.iter().map(looks::row).collect();
        self.ui.set_looks(ModelRc::new(VecModel::from(rows)));
        *self.look_list.borrow_mut() = list;
    }

    fn save_look_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.look_save
            .start(slint::TimerMode::SingleShot, LOOK_SAVE_DELAY, move || {
                if let Some(app) = weak.upgrade() {
                    app.save_look();
                }
            });
    }

    fn save_look(&self) {
        self.look_save.stop();
        if let Err(error) = self.looks.save_current(&self.ui.get_look_text()) {
            self.show_status(&format!("Cannot save the look: {error}"), true);
        }
    }

    /// Takes over changes made to the file in another editor.
    fn check_look(&self) {
        if !self.look_save.running() {
            let text = self.looks.current();
            if text != self.ui.get_look_text().as_str() {
                self.show_look(text);
            }
        }
    }

    fn on_key(self: &Rc<Self>, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let Some(key) = key_name(text) else {
            return false;
        };
        let shortcut = Shortcut {
            ctrl,
            shift,
            alt,
            key,
        };
        let action = self.style.borrow().keys.get(&shortcut).copied();
        if let Some(action) = action {
            self.act(action);
        }
        action.is_some()
    }

    fn act(self: &Rc<Self>, action: Action) {
        let ui = &self.ui;
        let window = ui.window();
        let position = self.playback.borrow().position();
        match action {
            Action::PlayPause => ui.invoke_toggle(),
            Action::Next => ui.invoke_next(),
            Action::Previous => ui.invoke_previous(),
            Action::SeekForward => self.seek_to(position + SEEK_STEP),
            Action::SeekBack => self.seek_to(position.saturating_sub(SEEK_STEP)),
            Action::VolumeUp => self.set_volume(ui.get_volume() + 0.05),
            Action::VolumeDown => self.set_volume(ui.get_volume() - 0.05),
            Action::Shuffle => ui.invoke_toggle_shuffle(),
            Action::Repeat => ui.invoke_cycle_repeat(),
            Action::Like => {
                if let Some(track) = self.current_track() {
                    ui.invoke_like(track.file.as_str().into());
                }
            }
            Action::Search => ui.invoke_toggle_search(),
            Action::Lyrics => ui.invoke_toggle_panel(),
            Action::Customize => {
                self.list_looks();
                ui.invoke_toggle_customizing();
            }
            Action::Sound => ui.set_page(Page::Sound),
            Action::Sync => self.sync_now(),
            Action::AllMusic => ui.invoke_show(View::All, "".into()),
            Action::Liked => ui.invoke_show(View::Liked, "".into()),
            Action::Queue => ui.invoke_show(View::Queue, "".into()),
            Action::Maximize => window.set_maximized(!window.is_maximized()),
            Action::Minimize => window.set_minimized(true),
            Action::Close => {
                self.save_session();
                let _ = ui.hide();
            }
        }
    }

    fn set_volume(&self, value: f32) {
        let value = value.clamp(0.0, 1.0);
        self.ui.set_volume(value);
        self.playback.borrow().set_volume(value);
        self.remember("volume", &value);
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

        let query = self.ui.get_query();
        self.positions.borrow_mut().clear();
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
            View::Queue => {
                let by_file: std::collections::HashMap<_, _> =
                    all.iter().map(|t| (&t.file, t)).collect();
                let playback = self.playback.borrow();
                let queue = &playback.queue;
                let (positions, tracks) = (queue.position()..queue.len())
                    .filter_map(|p| Some((p, *by_file.get(queue.at(p)?)?)))
                    .filter(|(_, t)| t.matches(&query))
                    .map(|(p, t)| (p, t.clone()))
                    .unzip();
                *self.positions.borrow_mut() = positions;
                tracks
            }
        };
        if self.ui.get_view() != View::Queue {
            shown.retain(|t| t.matches(&query));
            sort(
                &mut shown,
                self.ui.get_sort(),
                self.ui.get_sort_descending(),
            );
        }

        let minutes = shown.iter().map(|t| t.duration_ms).sum::<u64>() / 60_000;
        self.ui.set_summary(
            format!(
                "Tracks: {}, {} h {} min",
                shown.len(),
                minutes / 60,
                minutes % 60
            )
            .into(),
        );
        let grouped = matches!(self.ui.get_view(), View::All | View::Liked)
            && self.ui.get_sort() == 0
            && self.style.borrow().album_titles != AlbumTitles::None
            && worth_grouping(&shown);
        let mut rows = Vec::with_capacity(shown.len());
        let mut files = Vec::with_capacity(shown.len());
        let mut previous = None;
        for track in &shown {
            if grouped && previous.is_none_or(|p| !same_album(p, track)) {
                rows.push(heading(track));
                files.push(None);
            }
            rows.push(track_row(track, liked.contains(&track.file)));
            files.push(Some(track.file.clone()));
            previous = Some(track);
        }
        self.ui.set_grouped(grouped);
        *self.rows.borrow_mut() = files;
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
                self.restore_session();
                self.measure_missing();
                self.sync_now();
            }
            Update::Account(None) => self.ui.set_page(Page::Welcome),
            Update::LibraryChanged => {
                self.reload();
                self.show_lyrics();
                self.update_gains();
                self.measure_missing();
            }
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
        if self.ui.get_view() == View::Queue {
            self.reload();
        }
    }

    fn is_current(&self, file: &str) -> bool {
        self.playback.borrow().track().map(FileName::as_str) == Some(file)
    }

    fn edit_track(self: &Rc<Self>, file: &str, title: &str, artist: &str, album: &str) {
        let given = |text: &str| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        self.edit(|library| {
            if let Some(mut track) = library.track(&file.parse()?)? {
                track.title = given(title).unwrap_or(track.title);
                track.artist = given(artist);
                track.album = given(album);
                library.update_track(&track)?;
            }
            Ok(())
        });
        if self.is_current(file) {
            // The system panel shows the old text otherwise.
            self.cover_of.borrow_mut().take();
            self.show_playback();
        }
    }

    fn play_row(&self, row: usize) {
        if self.ui.get_view() == View::Queue {
            let position = self.positions.borrow().get(row).copied();
            if let Some(position) = position {
                self.control(|p, find| {
                    p.play_at(position, find);
                });
            }
            return;
        }
        let (files, start) = {
            let rows = self.rows.borrow();
            if !matches!(rows.get(row), Some(Some(_))) {
                return;
            }
            let start = rows[..row].iter().flatten().count();
            (rows.iter().flatten().cloned().collect::<Vec<_>>(), start)
        };
        self.control(|p, find| {
            p.queue.replace(files, start);
            p.play_at(p.queue.position(), find);
        });
    }

    fn enqueue(&self, file: &str, next: bool) {
        if let Ok(file) = file.parse() {
            self.control(|p, find| {
                if next {
                    p.queue.play_next(file);
                } else {
                    p.queue.append(file);
                }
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
                self.save_session();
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
            keys.show_track(track.as_ref(), None);
            self.load_cover(track.as_ref());
            let keep: Vec<_> = file.iter().cloned().collect();
            let cache = self.cache.clone();
            std::thread::spawn(move || cache.trim(CACHE_LIMIT, &keep));
            *self.cover_of.borrow_mut() = file;
            self.show_lyrics();
            self.save_queue();
            self.measure_missing();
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
        let now = self.playback.borrow().position() + LYRICS_LEAD;
        let sung = self.lyric_times.borrow().partition_point(|t| *t <= now);
        self.ui.set_lyrics_line(sung as i32 - 1);
    }

    // Lyrics

    /// Lyrics added to the library come before those in the file: they were
    /// chosen by hand.
    fn show_lyrics(&self) {
        let file = self.cover_of.borrow().clone();
        let added = file.and_then(|f| self.library.borrow().lyrics(&f).ok().flatten());
        let text = added.or_else(|| self.embedded_lyrics.borrow().clone());
        let lines = lyrics::parse(text.as_deref().unwrap_or_default());
        let times: Vec<Duration> = lines.iter().filter_map(|l| l.time).collect();
        self.ui.set_lyrics_synced(!times.is_empty());
        *self.lyric_times.borrow_mut() = times;
        let lines: Vec<_> = lines
            .into_iter()
            .map(|l| LyricLine {
                text: l.text.into(),
            })
            .collect();
        if !lines.is_empty() {
            self.ui.set_lyrics_status(Default::default());
        }
        self.ui.set_lyrics(ModelRc::new(VecModel::from(lines)));
        self.show_progress();
    }

    /// Looks for lyrics of the current track if it has none and that is wanted.
    fn find_missing_lyrics(&self) {
        use slint::Model;
        let Some(track) = self.current_track() else {
            return;
        };
        if !self.ui.get_auto_lyrics() || self.ui.get_lyrics().row_count() > 0 {
            return;
        }
        self.ui.set_lyrics_status("Looking for lyrics…".into());
        std::thread::spawn(move || {
            let found = Finder::new().and_then(|finder| finder.find(&track));
            post(move |app| {
                let status = match found {
                    Ok(Some(found)) => {
                        app.edit(|library| library.set_lyrics(&track.file, Some(&found.text)));
                        String::new()
                    }
                    Ok(None) => "No lyrics found for this recording".into(),
                    Err(error) => error.to_string(),
                };
                if app.is_current(track.file.as_str()) {
                    app.ui.set_lyrics_status(status.into());
                    app.show_lyrics();
                }
            });
        });
    }

    fn open_lyrics_search(&self, file: &str) {
        let track = file
            .parse()
            .ok()
            .and_then(|file| self.library.borrow().track(&file).ok().flatten());
        let Some(track) = track else { return };
        let artist = track.artist.as_deref().unwrap_or_default();
        let query = format!("{} {artist}", track.title).trim().to_owned();
        let added = self.library.borrow().lyrics(&track.file);
        self.ui.set_can_remove_lyrics(matches!(added, Ok(Some(_))));
        self.ui.set_lyrics_query(query.as_str().into());
        self.ui.set_page(Page::Lyrics);
        *self.lyrics_for.borrow_mut() = Some(track);
        self.search_lyrics(&query);
    }

    fn search_lyrics(&self, query: &str) {
        let query = query.trim().to_owned();
        self.show_found(Vec::new(), "");
        if query.is_empty() {
            return;
        }
        self.show_found(Vec::new(), "Searching…");
        std::thread::spawn(move || {
            let result = Finder::new().and_then(|finder| finder.search(&query));
            post(move |app| {
                // The text may have been changed and searched for again.
                if app.ui.get_lyrics_query().trim() != query {
                    return;
                }
                match result {
                    Ok(found) if found.is_empty() => app.show_found(found, "Nothing found"),
                    Ok(found) => app.show_found(found, ""),
                    Err(error) => app.show_found(Vec::new(), &error.to_string()),
                }
            });
        });
    }

    /// Lists search results, those of the same length and with times first.
    fn show_found(&self, mut found: Vec<Found>, status: &str) {
        let length = self.lyrics_for.borrow().as_ref().map(|t| t.duration_ms);
        let length = length.unwrap_or_default() as f64 / 1000.0;
        found.sort_by_key(|f| ((f.seconds - length).abs() > 3.0, !f.synced));
        let rows: Vec<_> = found
            .iter()
            .map(|f| {
                let seconds = f.seconds as u64;
                FoundRow {
                    title: f.title.as_str().into(),
                    details: match f.album.as_str() {
                        "" => f.artist.as_str().into(),
                        album => format!("{} · {album}", f.artist).into(),
                    },
                    duration: format!("{}:{:02}", seconds / 60, seconds % 60).into(),
                    synced: f.synced,
                }
            })
            .collect();
        self.ui.set_found(ModelRc::new(VecModel::from(rows)));
        self.ui.set_found_status(status.into());
        *self.found.borrow_mut() = found;
    }

    /// Stores or removes the lyrics of the track that was searched for.
    fn save_lyrics(self: &Rc<Self>, text: Option<&str>) {
        let file = self.lyrics_for.borrow().as_ref().map(|t| t.file.clone());
        if let Some(file) = file {
            self.edit(|library| library.set_lyrics(&file, text));
            self.ui.set_page(Page::None);
            self.show_lyrics();
        }
    }

    fn load_cover(&self, track: Option<&Track>) {
        self.ui.set_cover(Image::default());
        self.embedded_lyrics.borrow_mut().take();
        self.ui.set_lyrics_status(Default::default());
        let downloader = self.playback.borrow().downloader.clone();
        let (Some(track), Some(downloader)) = (track.cloned(), downloader) else {
            return;
        };
        let cover_file = self.cover_file.clone();
        std::thread::spawn(move || {
            let embedded = downloader
                .open(&track, Arc::default())
                .ok()
                .and_then(read_embedded)
                .unwrap_or_default();
            let file = track.file.clone();
            post(move |app| {
                if app.cover_of.borrow().as_ref() == Some(&file) {
                    app.ui.set_lyrics_status("No lyrics in this file".into());
                    *app.embedded_lyrics.borrow_mut() = embedded.lyrics;
                    app.show_lyrics();
                    app.find_missing_lyrics();
                }
            });
            let picture = embedded
                .cover
                .and_then(|data| image::load_from_memory(&data).ok());
            let Some(picture) = picture else {
                post(move |app| app.show_picture(&track.file, None));
                return;
            };
            let small = picture.thumbnail(512, 512).to_rgba8();
            let saved = small.save(&cover_file).is_ok();
            let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                small.as_raw(),
                small.width(),
                small.height(),
            );
            post(move |app| {
                // Another track may have started meanwhile.
                if app.cover_of.borrow().as_ref() == Some(&track.file) {
                    app.ui.set_cover(Image::from_rgba8(pixels));
                    app.show_picture(&track.file, Some(small));
                    if saved {
                        let url = format!("file://{}", cover_file.display());
                        let track = app.current_track();
                        let mut keys = app.media_keys.borrow_mut();
                        keys.show_track(track.as_ref(), Some(&url));
                    }
                }
            });
        });
    }

    /// Colors taken from the previous cover stay until the next one is known,
    /// so that they change once.
    fn show_picture(&self, file: &FileName, picture: Option<image::RgbaImage>) {
        if self.cover_of.borrow().as_ref() == Some(file) {
            *self.picture.borrow_mut() = picture.map(Arc::new);
            self.color_from_cover();
        }
    }

    // Settings

    fn restore_settings(&self) {
        let library = self.library.borrow();
        if let Ok(Some((width, height, maximized))) = library.setting("window") {
            let window = self.ui.window();
            window.set_size(LogicalSize::new(width, height));
            window.set_maximized(maximized);
        }
        let shown = library.setting("panel").ok().flatten().unwrap_or(true);
        self.ui.set_show_panel(shown);
        let automatic = library.setting("auto_lyrics").ok().flatten();
        self.ui.set_auto_lyrics(automatic.unwrap_or(false));
        if let Ok(Some((column, descending))) = library.setting("sort") {
            self.ui.set_sort(column);
            self.ui.set_sort_descending(descending);
        }
        let volume: f32 = library.setting("volume").ok().flatten().unwrap_or(1.0);
        let shuffle = library.setting("shuffle").ok().flatten().unwrap_or(false);
        let repeat: u8 = library.setting("repeat").ok().flatten().unwrap_or(0);
        self.ui.set_volume(volume);
        let equalizer = library.setting("equalizer").ok().flatten();
        let leveling = library.setting("leveling").ok().flatten();
        drop(library);
        if let Some((on, gains)) = equalizer {
            self.set_equalizer(on, gains);
        }
        let (mode, preamp) = leveling.unwrap_or_default();
        self.set_leveling(mode, preamp);
        let mut playback = self.playback.borrow_mut();
        playback.set_volume(volume);
        playback.queue.set_shuffle(shuffle);
        playback.queue.repeat = [Repeat::Off, Repeat::All, Repeat::One][usize::from(repeat.min(2))];
        self.ui.set_shuffle(shuffle);
        self.ui.set_repeat(repeat.min(2).into());
    }

    /// Shows what was playing when the player was closed, paused.
    fn restore_session(&self) {
        if !self.playback.borrow().queue.is_empty() {
            return;
        }
        let saved = self.library.borrow().setting::<(Queue, Duration)>("queue");
        if let Ok(Some((queue, position))) = saved {
            self.control(|p, _| p.restore(queue, position));
            if !self.playback.borrow().queue.is_empty() {
                self.show_modes();
            }
        }
    }

    fn save_queue(&self) {
        let playback = self.playback.borrow();
        if !playback.queue.is_empty() {
            self.remember("queue", &(&playback.queue, playback.position()));
        }
    }

    fn save_session(&self) {
        if self.look_save.running() {
            self.save_look();
        }
        self.save_queue();
        let window = self.ui.window();
        let maximized = window.is_maximized();
        let size = window.size().to_logical(window.scale_factor());
        let previous = self.library.borrow().setting::<(f32, f32, bool)>("window");
        // A maximized window remembers the size it had before.
        let (width, height) = match previous {
            Ok(Some((width, height, _))) if maximized => (width, height),
            _ if maximized => (1080.0, 680.0),
            _ => (size.width, size.height),
        };
        self.remember("window", &(width, height, maximized));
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

/// What a key is called in the settings, given the text it types.
fn key_name(text: &str) -> Option<String> {
    use slint::platform::Key;
    const NAMES: [(Key, &str); 24] = [
        (Key::LeftArrow, "left"),
        (Key::RightArrow, "right"),
        (Key::UpArrow, "up"),
        (Key::DownArrow, "down"),
        (Key::Tab, "tab"),
        (Key::Backspace, "backspace"),
        (Key::Delete, "delete"),
        (Key::Insert, "insert"),
        (Key::Home, "home"),
        (Key::End, "end"),
        (Key::PageUp, "pageup"),
        (Key::PageDown, "pagedown"),
        (Key::F1, "f1"),
        (Key::F2, "f2"),
        (Key::F3, "f3"),
        (Key::F4, "f4"),
        (Key::F5, "f5"),
        (Key::F6, "f6"),
        (Key::F7, "f7"),
        (Key::F8, "f8"),
        (Key::F9, "f9"),
        (Key::F10, "f10"),
        (Key::F11, "f11"),
        (Key::F12, "f12"),
    ];
    let typed = text.chars().next()?;
    if let Some((_, name)) = NAMES.into_iter().find(|(key, _)| char::from(*key) == typed) {
        return Some(name.to_owned());
    }
    match style::latin(typed.to_lowercase().next()?) {
        ' ' => Some("space".to_owned()),
        ',' => Some("comma".to_owned()),
        key if key.is_control() => None,
        key => Some(key.to_string()),
    }
}

fn playlist(library: &Library, id: &str) -> catbox_core::Result<Option<catbox_core::Playlist>> {
    Ok(library.playlists()?.into_iter().find(|p| p.id == id))
}

/// Sorts by a column as numbered in the interface; 0 leaves the usual order,
/// which also decides between equals.
fn sort(tracks: &mut [Track], column: i32, descending: bool) {
    let lower = |text: &Option<String>| text.as_deref().unwrap_or_default().to_lowercase();
    match column {
        1 => tracks.sort_by_cached_key(|t| t.title.to_lowercase()),
        2 => tracks.sort_by_cached_key(|t| lower(&t.artist)),
        3 => tracks.sort_by_cached_key(|t| (lower(&t.album), t.disc_number, t.track_number)),
        4 => tracks.sort_by_key(|t| t.duration_ms),
        _ => return,
    }
    if descending {
        tracks.reverse();
    }
}

fn same_album(a: &Track, b: &Track) -> bool {
    (&a.album, &a.artist) == (&b.album, &b.artist)
}

/// Titles above albums help only where albums have a few tracks each.
fn worth_grouping(tracks: &[Track]) -> bool {
    let albums = tracks.chunk_by(same_album).count();
    albums > 0 && tracks.len() >= albums * 2
}

fn heading(track: &Track) -> TrackRow {
    let names = [track.artist.as_deref(), track.album.as_deref()];
    let text = names.into_iter().flatten().collect::<Vec<_>>().join(" – ");
    TrackRow {
        heading: match text.as_str() {
            "" => "Unknown album".into(),
            text => text.into(),
        },
        ..TrackRow::default()
    }
}

fn track_row(track: &Track, liked: bool) -> TrackRow {
    let seconds = track.duration_ms / 1000;
    TrackRow {
        heading: Default::default(),
        number: track
            .track_number
            .map(|n| n.to_string())
            .unwrap_or_default()
            .into(),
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
