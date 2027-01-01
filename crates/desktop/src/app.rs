//! Connects the interface to the library, the worker and playback. Lives on the
//! interface thread.

mod extras;
mod genres;
mod importing;
mod listening;
mod menus;
mod selection;
mod tabs;
mod tiles;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::Result;
use catbox_audio::{BANDS, Event, PRESETS};
use catbox_core::cache::Cache;
use catbox_core::leveling::{Gains, Mode};
use catbox_core::lyrics::{self, Finder, Found};
use catbox_core::media::read_embedded;
use catbox_core::{Account, Downloader, Endpoints, FileName, Library, Loudness, Track};
use catbox_look::style::{
    self, Accent, Action, AlbumTitles, Blur, MiniBackground, Shortcut, Style, Wallpaper,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, LogicalSize, ModelRc, Rgba8Pixel,
    SharedPixelBuffer, Timer, VecModel,
};
use souvlaki::{MediaControlEvent, SeekDirection};

use self::genres::GenreJob;
use self::importing::Importing;
use self::listening::Listening;
use self::tiles::{CoverJobs, Group, Tile};
use crate::discord::{self, Discord, Playing};
use crate::leveling::Measurer;
use crate::looks::{self, Frame, Look, Looks, Removed};
use crate::media_keys::MediaKeys;
use crate::playback::{Change, Playback};
use crate::queue::{Queue, Repeat};
use crate::update::Release;
use crate::windows::Windows;
use crate::worker::{self, Job, Update};
use crate::{AppWindow, FoundRow, LyricLine, Page, PlaylistRow, TrackRow, Tray, View};

const GB: u64 = 1024 * 1024 * 1024;
/// How much of the downloaded music may be kept, to choose from.
const CACHE_LIMITS: [(&str, u64); 6] = [
    ("1 GB", GB),
    ("2.5 GB", GB * 5 / 2),
    ("5 GB", 5 * GB),
    ("10 GB", 10 * GB),
    ("25 GB", 25 * GB),
    ("No limit", u64::MAX),
];
const USUAL_CACHE_LIMIT: usize = 1;
static CACHE_LIMIT: AtomicU64 = AtomicU64::new(CACHE_LIMITS[USUAL_CACHE_LIMIT].1);
/// Quiet time after an edit before it is sent, so that a series goes at once.
const SYNC_DELAY: Duration = Duration::from_secs(5);
const SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// What was listened to is sent after each track, but not more often than this.
const SYNC_LISTENING: Duration = Duration::from_secs(2 * 60);
/// Time before a failed sync is tried again; doubles with each failure.
const SYNC_AGAIN: Duration = Duration::from_secs(60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// Lyrics are lit slightly early, as the eye needs a moment to find them.
const LYRICS_LEAD: Duration = Duration::from_millis(200);
/// How often the file with the look is checked for changes made elsewhere.
const LOOK_INTERVAL: Duration = Duration::from_secs(1);
const LOOK_SAVE_DELAY: Duration = Duration::from_millis(400);
const SEEK_STEP: Duration = Duration::from_secs(5);
/// How soon a second start is noticed.
const WAKE_INTERVAL: Duration = Duration::from_millis(300);

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub fn cache_limit() -> u64 {
    CACHE_LIMIT.load(Ordering::Relaxed)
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
    windows: Windows,
    tray: Tray,
    endpoints: Endpoints,
    library: RefCell<Library>,
    playback: RefCell<Playback>,
    media_keys: RefCell<MediaKeys>,
    jobs: Sender<Job>,
    cache: Arc<Cache>,
    account: RefCell<Option<Account>>,
    /// The rows on screen, and where a series chosen with Shift begins.
    tracks: RefCell<Rc<VecModel<TrackRow>>>,
    anchor: Cell<usize>,
    /// Chosen when the dialog for a new playlist was opened, as the rows may
    /// change before it has a name.
    for_new_playlist: RefCell<Vec<FileName>>,
    /// Albums, artists or genres on screen, and the one that was opened.
    tiles: RefCell<Vec<Tile>>,
    group: RefCell<Option<Group>>,
    covers: RefCell<HashMap<Group, Image>>,
    cover_jobs: Arc<CoverJobs>,
    genre_jobs: Sender<GenreJob>,
    genres_soon: Timer,
    listening: RefCell<Listening>,
    discord: RefCell<Option<Discord>>,
    shown_in_discord: RefCell<Option<Playing>>,
    /// Covers uploaded for Discord, and where they are.
    shared_covers: RefCell<HashMap<String, String>>,
    /// Those being uploaded.
    sharing: RefCell<HashSet<String>>,
    share_soon: Timer,
    /// When the sleep timer stops the music.
    sleep_at: Cell<Option<Instant>>,
    /// Files dropped on the window that are not being uploaded yet.
    dropped: RefCell<Vec<PathBuf>>,
    drop_soon: Timer,
    release: RefCell<Option<Release>>,
    menu: RefCell<menus::Open>,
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
    /// Tracks whose lyrics had no times, and were searched for since the start.
    timed_for: RefCell<HashSet<FileName>>,
    /// Start of each line on screen, if they are known.
    lyric_times: RefCell<Vec<Duration>>,
    /// The track lyrics are being searched for, and what was found.
    lyrics_for: RefCell<Option<Track>>,
    found: RefCell<Vec<Found>>,
    importing: RefCell<Importing>,
    /// For yt-dlp, unless the computer has its own.
    tools: PathBuf,
    looks: Looks,
    /// Looks behind the list in the editor.
    look_list: RefCell<Vec<Look>>,
    removed_look: RefCell<Option<Removed>>,
    style: RefCell<Style>,
    /// The current cover, for looks that take their colors from it.
    picture: RefCell<Option<Arc<image::RgbaImage>>>,
    /// The track it belongs to, as a new one is loaded after the track starts.
    picture_of: RefCell<Option<FileName>>,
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
    /// How many times in a row it did not work.
    sync_failures: Cell<u32>,
    last_sync: Cell<Option<Instant>>,
    progress: Timer,
}

pub fn run(dir: &Path, endpoints: Endpoints, hidden: bool) -> Result<()> {
    // With two players on one library, each would undo what the other does. The
    // second start only brings the first player back, maybe from the tray.
    let (lock, wake) = (dir.join("lock"), dir.join("wake"));
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    if let Err(TryLockError::WouldBlock) = lock.try_lock() {
        if !hidden {
            std::fs::write(wake, "")?;
        }
        return Ok(());
    }
    let _ = std::fs::remove_file(&wake);

    let ui = AppWindow::new()?;
    // Finds the name and icon in the menu entry on Linux.
    let _ = slint::set_xdg_app_id("catbox-player");
    let windows = Windows::new()?;
    let tray = Tray::new()?;
    let cache = Arc::new(Cache::open(dir.join("tracks"))?);
    let jobs = worker::start(dir, endpoints.clone(), cache.clone(), |update| {
        post(move |app| app.on_update(update))
    })?;
    let cover_jobs = tiles::find_covers(dir);
    let genre_jobs = genres::find_genres(dir);
    let app = Rc::new(App {
        tracks: RefCell::default(),
        anchor: Cell::default(),
        for_new_playlist: RefCell::default(),
        tiles: RefCell::default(),
        group: RefCell::default(),
        covers: RefCell::default(),
        cover_jobs,
        genre_jobs,
        genres_soon: Timer::default(),
        listening: RefCell::default(),
        discord: RefCell::default(),
        shown_in_discord: RefCell::default(),
        shared_covers: RefCell::default(),
        sharing: RefCell::default(),
        share_soon: Timer::default(),
        sleep_at: Cell::default(),
        dropped: RefCell::default(),
        drop_soon: Timer::default(),
        release: RefCell::default(),
        menu: RefCell::default(),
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
        timed_for: RefCell::default(),
        lyric_times: RefCell::default(),
        lyrics_for: RefCell::default(),
        found: RefCell::default(),
        importing: RefCell::default(),
        tools: dir.join("tools"),
        looks: Looks::new(dir),
        look_list: RefCell::default(),
        removed_look: RefCell::default(),
        style: RefCell::default(),
        picture: RefCell::default(),
        picture_of: RefCell::default(),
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
        sync_failures: Cell::new(0),
        last_sync: Cell::new(None),
        progress: Timer::default(),
        windows,
        tray,
        endpoints,
        ui,
    });
    app.connect();
    app.show_look(app.looks.current());
    app.restore_settings();
    // "All music" may be hidden.
    app.show_tabs();
    app.choose_first_tab_but("");
    app.reload();
    APP.set(Some(app.clone()));
    app.send(Job::LoadAccount);
    app.accept_files();
    if !hidden {
        app.ui.show()?;
        // The native window appears once the loop runs.
        Timer::single_shot(Duration::ZERO, || {
            post(|app| {
                looks::shape_window(Frame::new(&app.style.borrow()), app.ui.window());
            });
        });
        find_media_keys();
    }
    Timer::single_shot(Duration::from_secs(10), || post(|app| app.check_updates()));
    let wake_check = Timer::default();
    wake_check.start(slint::TimerMode::Repeated, WAKE_INTERVAL, move || {
        if std::fs::remove_file(&wake).is_ok() {
            post(|app| app.show_player());
        }
    });
    // Without a window the player goes on in the tray.
    slint::run_event_loop_until_quit()?;
    app.end_import();
    APP.set(None);
    Ok(())
}

/// The system panel needs the window to be on screen, which takes a moment.
fn find_media_keys() {
    Timer::single_shot(Duration::from_millis(200), || {
        post(|app| {
            if app.media_keys.borrow().works() {
                return;
            }
            let keys = MediaKeys::new(app.ui.window(), |event| {
                post(move |app| app.on_media_key(event));
            });
            *app.media_keys.borrow_mut() = keys;
            // As if the track were new, so that the panel learns of it.
            app.cover_of.borrow_mut().take();
            app.show_playback();
        });
    });
}

impl App {
    fn connect(self: &Rc<Self>) {
        /// Registers a callback that holds the app weakly.
        macro_rules! on {
            ($register:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {
                on!(self.ui, $register, |$app $(, $arg)*| $body)
            };
            ($window:expr, $register:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                $window.$register(move |$($arg),*| {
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
        on!(on_select, |app, row, ctrl, shift| {
            app.select(row as usize, ctrl, shift)
        });
        on!(on_select_all, |app| app.mark(|_, _| true));
        on!(on_play_next, |app| app.enqueue_chosen(true));
        on!(on_add_to_queue, |app| app.enqueue_chosen(false));
        on!(on_like_chosen, |app| app.like_chosen());
        on!(on_add_to_playlist, |app, id| app.add_chosen_to(&id));
        on!(on_take_out, |app| app.take_out_chosen());
        on!(on_remove_chosen, |app| app.remove_chosen());
        on!(on_move_chosen, |app, before| {
            app.move_chosen(before as usize)
        });
        on!(on_copy_links, |app| app.copy_links());
        on!(on_open_tile, |app, tile| app.open_tile(tile as usize));
        on!(on_play_all, |app, shuffled| app.play_all(shuffled));
        on!(on_share_playlist, |app, id| app.send(Job::Share(id.into())));
        on!(on_stop_sharing, |app, id| app.send(Job::Unshare {
            id: id.into(),
            remove: false,
        }));
        on!(on_toggle_full_screen, |app| app.toggle_full_screen());
        on!(on_set_sleep, |app, minutes| app.set_sleep(minutes));
        on!(on_install_update, |app| app.install_update());
        on!(on_open_stats, |app| app.show_stats());
        let stats = &self.windows.stats;
        on!(stats, on_choose, |app, period| {
            app.windows.stats.set_period(period);
            app.fill_stats();
        });
        on!(on_window_button, |app, button| match button {
            0 => app.act(Action::Minimize),
            1 => app.act(Action::Maximize),
            _ => app.act(Action::Close),
        });
        on!(on_find_now, |app| app.find_now());
        on!(on_toggle_panel, |app| {
            let shown = !app.ui.get_show_panel();
            app.ui.set_show_panel(shown);
            app.remember("panel", &shown);
        });
        let weak = Rc::downgrade(self);
        let on_key = move |text: slint::SharedString, ctrl, shift, alt| {
            let app: Option<Rc<Self>> = weak.upgrade();
            app.is_some_and(|app| app.on_key(&text, ctrl, shift, alt))
        };
        self.ui.on_key(on_key.clone());
        self.windows.mini.on_key(on_key);
        let sound = &self.windows.sound;
        sound.set_bands(ModelRc::from(self.bands.clone()));
        // The last one is for anything else.
        let names = PRESETS.iter().map(|(name, _)| *name).chain(["Custom"]);
        let names = names.map(Into::into);
        sound.set_presets(ModelRc::new(names.collect::<VecModel<_>>()));
        on!(sound, on_set_crossfade, |app, seconds| {
            app.set_crossfade(seconds);
            app.remember("crossfade", &seconds);
        });
        on!(sound, on_set_leveling, |app, mode| {
            app.set_leveling(mode, app.windows.sound.get_preamp())
        });
        on!(sound, on_set_preamp, |app, preamp| {
            app.set_leveling(app.windows.sound.get_leveling(), preamp)
        });
        on!(sound, on_set_equalizer, |app, on| {
            app.set_equalizer(on, app.band_gains())
        });
        on!(sound, on_set_band, |app, band, gain| {
            let mut gains = app.band_gains();
            if let Some(band) = gains.get_mut(band as usize) {
                *band = gain;
            }
            app.set_equalizer(true, gains);
        });
        on!(sound, on_choose_preset, |app, preset| {
            match PRESETS.get(preset as usize) {
                Some((_, gains)) => app.set_equalizer(true, *gains),
                _ => app.set_equalizer(true, app.band_gains()),
            }
        });
        on!(on_open_sound, |app| app.act(Action::Sound));
        on!(on_open_about, |app| app
            .open(&app.windows.about, (380.0, 330.0)));
        on!(on_open_settings, |app| app.show_settings());
        on!(on_open_mini, |app| app.act(Action::Mini));
        on!(on_quit, |app| app.quit());
        let settings = &self.windows.settings;
        settings.set_has_discord(discord::application().is_some());
        on!(settings, on_toggle_tray, |app| {
            let to_tray = !app.windows.settings.get_to_tray();
            app.windows.settings.set_to_tray(to_tray);
            app.remember("tray", &to_tray);
        });
        on!(settings, on_toggle_autostart, |app| {
            app.set_autostart(!app.windows.settings.get_autostart())
        });
        on!(settings, on_toggle_discord, |app| {
            let on = !app.windows.settings.get_discord();
            app.set_discord(on);
            app.remember("discord", &on);
        });
        on!(settings, on_toggle_discord_button, |app| {
            let on = !app.windows.settings.get_discord_button();
            app.windows.settings.set_discord_button(on);
            app.remember("discord_button", &on);
            app.show_in_discord();
        });
        on!(settings, on_toggle_updates, |app| {
            let on = !app.windows.settings.get_updates();
            app.windows.settings.set_updates(on);
            app.remember("updates", &on);
            app.check_updates();
        });
        on!(settings, on_check_updates, |app| app.ask_for_update(true));
        on!(settings, on_install_update, |app| app.install_update());
        let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
        settings.set_update_status(version.into());
        on!(settings, on_toggle_auto_lyrics, |app| {
            let automatic = !app.windows.settings.get_auto_lyrics();
            app.windows.settings.set_auto_lyrics(automatic);
            app.remember("auto_lyrics", &automatic);
            if automatic {
                app.find_missing_lyrics();
            }
        });
        let names = CACHE_LIMITS.iter().map(|(name, _)| (*name).into());
        settings.set_limits(ModelRc::new(names.collect::<VecModel<_>>()));
        on!(settings, on_choose, |app, choice| {
            if let Some((_, limit)) = CACHE_LIMITS.get(choice as usize) {
                CACHE_LIMIT.store(*limit, Ordering::Relaxed);
                app.windows.settings.set_limit(choice);
                app.remember("cache_limit", limit);
                app.trim_cache(*limit);
            }
        });
        on!(settings, on_clear, |app| app.trim_cache(0));
        on!(self.tray, on_open, |app| app.show_player());
        on!(self.tray, on_mini, |app| app.show_mini());
        on!(self.tray, on_quit, |app| app.quit());
        on!(self.tray, on_toggle, |app| app.act(Action::PlayPause));
        on!(self.tray, on_next, |app| app.act(Action::Next));
        on!(self.tray, on_previous, |app| app.act(Action::Previous));
        let mini = &self.windows.mini;
        on!(mini, on_expand, |app| app.show_player());
        on!(mini, on_close_player, |app| {
            if app.ui.window().is_visible() {
                app.try_mini();
            } else {
                app.close();
            }
        });
        on!(mini, on_toggle, |app| app.act(Action::PlayPause));
        on!(mini, on_next, |app| app.act(Action::Next));
        on!(mini, on_previous, |app| app.act(Action::Previous));
        on!(on_customize, |app| app.act(Action::Customize));
        let looks = &self.windows.looks;
        on!(looks, on_edited, |app, text| {
            app.apply_look(&text);
            app.save_look_later();
        });
        looks.set_has_materials(cfg!(windows));
        on!(looks, on_choose_material, |app, material| {
            let blur = match material {
                1 => "acrylic",
                2 => "mica",
                _ => "none",
            };
            let text = app.windows.looks.get_text();
            let text = style::with_setting(&text, "window", "blur", blur);
            // What suited the last one would not suit this one.
            app.show_look(style::with_setting(&text, "window", "opacity", "auto"));
            app.save_look();
        });
        on!(looks, on_choose_opacity, |app, opacity| {
            let text = app.windows.looks.get_text();
            let opacity = format!("{opacity:.2}");
            app.show_look(style::with_setting(&text, "window", "opacity", &opacity));
            app.save_look_later();
        });
        on!(looks, on_choose, |app, row| {
            let text = app
                .look_list
                .borrow()
                .get(row as usize)
                .map(|l| l.text.clone());
            if let Some(text) = text {
                app.replace_look(&text);
            }
        });
        on!(looks, on_remove, |app, row| app.remove_look(row as usize));
        on!(looks, on_undo_remove, |app| app.undo_remove_look());
        on!(looks, on_show_hidden, |app| {
            app.remember("hidden_looks", &[""; 0]);
            app.set_removed_look(None, "");
        });
        on!(looks, on_try_mini, |app| app.try_mini());
        on!(looks, on_import, |_app| {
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
        on!(looks, on_save, |app| {
            let dir = app.looks.dir.clone();
            let text = app.windows.looks.get_text();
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
        on!(on_find_lyrics, |app, file| app.open_lyrics_search(&file));
        let lyrics = &self.windows.lyrics;
        on!(lyrics, on_search, |app, query| app.search_lyrics(&query));
        on!(lyrics, on_choose, |app, row| {
            let text = app.found.borrow().get(row as usize).map(|f| f.text.clone());
            app.save_lyrics(text.as_deref());
        });
        on!(lyrics, on_remove, |app| app.save_lyrics(None));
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
        on!(on_edit_track, |app, file, title, artist, album, genre| {
            app.edit_track(&file, [&title, &artist, &album, &genre])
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
        self.connect_menu();
        on!(on_hide_tab, |app, id, selected| app.hide_tab(&id, selected));
        on!(on_restore_tab, |app, id| app.restore_tab(&id));
        on!(on_move_tab, |app, id, before| {
            app.move_tab(&id, before as usize)
        });
        on!(on_create_playlist, |app, name| {
            let files = app.for_new_playlist.take();
            app.edit(|library| {
                let mut playlist = library.create_playlist(name.trim())?;
                // The queue may have a track twice.
                for file in files {
                    if !playlist.tracks.contains(&file) {
                        playlist.tracks.push(file);
                    }
                }
                library.save_playlist(&playlist)
            })
        });
        on!(on_remove_playlist, |app, id| {
            if app.ui.get_playlist_id() == id {
                app.choose_first_tab_but(&id);
            }
            let shared = playlist(&app.library.borrow(), &id);
            if matches!(shared, Ok(Some(p)) if p.shared.is_some()) {
                app.send(Job::Unshare {
                    id: id.into(),
                    remove: true,
                });
            } else {
                app.edit(|library| library.remove_playlist(&id));
            }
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
        on!(on_import_music, |app| app.open_import());
        self.connect_import();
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
                app.close();
            }
            CloseRequestResponse::HideWindow
        });
        let weak = Rc::downgrade(self);
        self.windows.mini.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                app.close();
            }
            CloseRequestResponse::HideWindow
        });
        let weak = Rc::downgrade(self);
        self.sync_regularly
            .start(slint::TimerMode::Repeated, SYNC_INTERVAL, move || {
                if let Some(app) = weak.upgrade() {
                    app.sync_now();
                    app.check_updates();
                }
            });
        let weak = Rc::downgrade(self);
        self.progress
            .start(slint::TimerMode::Repeated, PROGRESS_INTERVAL, move || {
                if let Some(app) = weak.upgrade() {
                    app.show_progress();
                    app.listen(true);
                    app.check_sleep();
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
        self.windows
            .sound
            .set_preset(preset.unwrap_or(PRESETS.len()) as i32);
        self.windows.sound.set_equalizer(on);
        let heard = if on { gains } else { [0.0; BANDS] };
        self.playback.borrow().set_equalizer(&heard);
        self.remember("equalizer", &(on, gains));
    }

    fn set_crossfade(&self, seconds: i32) {
        self.windows.sound.set_crossfade(seconds);
        let length = Duration::from_secs(seconds.clamp(0, 12) as u64);
        self.playback.borrow().set_crossfade(length);
    }

    fn set_leveling(&self, mode: i32, preamp: f32) {
        self.windows.sound.set_leveling(mode);
        self.windows.sound.set_preamp(preamp);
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
        self.windows.looks.set_text(text.into());
    }

    fn apply_look(&self, text: &str) {
        let (style, mut problems) = Style::parse(text);
        let more = problems.len().saturating_sub(3);
        problems.truncate(3);
        if more > 0 {
            problems.push(format!("And {more} more"));
        }
        self.windows.looks.set_problems(problems.join("\n").into());
        self.windows.looks.set_opacity_shown(style.window_opacity());
        self.windows.looks.set_material(match style.blur {
            Blur::None => 0,
            Blur::Acrylic => 1,
            Blur::Mica => 2,
        });
        looks::apply(&style, &self.ui);
        looks::shape_window(Frame::new(&style), self.ui.window());
        self.windows.apply(&style);
        #[cfg(windows)]
        looks::color_menus(!style.is_light());
        let regroup = (self.style.borrow().album_titles == AlbumTitles::None)
            != (style.album_titles == AlbumTitles::None);
        *self.style.borrow_mut() = style;
        self.color_from_cover();
        self.show_backdrop();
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
        self.windows.set_accent(looks::color(accent));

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
        let old = self.windows.looks.get_text();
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
        let mut list = self.looks.list();
        let hidden = self.hidden_looks();
        list.retain(|look| look.file.is_some() || !hidden.contains(&look.name));
        self.windows.looks.set_has_hidden(!hidden.is_empty());
        let rows: Vec<_> = list.iter().map(looks::row).collect();
        self.windows
            .looks
            .set_looks(ModelRc::new(VecModel::from(rows)));
        *self.look_list.borrow_mut() = list;
    }

    /// Those built in cannot be deleted, only left out.
    fn hidden_looks(&self) -> Vec<String> {
        let hidden = self.library.borrow().setting("hidden_looks");
        hidden.ok().flatten().unwrap_or_default()
    }

    fn remove_look(&self, row: usize) {
        let removed = match self.look_list.borrow().get(row) {
            Some(look) => self.looks.remove(look).map(|r| (r, look.name.clone())),
            None => return,
        };
        match removed {
            Ok((removed, name)) => {
                if let Removed::BuiltIn(name) = &removed {
                    let mut hidden = self.hidden_looks();
                    hidden.push(name.clone());
                    self.remember("hidden_looks", &hidden);
                }
                self.set_removed_look(Some(removed), &name);
            }
            Err(error) => self.show_status(&format!("Cannot remove the look: {error}"), true),
        }
    }

    fn undo_remove_look(&self) {
        match self.removed_look.take() {
            Some(Removed::BuiltIn(name)) => {
                let mut hidden = self.hidden_looks();
                hidden.retain(|other| *other != name);
                self.remember("hidden_looks", &hidden);
            }
            Some(Removed::Own(was, now)) => {
                if let Err(error) = self.looks.put_back(&was, &now) {
                    self.show_status(&format!("Cannot bring the look back: {error}"), true);
                }
            }
            None => {}
        }
        self.set_removed_look(None, "");
    }

    /// What "Undo" would bring back.
    fn set_removed_look(&self, removed: Option<Removed>, name: &str) {
        *self.removed_look.borrow_mut() = removed;
        self.windows.looks.set_removed(name.into());
        self.list_looks();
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
        if let Err(error) = self.looks.save_current(&self.windows.looks.get_text()) {
            self.show_status(&format!("Cannot save the look: {error}"), true);
        }
    }

    /// Takes over changes made to the file in another editor.
    fn check_look(&self) {
        if !self.look_save.running() {
            let text = self.looks.current();
            if text != self.windows.looks.get_text().as_str() {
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
                self.open(&self.windows.looks, (460.0, 620.0));
            }
            Action::Sound => self.open(&self.windows.sound, (460.0, 520.0)),
            Action::Sync => self.sync_now(),
            Action::AllMusic => ui.invoke_show(View::All, "".into()),
            Action::Liked => ui.invoke_show(View::Liked, "".into()),
            Action::Queue => ui.invoke_show(View::Queue, "".into()),
            Action::Maximize => window.set_maximized(!window.is_maximized()),
            Action::Minimize => window.set_minimized(true),
            Action::Mini if self.windows.mini.window().is_visible() => self.show_player(),
            Action::Mini => self.show_mini(),
            Action::FullScreen => self.toggle_full_screen(),
            Action::Statistics => self.show_stats(),
            Action::Settings => self.show_settings(),
            Action::Close => self.close(),
            Action::Quit => self.quit(),
        }
    }

    // Windows

    /// Leaves the player in the tray, or ends it if that is not wanted.
    fn close(&self) {
        if !self.windows.settings.get_to_tray() {
            self.quit();
            return;
        }
        self.save_session();
        self.windows.hide();
        let _ = self.ui.hide();
    }

    fn quit(&self) {
        self.listen(false);
        self.write_listening();
        self.save_session();
        self.windows.hide();
        let _ = self.ui.hide();
        // Fails only when the loop has ended already.
        let _ = slint::quit_event_loop();
    }

    /// The big player, from wherever it is now.
    fn show_player(&self) {
        self.save_mini();
        self.windows.mini.invoke_leave();
        self.windows.show(&self.ui);
        find_media_keys();
    }

    /// The mini player in place of the big one.
    fn show_mini(&self) {
        self.save_session();
        let place = self.library.borrow().setting("mini").ok().flatten();
        self.windows.hide();
        self.windows.open_mini(place, self.ui.window());
        let _ = self.ui.hide();
        self.show_backdrop();
    }

    /// Beside the big player, to see what its look is like.
    fn try_mini(&self) {
        if self.windows.mini.window().is_visible() {
            self.save_mini();
            self.windows.mini.invoke_leave();
            return;
        }
        let place = self.library.borrow().setting("mini").ok().flatten();
        self.windows.open_mini(place, self.ui.window());
        self.show_backdrop();
    }

    fn save_mini(&self) {
        let window = self.windows.mini.window();
        if window.is_visible() {
            let place = window.position();
            self.remember("mini", &(place.x, place.y));
        }
    }

    // Downloads

    fn show_settings(&self) {
        self.windows
            .settings
            .set_autostart(crate::autostart::is_on());
        let storage = &self.windows.settings;
        let limit = CACHE_LIMITS.iter().position(|(_, l)| *l == cache_limit());
        storage.set_limit(limit.map_or(-1, |i| i as i32));
        self.show_used();
        self.open(storage, (460.0, 720.0));
    }

    fn show_used(&self) {
        let used = self.cache.used().unwrap_or_default() as f64;
        let text = match used / GB as f64 {
            gb if gb >= 1.0 => format!("{gb:.1} GB"),
            gb => format!("{:.0} MB", gb * 1024.0),
        };
        self.windows.settings.set_used(text.into());
    }

    /// Deletes downloads beyond the limit, but not the current track.
    fn trim_cache(&self, limit: u64) {
        let keep: Vec<_> = self.current_track().map(|t| t.file).into_iter().collect();
        let cache = self.cache.clone();
        std::thread::spawn(move || {
            // What cannot be deleted now is tried again with the next track.
            let _ = cache.trim(limit, &keep);
            post(|app| app.show_used());
        });
    }

    /// Opens one of the small windows, of this size at first.
    fn open<T: ComponentHandle + 'static>(&self, window: &T, size: (f32, f32)) {
        self.windows.open(window, size, self.ui.window());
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
        self.sync_after(SYNC_DELAY);
    }

    fn sync_after(self: &Rc<Self>, delay: Duration) {
        let weak = Rc::downgrade(self);
        self.sync_soon
            .start(slint::TimerMode::SingleShot, delay, move || {
                if let Some(app) = weak.upgrade() {
                    app.sync_now();
                }
            });
    }

    fn on_not_synced(self: &Rc<Self>, reason: &str) {
        self.ui.set_busy(false);
        self.show_status(&format!("Not synced yet: {reason}"), false);
        let failures = self.sync_failures.get();
        self.sync_failures.set(failures.saturating_add(1));
        let delay = SYNC_AGAIN.saturating_mul(1 << failures.min(8));
        // After that the regular one is soon enough. An edit made meanwhile
        // has its own, sooner.
        if delay < SYNC_INTERVAL && !self.sync_soon.running() {
            self.sync_after(delay);
        }
    }

    /// Lets the other devices know what was listened to here.
    fn sync_listening(self: &Rc<Self>) {
        let unsent = self.library.borrow().has_unsynced_changes();
        if self.sync_soon.running() || !unsent.unwrap_or(false) {
            return;
        }
        let passed = self.last_sync.get().map_or(SYNC_LISTENING, |t| t.elapsed());
        self.sync_after(SYNC_LISTENING.saturating_sub(passed).max(SYNC_DELAY));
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
            self.last_sync.set(Some(Instant::now()));
            self.send(Job::Sync);
        }
    }

    fn reload(&self) {
        if let Err(error) = self.try_reload() {
            self.show_status(&error.to_string(), true);
        }
    }

    fn try_reload(&self) -> Result<()> {
        let view = self.ui.get_view();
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
            View::All | View::Albums | View::Artists | View::Genres => all,
            View::Recent | View::Forgotten | View::Favorite => self.pick(all, view)?,
            View::Group => {
                let group = self.group.borrow();
                let inside = |t: &Track| group.as_ref().is_some_and(|g| g.contains(t));
                all.into_iter().filter(inside).collect()
            }
            View::Liked => all
                .into_iter()
                .filter(|t| liked.contains(&t.file))
                .collect(),
            View::Playlist => {
                let by_file: HashMap<_, _> = all.into_iter().map(|t| (t.file.clone(), t)).collect();
                let id = self.ui.get_playlist_id();
                playlists
                    .iter()
                    .filter(|p| p.id == id.as_str())
                    .flat_map(|p| &p.tracks)
                    .filter_map(|file| by_file.get(file).cloned())
                    .collect()
            }
            View::Queue => {
                let by_file: HashMap<_, _> = all.iter().map(|t| (&t.file, t)).collect();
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
        if view != View::Queue {
            shown.retain(|t| t.matches(&query));
        }
        let own_order = matches!(
            view,
            View::Queue | View::Recent | View::Forgotten | View::Favorite
        );
        if !own_order {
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
        let grouped = matches!(view, View::All | View::Liked | View::Group)
            && self.ui.get_sort() == 0
            && self.style.borrow().album_titles != AlbumTitles::None
            && (worth_grouping(&shown) || view == View::Group);
        // An album that was opened has its title above the list.
        let one_album = view == View::Group && self.ui.get_group_kind() == View::Albums;
        let mut rows = Vec::with_capacity(shown.len());
        let mut files = Vec::with_capacity(shown.len());
        let mut previous = None;
        for track in &shown {
            if grouped && !one_album && previous.is_none_or(|p| !same_album(p, track)) {
                rows.push(heading(track));
                files.push(None);
            }
            rows.push(track_row(track, liked.contains(&track.file)));
            files.push(Some(track.file.clone()));
            previous = Some(track);
        }
        self.ui.set_grouped(grouped);
        if matches!(view, View::Albums | View::Artists | View::Genres) {
            self.show_rows(Vec::new(), Vec::new());
            self.show_tiles(shown);
        } else {
            self.show_rows(rows, files);
        }
        let playlists: Vec<PlaylistRow> = playlists
            .into_iter()
            .map(|p| PlaylistRow {
                id: p.id.into(),
                name: p.name.into(),
                count: p.tracks.len() as i32,
                shared: p.shared.is_some(),
            })
            .collect();
        self.ui
            .set_playlists(ModelRc::new(VecModel::from(playlists)));
        drop(library);
        self.show_tabs();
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
                self.find_genres_later();
                self.sync_now();
            }
            Update::Account(None) => self.ui.set_page(Page::Welcome),
            Update::LibraryChanged => {
                self.reload();
                if self.windows.stats.window().is_visible() {
                    self.fill_stats();
                }
                self.show_lyrics();
                self.update_gains();
                self.measure_missing();
                self.find_genres_later();
            }
            Update::NeedsSync => self.sync_later(),
            Update::Imported => self.on_imported(),
            Update::Shared(url) => {
                self.ui.invoke_copy(url.into());
                self.ui.set_notice("Link to the playlist copied".into());
            }
            Update::Progress(done) => {
                self.ui.set_task_progress(done);
                self.windows.import.set_progress(done);
            }
            Update::Status(text) => {
                // Work reports end without an ellipsis when done.
                self.ui.set_busy(text.ends_with('…'));
                self.show_status(&text, false);
                self.follow_import(&text, false);
            }
            Update::Synced => self.sync_failures.set(0),
            Update::NotSynced(reason) => self.on_not_synced(&reason),
            Update::Failed(text) => {
                self.ui.set_busy(false);
                self.show_status(&text, true);
                self.follow_import(&text, true);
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
        self.ui.set_task_progress(-1.0);
        self.windows.import.set_progress(-1.0);
        self.ui.set_status(text.into());
        self.ui.set_status_is_error(is_error);
    }

    fn show_pairing(&self) {
        let Some(account) = &*self.account.borrow() else {
            return;
        };
        let code = account.pair_code();
        if let Some(qr) = qr_image(&code) {
            self.windows.pair.set_qr(qr);
        }
        self.windows.pair.set_code(code.into());
        self.open(&self.windows.pair, (400.0, 440.0));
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

    fn edit_track(self: &Rc<Self>, file: &str, [title, artist, album, genre]: [&str; 4]) {
        let given = |text: &str| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        self.edit(|library| {
            if let Some(mut track) = library.track(&file.parse()?)? {
                track.title = given(title).unwrap_or(track.title);
                track.artist = given(artist);
                track.album = given(album);
                track.genre = Some(genre.trim().to_owned());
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

    /// Everything on screen, from the start or in random order.
    fn play_all(&self, shuffled: bool) {
        let files: Vec<FileName> = self.rows.borrow().iter().flatten().cloned().collect();
        if files.is_empty() {
            return;
        }
        let start = if shuffled {
            fastrand::usize(..files.len())
        } else {
            0
        };
        self.control(|p, find| {
            p.queue.set_shuffle(shuffled);
            p.queue.replace(files, start);
            p.play_at(p.queue.position(), find);
        });
        self.show_modes();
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
        match change {
            Change::Track => self.begin_listening(),
            Change::Stopped
                if !self.playback.borrow().stops_after() && self.ui.get_sleep() == 0 =>
            {
                self.ui.set_sleep(-1);
            }
            _ => {}
        }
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
            MediaControlEvent::Quit => self.quit(),
            _ => {}
        }
    }

    fn current_track(&self) -> Option<Track> {
        let file = self.playback.borrow().track()?.clone();
        self.library.borrow().track(&file).ok().flatten()
    }

    fn row_of_current(&self) -> Option<i32> {
        let current = self.playback.borrow().track()?.clone();
        let rows = self.rows.borrow();
        let row = rows.iter().position(|row| row.as_ref() == Some(&current))?;
        Some(row as i32)
    }

    /// Brings the current track into view, in all music if it is not in the
    /// list on screen.
    fn find_now(&self) {
        if self.playback.borrow().track().is_none() {
            return;
        }
        if self.row_of_current().is_none() {
            self.ui.invoke_close_search();
            self.ui.invoke_show(View::All, "".into());
        }
        // The list has to learn its length first.
        post(|app| {
            if let Some(row) = app.row_of_current() {
                app.ui.invoke_reveal(row, true);
            }
        });
    }

    fn show_playback(&self) {
        self.show_now();
        let track = self.current_track();
        let playing = self.playback.borrow().is_playing();
        let position = self.playback.borrow().position();
        self.ui.set_playing(playing);
        self.windows.mini.set_playing(playing);
        self.tray.set_playing(playing);
        self.listen(playing);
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
            self.trim_cache(cache_limit());
            *self.cover_of.borrow_mut() = file;
            self.begin_listening();
            self.show_lyrics();
            // The queue on screen changes first.
            post(|app| {
                if let Some(row) = app.row_of_current() {
                    app.ui.invoke_reveal(row, false);
                }
            });
            self.save_queue();
            self.measure_missing();
        }
        keys.show_state(track.is_none(), playing, position);
        self.show_in_discord();
    }

    /// The panel at the bottom.
    fn show_now(&self) {
        let track = self.current_track();
        let seconds = track.as_ref().map_or(0, |t| t.duration_ms / 1000);
        self.ui.set_now_seconds(seconds as i32);
        let title = track.as_ref().map_or("", |t| &t.title);
        let artist = track.as_ref().and_then(|t| t.artist.as_deref());
        let artist = artist.unwrap_or_default();
        self.windows.mini.set_song(title.into());
        let file = track.as_ref().map(|t| t.file.to_string());
        self.windows.mini.set_file(file.unwrap_or_default().into());
        self.windows.mini.set_artist(artist.into());
        self.tray.set_now(match artist {
            "" => title.into(),
            _ => format!("{title} – {artist}").into(),
        });
        self.ui.set_now(track.map_or_else(TrackRow::default, |t| {
            let liked = self.library.borrow().is_liked(&t.file).unwrap_or(false);
            track_row(&t, liked)
        }));
        self.show_progress();
    }

    fn show_progress(&self) {
        use slint::Model;
        let seconds = self.ui.get_now_seconds().max(1) as f32;
        let position = self.playback.borrow().position().as_secs_f32();
        let progress = (position / seconds).min(1.0);
        self.ui.set_progress(progress);
        self.windows.mini.set_progress(progress);
        let now = self.playback.borrow().position() + LYRICS_LEAD;
        let sung = self.lyric_times.borrow().partition_point(|t| *t <= now);
        self.ui.set_lyrics_line(sung as i32 - 1);
        self.windows.mini.set_line_number(sung as i32 - 1);
        let line = sung.checked_sub(1);
        let line = line.and_then(|i| self.ui.get_lyrics().row_data(i));
        self.windows
            .mini
            .set_line(line.map(|l| l.text).unwrap_or_default());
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
        self.windows.mini.set_synced(!times.is_empty());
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
        let lines = ModelRc::new(VecModel::from(lines));
        self.windows.mini.set_lyrics(lines.clone());
        self.ui.set_lyrics(lines);
        self.show_progress();
    }

    /// Looks for lyrics of the current track if that is wanted and it has none,
    /// or none with times.
    fn find_missing_lyrics(&self) {
        use slint::Model;
        let Some(track) = self.current_track() else {
            return;
        };
        if !self.windows.settings.get_auto_lyrics() || self.ui.get_lyrics_synced() {
            return;
        }
        let plain = (self.ui.get_lyrics().row_count() > 0).then(|| {
            let added = self.library.borrow().lyrics(&track.file).ok().flatten();
            let embedded = || self.embedded_lyrics.borrow().clone();
            added.or_else(embedded).unwrap_or_default()
        });
        if plain.is_none() {
            self.ui.set_lyrics_status("Looking for lyrics…".into());
        } else if !self.timed_for.borrow_mut().insert(track.file.clone()) {
            // Once is enough for those that can be read already.
            return;
        }
        std::thread::spawn(move || {
            let found = Finder::new().and_then(|finder| finder.find(&track));
            if let Some(plain) = plain {
                // Only the times are missing, so the words have to stay.
                if let Ok(Some(found)) = found
                    && found.synced
                    && lyrics::same_words(&plain, &found.text)
                {
                    post(move |app| {
                        app.edit(|library| library.set_lyrics(&track.file, Some(&found.text)));
                        if app.is_current(track.file.as_str()) {
                            app.show_lyrics();
                        }
                    });
                }
                return;
            }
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
        self.windows
            .lyrics
            .set_can_remove(matches!(added, Ok(Some(_))));
        self.windows.lyrics.set_query(query.as_str().into());
        self.open(&self.windows.lyrics, (480.0, 440.0));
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
                if app.windows.lyrics.get_query().trim() != query {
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
        self.windows
            .lyrics
            .set_found(ModelRc::new(VecModel::from(rows)));
        self.windows.lyrics.set_status(status.into());
        *self.found.borrow_mut() = found;
    }

    /// Stores or removes the lyrics of the track that was searched for.
    fn save_lyrics(self: &Rc<Self>, text: Option<&str>) {
        let file = self.lyrics_for.borrow().as_ref().map(|t| t.file.clone());
        if let Some(file) = file {
            self.edit(|library| library.set_lyrics(&file, text));
            self.windows.lyrics.invoke_leave();
            self.show_lyrics();
        }
    }

    fn load_cover(&self, track: Option<&Track>) {
        self.ui.set_cover(Image::default());
        self.windows.mini.set_cover(Image::default());
        self.embedded_lyrics.borrow_mut().take();
        self.ui.set_lyrics_status(Default::default());
        let downloader = self.playback.borrow().downloader.clone();
        let (Some(track), Some(downloader)) = (track.cloned(), downloader) else {
            return;
        };
        let cover_file = self.cover_file.clone();
        std::thread::spawn(move || {
            let embedded = downloader
                .open_behind(&track, Arc::default())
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
                    let cover = Image::from_rgba8(pixels);
                    app.windows.mini.set_cover(cover.clone());
                    app.ui.set_cover(cover);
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
            *self.picture_of.borrow_mut() = Some(file.clone());
            self.show_in_discord();
            self.color_from_cover();
            self.show_backdrop();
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
        // Not every desktop on Linux has a place for the icon.
        let to_tray = library.setting("tray").ok().flatten();
        self.windows
            .settings
            .set_to_tray(to_tray.unwrap_or(cfg!(windows)));
        if let Ok(Some(limit)) = library.setting("cache_limit") {
            CACHE_LIMIT.store(limit, Ordering::Relaxed);
        }
        if let Ok(Some(proxy)) = library.setting::<String>("proxy") {
            self.windows.import.set_proxy(proxy.into());
        }
        let way = library.setting("proxy_way").ok().flatten();
        self.windows.import.set_through(way.unwrap_or(0));
        let automatic = library.setting("auto_lyrics").ok().flatten();
        self.windows
            .settings
            .set_auto_lyrics(automatic.unwrap_or(false));
        if let Ok(Some((column, descending))) = library.setting("sort") {
            self.ui.set_sort(column);
            self.ui.set_sort_descending(descending);
        }
        let updates = library.setting("updates").ok().flatten().unwrap_or(true);
        // The fake server of the tests is not worth an update.
        let real = self.endpoints.site == Endpoints::default().site;
        self.windows.settings.set_updates(updates && real);
        if let Ok(Some(covers)) = library.setting("discord_covers") {
            *self.shared_covers.borrow_mut() = covers;
        }
        let button = library.setting("discord_button").ok().flatten();
        self.windows
            .settings
            .set_discord_button(button.unwrap_or(false));
        let discord = library.setting("discord").ok().flatten().unwrap_or(false);
        let crossfade = library.setting("crossfade").ok().flatten().unwrap_or(0);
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
        self.set_crossfade(crossfade);
        self.set_discord(discord);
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
        self.save_mini();
        let window = self.ui.window();
        // A hidden one was saved when it went.
        if !window.is_visible() {
            return;
        }
        if self.ui.get_stage_shown() {
            self.toggle_full_screen();
            return;
        }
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
    a.album == b.album && a.main_artist() == b.main_artist()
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
        genre: track.genre.as_deref().unwrap_or_default().into(),
        duration: format!("{}:{:02}", seconds / 60, seconds % 60).into(),
        liked,
        marked: false,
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
