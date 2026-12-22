//! The sleep timer, the full screen, files dropped on the window and updates.

use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};

use super::*;
use crate::{autostart, update};

/// The music fades away over this time before the sleep timer stops it.
const SLEEP_FADE: Duration = Duration::from_secs(15);
const UPDATE_INTERVAL: i64 = 24 * 60 * 60;

impl App {
    // Sleep timer

    /// Minutes, 0 for the end of the track, or less for never.
    pub(super) fn set_sleep(&self, minutes: i32) {
        self.playback.borrow().set_volume(self.ui.get_volume());
        self.control(|p, find| p.set_stop_after(minutes == 0, find));
        let end = u64::try_from(minutes).ok().filter(|m| *m > 0);
        let end = end.map(|m| Instant::now() + Duration::from_secs(m * 60));
        self.sleep_at.set(end);
        self.ui.set_sleep(minutes.max(-1));
        self.ui.set_notice(match minutes {
            0 => "The music will stop after this track".into(),
            m if m > 0 => format!("The music will stop in {m} minutes").into(),
            _ => "Sleep timer off".into(),
        });
    }

    /// Call often while music plays.
    pub(super) fn check_sleep(&self) {
        let Some(end) = self.sleep_at.get() else {
            return;
        };
        let left = end.saturating_duration_since(Instant::now());
        let volume = self.ui.get_volume();
        if left.is_zero() {
            self.sleep_at.set(None);
            self.ui.set_sleep(-1);
            self.control(|p, find| {
                if p.is_playing() {
                    p.toggle(find);
                }
            });
            // The last bit still fades out at the low volume.
            Timer::single_shot(Duration::from_millis(500), || {
                post(|app| app.playback.borrow().set_volume(app.ui.get_volume()));
            });
            return;
        }
        if left < SLEEP_FADE {
            let part = left.as_secs_f32() / SLEEP_FADE.as_secs_f32();
            self.playback.borrow().set_volume(volume * part);
        }
        let minutes = left.as_secs().div_ceil(60) as i32;
        if self.ui.get_sleep() != minutes {
            self.ui.set_sleep(minutes);
        }
    }

    // Full screen

    pub(super) fn toggle_full_screen(&self) {
        let on = !self.ui.get_stage_shown();
        self.ui.set_stage_shown(on);
        self.ui.window().set_fullscreen(on);
        if on {
            self.show_backdrop();
        } else {
            self.ui.set_backdrop(Image::default());
        }
    }

    /// The cover, blurred, behind everything on the full screen.
    fn wants_backdrop(&self) -> bool {
        let mini = self.windows.mini.window().is_visible()
            && self.style.borrow().mini.background == MiniBackground::Cover;
        mini || self.ui.get_stage_shown()
    }

    pub(super) fn show_backdrop(&self) {
        if !self.wants_backdrop() {
            return;
        }
        let Some(picture) = self.picture.borrow().clone() else {
            self.ui.set_backdrop(Image::default());
            self.windows.mini.set_backdrop(Image::default());
            return;
        };
        let file = self.cover_of.borrow().clone();
        std::thread::spawn(move || {
            let pixels = looks::wallpaper(&picture, 40.0);
            post(move |app| {
                if app.wants_backdrop() && *app.cover_of.borrow() == file {
                    let backdrop = Image::from_rgba8(pixels);
                    app.windows.mini.set_backdrop(backdrop.clone());
                    app.ui.set_backdrop(backdrop);
                }
            });
        });
    }

    // Dropped files

    pub(super) fn accept_files(&self) {
        self.ui
            .window()
            .on_winit_window_event(|_, event| match event {
                WindowEvent::HoveredFile(_) => {
                    post(|app| app.ui.set_dropping(true));
                    EventResult::Propagate
                }
                WindowEvent::HoveredFileCancelled => {
                    post(|app| app.ui.set_dropping(false));
                    EventResult::Propagate
                }
                WindowEvent::DroppedFile(path) => {
                    let path = path.clone();
                    post(move |app| app.on_dropped(path));
                    EventResult::Propagate
                }
                _ => EventResult::Propagate,
            });
    }

    /// Several files arrive one by one.
    fn on_dropped(&self, path: PathBuf) {
        self.ui.set_dropping(false);
        self.dropped.borrow_mut().push(path);
        self.drop_soon.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(100),
            || {
                post(|app| {
                    let paths = app.dropped.take();
                    app.send(Job::Upload(paths));
                });
            },
        );
    }

    // Settings

    pub(super) fn set_autostart(&self, on: bool) {
        if let Err(error) = autostart::set(on) {
            self.show_status(&format!("Cannot change the start: {error}"), true);
        }
        self.windows.settings.set_autostart(autostart::is_on());
    }

    /// Asks for a new version if that is wanted and was not done today.
    pub(super) fn check_updates(&self) {
        let now = catbox_core::plays::now();
        let checked = self.library.borrow().setting::<i64>("update_checked");
        let recently =
            matches!(checked, Ok(Some(last)) if (0..UPDATE_INTERVAL).contains(&(now - last)));
        if !self.windows.settings.get_updates() || recently || self.release.borrow().is_some() {
            return;
        }
        std::thread::spawn(move || {
            // Being offline is not worth a message; it is tried again later.
            if let Ok(release) = update::check() {
                post(move |app| {
                    // One that is waiting should be there after a restart too.
                    let Some(release) = release else {
                        app.remember("update_checked", &now);
                        return;
                    };
                    let version = release.version.as_str();
                    app.ui.set_update(version.into());
                    app.ui
                        .set_notice(format!("Version {version} is out, see the menu").into());
                    *app.release.borrow_mut() = Some(release);
                });
            }
        });
    }

    pub(super) fn install_update(&self) {
        let release = self.release.borrow().clone();
        let Some(release) = release else { return };
        if !release.can_install() {
            update::open_page();
            return;
        }
        self.show_status("Downloading the update…", false);
        let dir = std::env::temp_dir();
        std::thread::spawn(move || {
            let installed = release
                .download(&dir)
                .and_then(|installer| update::install(&installer));
            post(move |app| match installed {
                Ok(()) => app.quit(),
                Err(error) => app.show_status(&format!("Cannot update: {error}"), true),
            });
        });
    }
}
