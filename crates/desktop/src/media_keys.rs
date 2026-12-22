//! Media keys and the system's "now playing" panel.

use std::time::Duration;

use catbox_core::Track;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};

/// Works without a panel too: a desktop that has none is not an error.
#[derive(Default)]
pub struct MediaKeys(Option<MediaControls>);

impl MediaKeys {
    /// On Windows the window must already exist.
    pub fn new(
        window: &slint::Window,
        on_event: impl Fn(MediaControlEvent) + Send + 'static,
    ) -> Self {
        let hwnd = window_handle(window);
        if cfg!(windows) && hwnd.is_none() {
            return Self(None);
        }
        let controls = MediaControls::new(PlatformConfig {
            display_name: "Catbox Player",
            dbus_name: "catbox_player",
            hwnd,
        });
        let Ok(mut controls) = controls else {
            return Self(None);
        };
        Self(controls.attach(on_event).is_ok().then_some(controls))
    }

    pub fn works(&self) -> bool {
        self.0.is_some()
    }

    /// `cover` is a `file://` address of a picture.
    pub fn show_track(&mut self, track: Option<&Track>, cover: Option<&str>) {
        if let Some(controls) = &mut self.0 {
            let metadata = track.map_or_else(MediaMetadata::default, |t| MediaMetadata {
                title: Some(&t.title),
                artist: t.artist.as_deref(),
                album: t.album.as_deref(),
                duration: Some(Duration::from_millis(t.duration_ms)),
                cover_url: cover,
            });
            let _ = controls.set_metadata(metadata);
        }
    }

    pub fn show_state(&mut self, stopped: bool, playing: bool, position: Duration) {
        if let Some(controls) = &mut self.0 {
            let progress = Some(MediaPosition(position));
            let _ = controls.set_playback(match (stopped, playing) {
                (true, _) => MediaPlayback::Stopped,
                (_, true) => MediaPlayback::Playing { progress },
                (_, false) => MediaPlayback::Paused { progress },
            });
        }
    }
}

#[cfg(windows)]
fn window_handle(window: &slint::Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut _),
        _ => None,
    }
}

#[cfg(not(windows))]
fn window_handle(_: &slint::Window) -> Option<*mut std::ffi::c_void> {
    None
}
