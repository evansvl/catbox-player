//! What was listened to and for how long: statistics, lists made from them,
//! and the track shown in Discord.

use std::time::Instant;

use catbox_core::Catbox;
use catbox_core::plays::{self, OwnList, Period, Plays};
use sha2::{Digest, Sha256};

use super::*;
use crate::discord::{self, Discord, Playing};
use crate::{StatRow, update};

/// Longer gaps between looks at the clock mean that the computer slept.
const MAX_GAP: Duration = Duration::from_secs(5);
/// How much is kept in memory before it is written down.
const WRITE_AFTER: Duration = Duration::from_secs(30);
/// A track counts as played after half of it, or this much.
const LONG_ENOUGH: Duration = Duration::from_secs(4 * 60);
/// How long a track plays before its cover is uploaded for Discord.
const SHARE_AFTER: Duration = Duration::from_secs(5);
/// When it is tried again if that fails.
const SHARE_AGAIN: Duration = Duration::from_secs(10 * 60);

/// How much of the current track was heard.
#[derive(Default)]
pub(super) struct Listening {
    file: Option<FileName>,
    length: Duration,
    heard: Duration,
    /// Of `heard`, not in the library yet.
    unwritten: Duration,
    counted: bool,
    since: Option<Instant>,
}

impl App {
    /// Call when another track starts, and when the same one does again.
    pub(super) fn begin_listening(&self) {
        self.write_listening();
        post(|app| app.sync_listening());
        let track = self.current_track();
        *self.listening.borrow_mut() = Listening {
            length: Duration::from_millis(track.as_ref().map_or(0, |t| t.duration_ms)),
            file: track.map(|t| t.file),
            ..Listening::default()
        };
    }

    /// Call often while music plays, and once when it stops.
    pub(super) fn listen(&self, playing: bool) {
        let (full, stopped) = {
            let mut listening = self.listening.borrow_mut();
            let now = Instant::now();
            let stopped = listening.since.is_some() && !playing;
            if let Some(since) = listening.since.take() {
                let gap = now - since;
                if gap < MAX_GAP {
                    listening.heard += gap;
                    listening.unwritten += gap;
                }
            }
            listening.since = playing.then_some(now);
            (listening.unwritten >= WRITE_AFTER, stopped)
        };
        if full || stopped {
            self.write_listening();
        }
        if stopped {
            post(|app| app.sync_listening());
        }
    }

    pub(super) fn write_listening(&self) {
        let mut listening = self.listening.borrow_mut();
        let l = &mut *listening;
        let enough = !l.counted && !l.length.is_zero() && l.heard >= LONG_ENOUGH.min(l.length / 2);
        // Skipping through tracks leaves no trace.
        if l.heard < Duration::from_secs(5) || (l.unwritten < Duration::from_secs(1) && !enough) {
            return;
        }
        if let Some(file) = &l.file {
            let mut library = self.library.borrow_mut();
            // Whole seconds are written; the rest waits for the next time.
            let whole = Duration::from_secs(l.unwritten.as_secs());
            // Statistics are not worth an error message.
            if library
                .add_listening(file, whole, enough, plays::now())
                .is_ok()
            {
                l.unwritten -= whole;
                l.counted |= enough;
            }
        }
    }

    pub(super) fn show_stats(self: &Rc<Self>) {
        self.fill_stats();
        self.open(&self.windows.stats, (480.0, 640.0));
        // With what was heard on the other devices by now.
        self.sync_now();
    }

    pub(super) fn fill_stats(&self) {
        self.write_listening();
        let now = plays::now();
        let period = match self.windows.stats.get_period() {
            0 => Period::this_month(now),
            1 => Period::this_year(now),
            _ => Period::AllTime,
        };
        let Ok(heard) = self.library.borrow().stats(period) else {
            return;
        };
        let stats = &self.windows.stats;
        stats.set_time(hours(heard.total.seconds).into());
        stats.set_plays(heard.total.count.to_string().into());
        stats.set_tracks(heard.different_tracks.to_string().into());
        let most = heard.tracks.first().map_or(0, |(_, p)| p.count);
        let rows = heard.tracks.iter().take(10).map(|(track, plays)| {
            let artist = track.artist.as_deref().unwrap_or_default();
            stat_row(&track.title, artist, *plays, most)
        });
        stats.set_top_tracks(ModelRc::new(rows.collect::<VecModel<_>>()));
        let most = heard.artists.first().map_or(0, |(_, p)| p.count);
        let rows = heard.artists.iter().take(10);
        let rows = rows.map(|(name, plays)| stat_row(name, &hours(plays.seconds), *plays, most));
        stats.set_top_artists(ModelRc::new(rows.collect::<VecModel<_>>()));
    }

    /// Keeps and orders the tracks of a list that makes itself.
    pub(super) fn pick(&self, tracks: Vec<Track>, view: View) -> catbox_core::Result<Vec<Track>> {
        let list = match view {
            View::Recent => OwnList::Recent,
            View::Favorite => OwnList::MostPlayed,
            _ => OwnList::Forgotten,
        };
        let habits = self.library.borrow().habits(&tracks)?;
        Ok(habits.pick(list, tracks))
    }

    // Discord

    pub(super) fn set_discord(&self, on: bool) {
        self.windows.settings.set_discord(on);
        let application = discord::application().filter(|_| on);
        *self.discord.borrow_mut() = application.map(Discord::start);
        self.shown_in_discord.take();
        self.show_in_discord();
    }

    pub(super) fn show_in_discord(&self) {
        let discord = self.discord.borrow();
        let Some(discord) = &*discord else { return };
        let playback = self.playback.borrow();
        let (playing, position) = (playback.is_playing(), playback.position());
        drop(playback);
        let button = self.windows.settings.get_discord_button();
        // The clock runs on its own there, so that a pause must hide the track.
        let playing = self.current_track().filter(|_| playing).map(|track| {
            let now = plays::now() * 1000;
            let start = now - position.as_millis() as i64;
            let cover = self.cover_for_discord();
            Playing {
                title: track.title,
                artist: track.artist.unwrap_or_default(),
                album: track.album.unwrap_or_default(),
                cover,
                button: button.then_some(update::PAGE),
                start,
                end: start + track.duration_ms as i64,
            }
        });
        let mut shown = self.shown_in_discord.borrow_mut();
        let same = match (&*shown, &playing) {
            // Times are never equal to the millisecond.
            (Some(a), Some(b)) => {
                (&a.title, &a.artist, &a.album) == (&b.title, &b.artist, &b.album)
                    && (&a.cover, a.button) == (&b.cover, b.button)
                    && a.start.abs_diff(b.start) < 2500
            }
            (a, b) => a == b,
        };
        if !same {
            discord.show(playing.clone());
            *shown = playing;
        }
    }

    /// The address of the current cover. Discord only shows pictures from the
    /// internet, so one that is not there yet is uploaded soon.
    fn cover_for_discord(&self) -> Option<String> {
        let file = self.cover_of.borrow().clone()?;
        if self.picture_of.borrow().as_ref() != Some(&file) {
            return None;
        }
        let picture = self.picture.borrow().clone()?;
        let key = Sha256::digest(picture.as_raw());
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let shared = self.shared_covers.borrow();
        if let Some(address) = shared.get(&key) {
            return Some(address.clone());
        }
        // Not for tracks that are skipped.
        self.share_soon
            .start(slint::TimerMode::SingleShot, SHARE_AFTER, move || {
                let (key, picture) = (key.clone(), picture.clone());
                post(move |app| app.share_cover(key, picture));
            });
        None
    }

    fn share_cover(&self, key: String, picture: Arc<image::RgbaImage>) {
        let wanted = self.discord.borrow().is_some() && self.playback.borrow().is_playing();
        let current = self
            .picture
            .borrow()
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &picture));
        let Some(account) = self.account.borrow().clone() else {
            return;
        };
        if !wanted || !current || !self.sharing.borrow_mut().insert(key.clone()) {
            return;
        }
        let endpoints = self.endpoints.clone();
        std::thread::spawn(move || {
            let picture = image::DynamicImage::ImageRgba8((*picture).clone()).to_rgb8();
            let mut jpeg = std::io::Cursor::new(Vec::new());
            let address = picture
                .write_to(&mut jpeg, image::ImageFormat::Jpeg)
                .map_err(anyhow::Error::from)
                .and_then(|()| {
                    // In the account, so that it can be deleted there.
                    let catbox = Catbox::new(account.userhash, endpoints)?;
                    let file = catbox.upload_bytes(jpeg.into_inner(), "cover.jpg")?;
                    Ok(catbox.file_url(&file))
                });
            post(move |app| {
                app.sharing.borrow_mut().remove(&key);
                let address = match address {
                    Ok(address) => address,
                    // Without a cover the status is still worth showing.
                    Err(error) => {
                        let problem = format!("The cover could not be uploaded: {error}");
                        app.windows.settings.set_discord_problem(problem.into());
                        app.share_soon
                            .start(slint::TimerMode::SingleShot, SHARE_AGAIN, || {
                                post(|app| app.show_in_discord());
                            });
                        return;
                    }
                };
                app.windows.settings.set_discord_problem(Default::default());
                let mut shared = app.shared_covers.borrow_mut();
                shared.insert(key, address);
                app.remember("discord_covers", &*shared);
                drop(shared);
                app.show_in_discord();
            });
        });
    }
}

fn stat_row(title: &str, details: &str, plays: Plays, most: u32) -> StatRow {
    StatRow {
        title: title.into(),
        details: details.into(),
        value: match plays.count {
            1 => "1 play".into(),
            n => format!("{n} plays").into(),
        },
        share: plays.count as f32 / most.max(1) as f32,
    }
}

fn hours(seconds: u64) -> String {
    match seconds / 60 {
        minutes if minutes < 60 => format!("{minutes} min"),
        minutes => format!("{} h {} min", minutes / 60, minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_told_in_hours() {
        assert_eq!(hours(59 * 60 + 59), "59 min");
        assert_eq!(hours(3 * 3600 + 120), "3 h 2 min");
    }
}
