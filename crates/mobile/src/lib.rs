//! The shared core as the Android player sees it. Calls block, so Kotlin makes
//! them off the main thread.
#![allow(unsafe_code)]

mod covers;
mod import;
mod looks;
mod mixes;
mod sound;

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use catbox_core::cache::Cache;
use catbox_core::lyrics::{self, Finder};
use catbox_core::{
    Account, AddOutcome, Catbox, Downloader, Endpoints, FileName, Library, OwnList, Period,
    Playlist, Plays, Track, TrackReader, plays, releases,
};

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum Failure {
    #[error(transparent)]
    Core(#[from] catbox_core::Error),
    #[error("reading the track: {0}")]
    Read(#[from] std::io::Error),
    #[error("not signed in")]
    SignedOut,
    #[error("{0} is not in the library")]
    Unknown(String),
}

type Result<T, E = Failure> = std::result::Result<T, E>;

#[derive(Clone, Debug, uniffi::Record)]
pub struct Song {
    /// Its name on catbox, which is also its id.
    pub file: String,
    pub title: String,
    /// As the tags have it.
    pub artist: String,
    /// Everyone who takes part; the main artist comes first.
    pub artists: Vec<String>,
    /// The one its album belongs to.
    pub main_artist: String,
    pub album: String,
    pub genres: Vec<String>,
    /// The same as it is written.
    pub genre: String,
    pub track_number: u32,
    pub duration_ms: u64,
    /// When it was added, in seconds since 1970.
    pub added: i64,
    pub liked: bool,
    /// Whether it plays without a network.
    pub on_device: bool,
}

/// The songs of playlists that are to play without a network.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Kept {
    pub files: Vec<String>,
    /// Those of them that are not on this device.
    pub missing: Vec<Missing>,
    /// What the others take up.
    pub bytes: u64,
}

/// A song that is not on this device.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Missing {
    pub file: String,
    /// In bytes.
    pub size: u64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct SongList {
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
    /// Address of its public page, if it has one.
    pub page: Option<String>,
}

/// Lists that make themselves, as ids of tracks.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Home {
    pub history: Vec<String>,
    pub most_played: Vec<String>,
    pub recent: Vec<String>,
    /// Not heard for a month.
    pub forgotten: Vec<String>,
    /// Around the favorite artists, new every day. The name is the artist.
    pub mixes: Vec<SongList>,
}

#[derive(Clone, Copy, Debug, uniffi::Enum)]
pub enum Span {
    Month,
    Year,
    All,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct Heard {
    /// The id of a track, or the name of an artist.
    pub what: String,
    pub plays: u32,
    pub seconds: u64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct Stats {
    pub seconds: u64,
    pub plays: u32,
    pub different_tracks: u32,
    pub tracks: Vec<Heard>,
    pub artists: Vec<Heard>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricsLine {
    /// Either all lines have one, in order, or none does.
    pub time_ms: Option<u64>,
    pub text: String,
}

/// Lyrics offered by the lyrics database.
#[derive(Clone, Debug, uniffi::Record)]
pub struct OfferedLyrics {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    /// Whether the lines follow the music.
    pub timed: bool,
    pub text: String,
}

/// What became of a file that was to be added.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Added {
    pub file: String,
    /// Whether it was not in the library before.
    pub new: bool,
}

/// Is told how much of a file has been sent, from 0 to 1.
#[uniffi::export(with_foreign)]
pub trait Progress: Send + Sync {
    fn sent(&self, done: f32);
}

struct Session {
    account: Account,
    catbox: Catbox,
    downloader: Downloader,
}

#[derive(uniffi::Object)]
pub struct Core {
    library: Mutex<Library>,
    /// A connection of its own, so that a slow sync does not hold up the rest.
    syncing: Mutex<Library>,
    /// The same for uploads, during which the rest has to sync.
    adding: Mutex<Library>,
    session: Mutex<Option<Arc<Session>>>,
    cache: Arc<Cache>,
    covers: PathBuf,
    endpoints: Endpoints,
}

#[uniffi::export]
impl Core {
    /// `files` is for the library and the music, `cache` for what the system may
    /// delete.
    /// A `server` other than catbox is for tests.
    #[uniffi::constructor]
    pub fn open(files: &str, cache: &str, server: Option<String>) -> Result<Arc<Self>> {
        let files = Path::new(files);
        catbox_core::account::create_private_dir(files)?;
        let covers = Path::new(cache).join("covers");
        std::fs::create_dir_all(&covers)?;
        let tracks = files.join("tracks");
        // Up to 0.3.0, music was where the system may delete it.
        let old = Path::new(cache).join("tracks");
        let moved = !old.exists() || std::fs::rename(&old, &tracks).is_ok();
        let cache = Arc::new(Cache::open(tracks)?);
        if !moved {
            // Newer versions of Android count both places apart, so that all has
            // to be copied. What fails is tried again the next time.
            let cache = cache.clone();
            std::thread::spawn(move || cache.take_over(&old));
        }
        let database = files.join("library.db");
        Ok(Arc::new(Self {
            library: Mutex::new(Library::open(&database)?),
            syncing: Mutex::new(Library::open(&database)?),
            adding: Mutex::new(Library::open(&database)?),
            session: Mutex::new(None),
            cache,
            covers,
            endpoints: server.map_or_else(Endpoints::default, |url| Endpoints::at(&url)),
        }))
    }

    /// Goes on with the code of an earlier sign-in, without the network.
    pub fn resume(&self, code: &str) -> Result<()> {
        self.start(code.parse()?)
    }

    /// Starts a new library and returns the code for other devices. Like the
    /// userhash, it is as good as a password.
    pub fn create(&self, userhash: &str) -> Result<String> {
        let userhash: catbox_core::Userhash = userhash.parse()?;
        let catbox = Catbox::new(userhash.clone(), self.endpoints.clone())?;
        let account = lock(&self.syncing).create_shared(userhash, &catbox)?;
        let code = account.pair_code();
        self.start(account)?;
        Ok(code)
    }

    /// Joins the library of another device.
    pub fn join(&self, code: &str) -> Result<()> {
        let account: Account = code.parse()?;
        let catbox = Catbox::new(account.userhash.clone(), self.endpoints.clone())?;
        lock(&self.syncing).join(&account, &catbox)?;
        self.start(account)
    }

    /// Exchanges changes with the other devices. Returns whether some came.
    pub fn sync(&self) -> Result<bool> {
        let session = self.session()?;
        let report = lock(&self.syncing).sync(&session.account, &session.catbox)?;
        Ok(report.received > 0)
    }

    pub fn has_unsynced_changes(&self) -> Result<bool> {
        Ok(lock(&self.library).has_unsynced_changes()?)
    }

    pub fn songs(&self) -> Result<Vec<Song>> {
        let library = lock(&self.library);
        let liked = library.liked()?;
        let tracks = library.tracks()?;
        let song = |track: Track| {
            let owned = |names: Vec<&str>| names.into_iter().map(str::to_owned).collect();
            Ok(Song {
                added: library.added(&track)?,
                liked: liked.contains(&track.file),
                on_device: self.cache.get(&track.file).is_some(),
                artists: owned(track.artists()),
                main_artist: track.main_artist().unwrap_or_default().to_owned(),
                genres: owned(track.genres()),
                genre: track.genre.clone().unwrap_or_default(),
                track_number: track.track_number.unwrap_or(0),
                duration_ms: track.duration_ms,
                file: track.file.into(),
                title: track.title,
                artist: track.artist.unwrap_or_default(),
                album: track.album.unwrap_or_default(),
            })
        };
        tracks.into_iter().map(song).collect()
    }

    pub fn home(&self) -> Result<Home> {
        let library = lock(&self.library);
        let tracks = library.tracks()?;
        let habits = library.habits(&tracks)?;
        drop(library);
        let list = |list| ids(&habits.pick(list, tracks.clone()));
        Ok(Home {
            history: list(OwnList::History),
            most_played: list(OwnList::MostPlayed),
            recent: list(OwnList::Recent),
            forgotten: list(OwnList::Forgotten),
            mixes: mixes::mixes(&tracks, &habits, plays::now() / (24 * 60 * 60)),
        })
    }

    pub fn stats(&self, span: Span) -> Result<Stats> {
        const SHOWN: usize = 20;
        let now = plays::now();
        let stats = lock(&self.library).stats(match span {
            Span::Month => Period::this_month(now),
            Span::Year => Period::this_year(now),
            Span::All => Period::AllTime,
        })?;
        let heard = |what: String, plays: Plays| Heard {
            what,
            plays: plays.count,
            seconds: plays.seconds,
        };
        let tracks = stats.tracks.into_iter().take(SHOWN);
        let artists = stats.artists.into_iter().take(SHOWN);
        Ok(Stats {
            seconds: stats.total.seconds,
            plays: stats.total.count,
            different_tracks: stats.different_tracks as u32,
            tracks: tracks.map(|(t, p)| heard(t.file.into(), p)).collect(),
            artists: artists.map(|(name, p)| heard(name, p)).collect(),
        })
    }

    /// The ids of what is found, with the same words as on the desktop.
    pub fn search(&self, query: &str) -> Result<Vec<String>> {
        let found = lock(&self.library).search(query)?;
        Ok(found.into_iter().map(|track| track.file.into()).collect())
    }

    pub fn set_liked(&self, files: Vec<String>, liked: bool) -> Result<()> {
        let mut library = lock(&self.library);
        for file in &files {
            library.set_liked(&name(file)?, liked)?;
        }
        Ok(())
    }

    pub fn playlists(&self) -> Result<Vec<SongList>> {
        let playlists = lock(&self.library).playlists()?;
        let session = self.session().ok();
        let page = |album: &String| Some(session.as_ref()?.catbox.album_url(album));
        let list = |playlist: Playlist| SongList {
            page: playlist.shared.as_ref().and_then(page),
            id: playlist.id,
            name: playlist.name,
            files: playlist.tracks.into_iter().map(String::from).collect(),
        };
        Ok(playlists.into_iter().map(list).collect())
    }

    /// Returns the id of the new playlist.
    pub fn create_playlist(&self, name: &str) -> Result<String> {
        Ok(lock(&self.library).create_playlist(name)?.id)
    }

    pub fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        self.edit_playlist(id, |playlist| playlist.name = name.to_owned())
    }

    /// Makes a page on catbox with what is in the playlist now, or brings it up
    /// to date. Returns its address; anyone who has it can listen.
    pub fn share_playlist(&self, id: &str) -> Result<String> {
        let session = self.session()?;
        Ok(lock(&self.syncing).share_playlist(id, &session.catbox)?)
    }

    /// Brings that page up to date, if there is one.
    pub fn refresh_page(&self, id: &str) -> Result<()> {
        let session = self.session()?;
        let mut library = lock(&self.syncing);
        let playlist = library.playlists()?.into_iter().find(|p| p.id == id);
        let Some(playlist) = playlist.filter(|p| p.shared.is_some()) else {
            return Ok(());
        };
        let mut known = false;
        for file in &playlist.tracks {
            known = known || library.track(file)?.is_some();
        }
        // Without its last song there is nothing to show; the page stays as it was.
        if known {
            library.share_playlist(id, &session.catbox)?;
        }
        Ok(())
    }

    /// The file that came from an address on another site, if it is still in
    /// the library. Sites may give other bytes each time.
    pub fn imported(&self, url: &str) -> Result<Option<String>> {
        let library = lock(&self.library);
        let file: Option<FileName> = library.setting(&format!("imported.0.{url}"))?;
        Ok(match file {
            Some(file) => library.track(&file)?.map(|t| t.file.into()),
            None => None,
        })
    }

    pub fn remember_import(&self, url: &str, file: &str) -> Result<()> {
        let name = format!("imported.0.{url}");
        Ok(lock(&self.library).set_setting(&name, &self::name(file)?)?)
    }

    /// Deletes that page.
    pub fn stop_sharing(&self, id: &str) -> Result<()> {
        let session = self.session()?;
        Ok(lock(&self.syncing).stop_sharing(id, &session.catbox)?)
    }

    /// The public address of a track.
    pub fn link(&self, file: &str) -> Result<String> {
        Ok(self.session()?.catbox.file_url(&name(file)?))
    }

    /// Changes what a track is called in the library. The title stays if the
    /// new one is empty.
    pub fn edit(
        &self,
        file: &str,
        title: &str,
        artist: &str,
        album: &str,
        genre: &str,
    ) -> Result<()> {
        let given = |text: &str| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        let mut track = self.track(file)?;
        track.title = given(title).unwrap_or(track.title);
        track.artist = given(artist);
        track.album = given(album);
        track.genre = Some(genre.trim().to_owned());
        Ok(lock(&self.library).update_track(&track)?)
    }

    /// Takes tracks out of the library on all devices. The files stay on catbox.
    pub fn remove(&self, files: Vec<String>) -> Result<()> {
        let mut library = lock(&self.library);
        for file in &files {
            library.remove_track(&name(file)?)?;
        }
        Ok(())
    }

    /// Its tracks stay in the library. If it is public, its page on catbox is
    /// deleted first.
    pub fn remove_playlist(&self, id: &str) -> Result<()> {
        // Not the connection that the lists are read with, as this may take long.
        let mut library = lock(&self.syncing);
        let playlists = library.playlists()?;
        if playlists.iter().any(|p| p.id == id && p.shared.is_some()) {
            library.stop_sharing(id, &self.session()?.catbox)?;
        }
        Ok(library.remove_playlist(id)?)
    }

    pub fn add_to_playlist(&self, id: &str, files: Vec<String>) -> Result<()> {
        let files = names(&files)?;
        self.edit_playlist(id, |playlist| {
            for file in files {
                if !playlist.tracks.contains(&file) {
                    playlist.tracks.push(file);
                }
            }
        })
    }

    pub fn remove_from_playlist(&self, id: &str, files: Vec<String>) -> Result<()> {
        let files = names(&files)?;
        self.edit_playlist(id, |playlist| {
            playlist.tracks.retain(|t| !files.contains(t))
        })
    }

    /// Puts a track before another one, or at the end.
    pub fn move_in_playlist(&self, id: &str, file: &str, before: Option<String>) -> Result<()> {
        let file = name(file)?;
        let before = before.as_deref().map(name).transpose()?;
        self.edit_playlist(id, |playlist| {
            if before.as_ref() == Some(&file) || !playlist.tracks.contains(&file) {
                return;
            }
            playlist.tracks.retain(|t| *t != file);
            let place = playlist
                .tracks
                .iter()
                .position(|t| Some(t) == before.as_ref());
            let place = place.unwrap_or(playlist.tracks.len());
            playlist.tracks.insert(place, file);
        })
    }

    /// Uploads a file and adds it to the library. Without tags it is called like
    /// the file. The file is also kept
    /// to be played, as long as all those kept take up no more than `max_bytes`.
    pub fn add(&self, path: &str, max_bytes: u64, progress: Arc<dyn Progress>) -> Result<Added> {
        let session = self.session()?;
        let path = Path::new(path);
        // In whole percents, so that the screen is not drawn for each piece.
        let last = AtomicU32::new(u32::MAX);
        let watch = move |done: f32| {
            let percent = (done * 100.0) as u32;
            if last.swap(percent, Ordering::Relaxed) != percent {
                progress.sent(done);
            }
        };
        let outcome = lock(&self.adding).upload_watched(path, &session.catbox, watch)?;
        if let AddOutcome::Added(track) = &outcome {
            // Without the copy the track is simply downloaded later.
            let _ = self.cache.add_local(path, track, max_bytes);
        }
        Ok(match outcome {
            AddOutcome::Added(track) => Added {
                file: track.file.into(),
                new: true,
            },
            AddOutcome::AlreadyThere(track) => Added {
                file: track.file.into(),
                new: false,
            },
        })
    }

    /// Counts towards the statistics, which all devices share.
    pub fn add_listening(&self, file: &str, heard_ms: u64, counted: bool) -> Result<()> {
        let heard = Duration::from_millis(heard_ms);
        Ok(lock(&self.library).add_listening(&name(file)?, heard, counted, plays::now())?)
    }

    /// Opens a track to play it, downloading it on the way if needed.
    pub fn play(&self, file: &str) -> Result<Arc<Sound>> {
        let track = self.track(file)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let downloader = &self.session()?.downloader;
        let reader = downloader.open(&track, cancel.clone())?;
        Ok(Arc::new(Sound {
            length: reader.byte_len(),
            reader: Mutex::new(reader),
            cancel,
        }))
    }

    /// Downloads a track that is likely to be next.
    pub fn prefetch(&self, file: &str) -> Result<()> {
        self.session()?.downloader.prefetch(&self.track(file)?);
        Ok(())
    }

    /// The songs that would not play without a network, liked ones first.
    pub fn missing(&self) -> Result<Vec<Missing>> {
        let library = lock(&self.library);
        let liked = library.liked()?;
        let mut tracks = library.tracks()?;
        drop(library);
        tracks.retain(|track| self.cache.get(&track.file).is_none());
        tracks.sort_by_key(|track| !liked.contains(&track.file));
        let missing = |track: Track| Missing {
            size: track.size,
            file: track.file.into(),
        };
        Ok(tracks.into_iter().map(missing).collect())
    }

    /// What is in any of these playlists, in their order. Those that are gone
    /// count as empty.
    pub fn kept(&self, lists: Vec<String>) -> Result<Kept> {
        let library = lock(&self.library);
        let playlists = library.playlists()?;
        let tracks = library.tracks()?;
        drop(library);
        let mut tracks: HashMap<_, _> = tracks.into_iter().map(|t| (t.file.clone(), t)).collect();
        let mut kept = Kept {
            files: Vec::new(),
            missing: Vec::new(),
            bytes: 0,
        };
        for playlist in playlists.iter().filter(|p| lists.contains(&p.id)) {
            for file in &playlist.tracks {
                // Taken out, as another playlist may have it too.
                let Some(track) = tracks.remove(file) else {
                    continue;
                };
                kept.files.push(file.to_string());
                if self.cache.get(file).is_some() {
                    kept.bytes += track.size;
                } else {
                    kept.missing.push(Missing {
                        file: file.to_string(),
                        size: track.size,
                    });
                }
            }
        }
        Ok(kept)
    }

    /// Deletes downloaded songs, but not those on their way.
    pub fn forget(&self, files: Vec<String>) -> Result<()> {
        let session = self.session().ok();
        let running: Vec<_> = session
            .iter()
            .flat_map(|s| s.downloader.running())
            .collect();
        for file in names(&files)?.iter().filter(|f| !running.contains(f)) {
            self.cache.remove(file)?;
        }
        Ok(())
    }

    /// Gets a song to have it without a network.
    pub fn download(&self, file: &str) -> Result<Arc<Download>> {
        Ok(Arc::new(Download {
            track: self.track(file)?,
            downloader: self.session()?.downloader.clone(),
            cancel: AtomicBool::new(false),
        }))
    }

    /// Deletes downloaded songs that are no longer in the library.
    pub fn forget_removed(&self) -> Result<()> {
        Ok(self.cache.keep_only(|| {
            let tracks = lock(&self.library).tracks()?;
            Ok(tracks.into_iter().map(|track| track.file).collect())
        })?)
    }

    /// The latest version of the player if it is newer than `current`.
    pub fn newer_version(&self, current: &str) -> Result<Option<String>> {
        let latest = releases::latest()?.filter(|latest| latest.is_newer_than(current));
        Ok(latest.map(|latest| latest.version().to_owned()))
    }

    /// How much the downloaded tracks take up.
    pub fn cache_used(&self) -> Result<u64> {
        Ok(self.cache.used()?)
    }

    /// Deletes the tracks not played for the longest time, but not `keep`,
    /// until the others take up no more than `max_bytes`.
    pub fn trim_cache(&self, max_bytes: u64, keep: Vec<String>) -> Result<()> {
        let keep: Vec<_> = keep.iter().filter_map(|file| file.parse().ok()).collect();
        if max_bytes == 0 {
            // With what has come only in part, unless it is still coming.
            let session = self.session().ok();
            return Ok(self.cache.keep_only(|| {
                let running = session.iter().flat_map(|s| s.downloader.running());
                Ok(keep.into_iter().chain(running).collect())
            })?);
        }
        Ok(self.cache.trim(max_bytes, &keep)?)
    }

    /// Path of a picture for a track, fetched if needed.
    pub fn cover(&self, file: &str) -> Result<Option<String>> {
        let track = self.track(file)?;
        if let Some(known) = covers::known(&self.covers, &track) {
            return Ok(known.map(path_text));
        }
        let embedded = self.session()?.downloader.peek(&track)?;
        let kept = covers::keep(&self.covers, &track, embedded.cover)?;
        Ok(kept.map(path_text))
    }

    /// From the library, from the file, and then, if `online`, from the
    /// lyrics database, as on the desktop.
    pub fn lyrics(&self, file: &str, online: bool) -> Result<Vec<LyricsLine>> {
        let track = self.track(file)?;
        let kept = lock(&self.library).lyrics(&track.file)?;
        let text = match kept {
            Some(text) => Some(text),
            None => self.session()?.downloader.peek(&track)?.lyrics,
        };
        let text = match text {
            None if online => {
                let found = Finder::new()?.find(&track)?.map(|found| found.text);
                if let Some(text) = &found {
                    lock(&self.library).set_lyrics(&track.file, Some(text))?;
                }
                found
            }
            text => text,
        };
        let line = |line: lyrics::Line| LyricsLine {
            time_ms: line.time.map(|time| time.as_millis() as u64),
            text: line.text,
        };
        let lines = lyrics::parse(&text.unwrap_or_default());
        Ok(lines.into_iter().map(line).collect())
    }

    /// Asks the lyrics database, which is told these words only.
    pub fn find_lyrics(&self, query: &str) -> Result<Vec<OfferedLyrics>> {
        let found = Finder::new()?.search(query)?;
        let offer = |found: lyrics::Found| OfferedLyrics {
            title: found.title,
            artist: found.artist,
            album: found.album,
            duration_ms: (found.seconds * 1000.0) as u64,
            timed: found.synced,
            text: found.text,
        };
        Ok(found.into_iter().map(offer).collect())
    }

    /// Lyrics that were added to a track, not those in its file.
    pub fn has_added_lyrics(&self, file: &str) -> Result<bool> {
        Ok(lock(&self.library).lyrics(&name(file)?)?.is_some())
    }

    /// Nothing takes back what was added.
    pub fn set_lyrics(&self, file: &str, text: Option<String>) -> Result<()> {
        Ok(lock(&self.library).set_lyrics(&name(file)?, text.as_deref())?)
    }
}

impl Core {
    fn start(&self, account: Account) -> Result<()> {
        let catbox = Catbox::new(account.userhash.clone(), self.endpoints.clone())?;
        let downloader = Downloader::new(catbox.clone(), self.cache.clone());
        *lock(&self.session) = Some(Arc::new(Session {
            account,
            catbox,
            downloader,
        }));
        Ok(())
    }

    fn session(&self) -> Result<Arc<Session>> {
        lock(&self.session).clone().ok_or(Failure::SignedOut)
    }

    fn track(&self, file: &str) -> Result<Track> {
        let track = lock(&self.library).track(&name(file)?)?;
        track.ok_or_else(|| Failure::Unknown(file.to_owned()))
    }

    fn edit_playlist(&self, id: &str, edit: impl FnOnce(&mut Playlist)) -> Result<()> {
        match lock(&self.library).edit_playlist(id, edit)? {
            true => Ok(()),
            false => Err(Failure::Unknown("the playlist".into())),
        }
    }
}

/// A track as a stream of bytes, complete or still arriving.
#[derive(uniffi::Object)]
pub struct Sound {
    reader: Mutex<TrackReader>,
    length: u64,
    cancel: Arc<AtomicBool>,
}

/// The address and port of a stranger's proxy that reaches YouTube. Finding one
/// takes up to a minute. Only for encrypted connections.
#[uniffi::export]
pub fn free_proxy() -> Result<String> {
    Ok(catbox_core::proxies::FREE.get(&AtomicBool::new(false))?)
}

/// Says that it does not work any more.
#[uniffi::export]
pub fn give_up_proxy(address: &str) {
    catbox_core::proxies::FREE.give_up(address);
}

#[uniffi::export]
impl Sound {
    pub fn length(&self) -> u64 {
        self.length
    }

    /// Up to `size` bytes from `position` on, waiting for them if needed.
    /// Nothing at the end of the track.
    pub fn read(&self, position: u64, size: u32) -> Result<Vec<u8>> {
        let mut reader = lock(&self.reader);
        reader.seek(SeekFrom::Start(position))?;
        let mut bytes = vec![0; size as usize];
        let n = reader.read(&mut bytes)?;
        bytes.truncate(n);
        Ok(bytes)
    }

    /// Makes a `read` that waits fail, from any thread.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// A song on its way to this device.
#[derive(uniffi::Object)]
pub struct Download {
    track: Track,
    downloader: Downloader,
    cancel: AtomicBool,
}

#[uniffi::export]
impl Download {
    /// Returns when the song is there. What is played goes first.
    pub fn finish(&self) -> Result<()> {
        Ok(self.downloader.fetch(&self.track, &self.cancel)?)
    }

    /// Makes `finish` fail, from any thread. What has come is kept.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn name(file: &str) -> Result<FileName> {
    Ok(file.parse()?)
}

fn names(files: &[String]) -> Result<Vec<FileName>> {
    files.iter().map(|file| name(file)).collect()
}

fn ids(tracks: &[Track]) -> Vec<String> {
    tracks.iter().map(|t| t.file.to_string()).collect()
}

/// FNV-1a, which stays the same from version to version, unlike std's hasher.
fn hash(text: &str) -> u64 {
    hash_bytes(text.as_bytes())
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn path_text(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// A panic elsewhere leaves nothing half done here, as SQLite sees to that.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;
