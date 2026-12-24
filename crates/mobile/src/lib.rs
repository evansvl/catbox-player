//! The shared core as the Android player sees it. Calls block, so Kotlin makes
//! them off the main thread.
#![allow(unsafe_code)]

mod covers;
mod mixes;

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use catbox_core::cache::Cache;
use catbox_core::lyrics::{self, Finder};
use catbox_core::{
    Account, Catbox, Downloader, Endpoints, FileName, Library, OwnList, Period, Playlist, Plays,
    Track, TrackReader, plays, releases,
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
    pub track_number: u32,
    pub duration_ms: u64,
    /// When it was added, in seconds since 1970.
    pub added: i64,
    pub liked: bool,
    /// Whether it plays without a network.
    pub on_device: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct SongList {
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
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
    session: Mutex<Option<Arc<Session>>>,
    cache: Arc<Cache>,
    covers: PathBuf,
    endpoints: Endpoints,
}

#[uniffi::export]
impl Core {
    /// `files` is for the library, `cache` for what can be downloaded again.
    /// A `server` other than catbox is for tests.
    #[uniffi::constructor]
    pub fn open(files: &str, cache: &str, server: Option<String>) -> Result<Arc<Self>> {
        let files = Path::new(files);
        catbox_core::account::create_private_dir(files)?;
        let covers = Path::new(cache).join("covers");
        std::fs::create_dir_all(&covers)?;
        let database = files.join("library.db");
        Ok(Arc::new(Self {
            library: Mutex::new(Library::open(&database)?),
            syncing: Mutex::new(Library::open(&database)?),
            session: Mutex::new(None),
            cache: Arc::new(Cache::open(Path::new(cache).join("tracks"))?),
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

    pub fn set_liked(&self, file: &str, liked: bool) -> Result<()> {
        Ok(lock(&self.library).set_liked(&name(file)?, liked)?)
    }

    pub fn playlists(&self) -> Result<Vec<SongList>> {
        let playlists = lock(&self.library).playlists()?;
        let list = |playlist: Playlist| SongList {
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

    pub fn add_to_playlist(&self, id: &str, file: &str) -> Result<()> {
        let file = name(file)?;
        self.edit_playlist(id, |playlist| {
            if !playlist.tracks.contains(&file) {
                playlist.tracks.push(file);
            }
        })
    }

    pub fn remove_from_playlist(&self, id: &str, file: &str) -> Result<()> {
        let file = name(file)?;
        self.edit_playlist(id, |playlist| playlist.tracks.retain(|t| *t != file))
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
        let mut library = lock(&self.library);
        let mut playlists = library.playlists()?;
        let playlist = playlists.iter_mut().find(|playlist| playlist.id == id);
        let playlist = playlist.ok_or_else(|| Failure::Unknown("the playlist".into()))?;
        edit(playlist);
        Ok(library.save_playlist(playlist)?)
    }
}

/// A track as a stream of bytes, complete or still arriving.
#[derive(uniffi::Object)]
pub struct Sound {
    reader: Mutex<TrackReader>,
    length: u64,
    cancel: Arc<AtomicBool>,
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

fn name(file: &str) -> Result<FileName> {
    Ok(file.parse()?)
}

fn ids(tracks: &[Track]) -> Vec<String> {
    tracks.iter().map(|t| t.file.to_string()).collect()
}

/// FNV-1a, which stays the same from version to version, unlike std's hasher.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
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
