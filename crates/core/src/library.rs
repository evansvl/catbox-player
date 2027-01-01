use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::account::{Account, Userhash};
use crate::cache::Cache;
use crate::crypto::Cipher;
use crate::media::{Tags, audio_extension, hash_file, read_tags};
use crate::store::{LIKE, LOUDNESS, LYRICS, PLAYLIST, Store, TRACK, random_id};
use crate::sync::{self, AlbumStorage, SyncReport};
use crate::{Catbox, Error, FileName, Loudness, Playlist, Result, Track};

/// Longer files are not lyrics.
const MAX_LYRICS: u64 = 256 * 1024;

/// Files in one album.
const MAX_SHARED: usize = 500;
/// Of the description of an album, in characters.
const MAX_TRACK_LIST: usize = 1000;

/// The music library of one device.
pub struct Library {
    pub(crate) store: Store,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AddOutcome {
    Added(Track),
    /// The same file is already in the library; nothing was uploaded.
    AlreadyThere(Track),
}

impl Library {
    pub fn open(database: &Path) -> Result<Self> {
        Ok(Self {
            store: Store::open(database)?,
        })
    }

    /// Starts a new shared library and returns the account to pair others with.
    pub fn create_shared(&mut self, userhash: Userhash, catbox: &Catbox) -> Result<Account> {
        let album = sync::create(&mut self.store, &Cipher::new(&userhash), catbox)?;
        Ok(Account { userhash, album })
    }

    /// Joins a library created on another device, merging both.
    pub fn join(&mut self, account: &Account, catbox: &Catbox) -> Result<SyncReport> {
        sync::join(&mut self.store, account, catbox)
    }

    pub fn sync(&mut self, account: &Account, catbox: &Catbox) -> Result<SyncReport> {
        sync::sync(
            &mut self.store,
            &Cipher::new(&account.userhash),
            &AlbumStorage::new(catbox, &account.album),
        )
    }

    /// A preference of this device; never synced.
    pub fn setting<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Result<Option<T>> {
        self.store.meta(&format!("setting.{name}"))
    }

    pub fn set_setting(&self, name: &str, value: &impl Serialize) -> Result<()> {
        self.store.set_meta(&format!("setting.{name}"), value)
    }

    pub fn has_unsynced_changes(&self) -> Result<bool> {
        self.store.has_unpublished_changes()
    }

    /// Uploads an audio file and adds it to the library, together with lyrics
    /// from an `.lrc` file of the same name if there is one.
    pub fn upload(&mut self, path: &Path, catbox: &Catbox) -> Result<AddOutcome> {
        self.upload_watched(path, catbox, |_| {})
    }

    /// Like [`upload`](Self::upload), and tells `progress` how much of the file
    /// has been sent, from 0 to 1.
    pub fn upload_watched(
        &mut self,
        path: &Path,
        catbox: &Catbox,
        progress: impl Fn(f32) + Send + 'static,
    ) -> Result<AddOutcome> {
        let extension = audio_extension(path)
            .ok_or_else(|| Error::Invalid(format!("{}: not an audio file", path.display())))?;
        // Reading tags first also catches files that are not really audio.
        let tags = read_tags(path)?;
        let (sha256, size) = hash_file(path)?;
        if let Some(track) = self.find_by_hash(&sha256)? {
            return Ok(AddOutcome::AlreadyThere(track));
        }
        // The original name could be private; catbox only needs the extension.
        let file = catbox.upload_path(path, &format!("track.{extension}"), progress)?;
        let fallback = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        let outcome = self.add(file, fallback, tags, sha256, size)?;
        if let (AddOutcome::Added(track), Some(lyrics)) = (&outcome, lyrics_beside(path)) {
            self.set_lyrics(&track.file, Some(&lyrics))?;
        }
        Ok(outcome)
    }

    /// Adds a file that is already on catbox.
    pub fn import(
        &mut self,
        file: &FileName,
        catbox: &Catbox,
        cache: &Cache,
    ) -> Result<AddOutcome> {
        if let Some(track) = self.track(file)? {
            return Ok(AddOutcome::AlreadyThere(track));
        }
        if audio_extension(Path::new(file.as_str())).is_none() {
            return Err(Error::Invalid(format!("{file}: not an audio file")));
        }
        let path = cache.fetch_unverified(catbox, file)?;
        let tags = read_tags(&path)?;
        let (sha256, size) = hash_file(&path)?;
        if let Some(track) = self.find_by_hash(&sha256)? {
            cache.remove(file)?;
            return Ok(AddOutcome::AlreadyThere(track));
        }
        self.add(file.clone(), None, tags, sha256, size)
    }

    fn add(
        &mut self,
        file: FileName,
        fallback_title: Option<String>,
        tags: Tags,
        sha256: String,
        size: u64,
    ) -> Result<AddOutcome> {
        let track = Track {
            title: tags
                .title
                .or(fallback_title)
                .unwrap_or_else(|| file.to_string()),
            file,
            artist: tags.artist,
            album: tags.album,
            // Known now, even if there is none.
            genre: Some(tags.genre.unwrap_or_default()),
            track_number: tags.track_number,
            disc_number: tags.disc_number,
            duration_ms: tags.duration_ms,
            size,
            sha256,
            added: Some(crate::plays::now()),
            extra: Default::default(),
        };
        self.store.put(TRACK, track.file.as_str(), Some(&track))?;
        Ok(AddOutcome::Added(track))
    }

    /// All tracks by artist, album, disc, number and title. A record this
    /// version cannot read is left out but kept in the database.
    pub fn tracks(&self) -> Result<Vec<Track>> {
        let mut tracks: Vec<Track> = self
            .store
            .all(TRACK)?
            .iter()
            .filter_map(|(id, json)| parse_track(id, json))
            .collect();
        tracks.sort_by_cached_key(|t| {
            (
                t.main_artist().map(str::to_lowercase),
                t.album.as_deref().map(str::to_lowercase),
                t.disc_number,
                t.track_number,
                t.title.to_lowercase(),
                t.file.clone(),
            )
        });
        Ok(tracks)
    }

    /// Tracks that match a search; see [`Track::matches`].
    pub fn search(&self, query: &str) -> Result<Vec<Track>> {
        let mut tracks = self.tracks()?;
        tracks.retain(|t| t.matches(query));
        Ok(tracks)
    }

    pub fn track(&self, file: &FileName) -> Result<Option<Track>> {
        let json = self.store.get(TRACK, file.as_str())?;
        Ok(json.and_then(|json| parse_track(file.as_str(), &json)))
    }

    fn find_by_hash(&self, sha256: &str) -> Result<Option<Track>> {
        Ok(self.tracks()?.into_iter().find(|t| t.sha256 == sha256))
    }

    /// Saves edited tags.
    pub fn update_track(&mut self, track: &Track) -> Result<()> {
        self.require(&track.file)?;
        // An edit changes the time of the record, which stands for it otherwise.
        let track = Track {
            added: Some(self.added(track)?),
            ..track.clone()
        };
        self.store.put(TRACK, track.file.as_str(), Some(&track))
    }

    /// When a track was added, in seconds since 1970. Older versions did not
    /// write that down; the last change is the best guess then.
    pub fn added(&self, track: &Track) -> Result<i64> {
        if let Some(added) = track.added {
            return Ok(added);
        }
        let changed = self.store.changed_at(TRACK, track.file.as_str())?;
        Ok(changed.unwrap_or_default() / 1000)
    }

    /// Removes a track from the library on all devices. The file stays on
    /// catbox; see [`Catbox::delete_file`].
    pub fn remove_track(&mut self, file: &FileName) -> Result<()> {
        self.require(file)?;
        self.store.put(TRACK, file.as_str(), None::<&Track>)?;
        self.store
            .put(LYRICS, file.as_str(), None::<&str>.as_ref())?;
        self.store.put(LOUDNESS, file.as_str(), None::<&Loudness>)?;
        self.set_liked_record(file, false)
    }

    /// Lyrics added to a track. Those inside the audio file are not here; see
    /// [`read_embedded`](crate::media::read_embedded).
    pub fn lyrics(&self, file: &FileName) -> Result<Option<String>> {
        let json = self.store.get(LYRICS, file.as_str())?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// Lyrics go to the other devices with the rest of the library.
    pub fn set_lyrics(&mut self, file: &FileName, lyrics: Option<&str>) -> Result<()> {
        self.require(file)?;
        self.store.put(LYRICS, file.as_str(), lyrics.as_ref())
    }

    /// What is known about how loud tracks are.
    pub fn loudness(&self) -> Result<HashMap<FileName, Loudness>> {
        let records = self.store.all(LOUDNESS)?;
        let known = records.iter().filter_map(|(id, json)| {
            let loudness = serde_json::from_str(json).ok()?;
            Some((id.parse().ok()?, loudness))
        });
        Ok(known.collect())
    }

    /// Goes to the other devices, so that each track is measured once.
    pub fn set_loudness(&mut self, file: &FileName, loudness: &Loudness) -> Result<()> {
        self.require(file)?;
        self.store.put(LOUDNESS, file.as_str(), Some(loudness))
    }

    pub fn set_liked(&mut self, file: &FileName, liked: bool) -> Result<()> {
        self.require(file)?;
        self.set_liked_record(file, liked)
    }

    fn set_liked_record(&mut self, file: &FileName, liked: bool) -> Result<()> {
        self.store.put(LIKE, file.as_str(), liked.then_some(&true))
    }

    pub fn is_liked(&self, file: &FileName) -> Result<bool> {
        Ok(self.store.get(LIKE, file.as_str())?.is_some())
    }

    pub fn liked(&self) -> Result<HashSet<FileName>> {
        let liked = self.store.all(LIKE)?;
        Ok(liked.iter().filter_map(|(id, _)| id.parse().ok()).collect())
    }

    pub fn create_playlist(&mut self, name: &str) -> Result<Playlist> {
        let playlist = Playlist {
            id: random_id(),
            name: name.to_owned(),
            tracks: Vec::new(),
            shared: None,
            extra: Default::default(),
        };
        self.save_playlist(&playlist)?;
        Ok(playlist)
    }

    /// Stores name and order as a whole: if two devices edit one playlist
    /// before syncing, the later edit wins.
    pub fn save_playlist(&mut self, playlist: &Playlist) -> Result<()> {
        self.store.put(PLAYLIST, &playlist.id, Some(playlist))
    }

    /// Changes a playlist as it is now. Returns whether it is there.
    pub fn edit_playlist(&mut self, id: &str, edit: impl FnOnce(&mut Playlist)) -> Result<bool> {
        self.store.edit(PLAYLIST, id, edit)
    }

    pub fn remove_playlist(&mut self, id: &str) -> Result<()> {
        self.store.put(PLAYLIST, id, None::<&Playlist>)
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut playlists: Vec<Playlist> = self
            .store
            .all(PLAYLIST)?
            .into_iter()
            .filter_map(|(id, json)| {
                let playlist: Playlist = serde_json::from_str(&json).ok()?;
                Some(Playlist { id, ..playlist })
            })
            .collect();
        playlists.sort_by_cached_key(|p| (p.name.to_lowercase(), p.id.clone()));
        Ok(playlists)
    }

    /// Puts the current state of a playlist into a public album, which is made
    /// the first time, and returns its address. Anyone who has it can listen.
    pub fn share_playlist(&mut self, id: &str, catbox: &Catbox) -> Result<String> {
        let missing = || Error::Invalid("the playlist is gone".into());
        let find = |p: &Playlist| p.id == id;
        let playlist = self
            .playlists()?
            .into_iter()
            .find(find)
            .ok_or_else(missing)?;
        let mut tracks = Vec::new();
        for file in &playlist.tracks {
            tracks.extend(self.track(file)?);
        }
        if tracks.is_empty() {
            return Err(Error::Invalid("the playlist is empty".into()));
        }
        if tracks.len() > MAX_SHARED {
            let error = format!("catbox takes at most {MAX_SHARED} tracks in an album");
            return Err(Error::Invalid(error));
        }
        let files: Vec<FileName> = tracks.iter().map(|t| t.file.clone()).collect();
        let list = track_list(&tracks);
        if let Some(album) = &playlist.shared {
            match catbox.edit_album(album, &playlist.name, &list, &files) {
                Ok(()) => return Ok(catbox.album_url(album)),
                // It was deleted, so make another.
                Err(Error::Rejected { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        let album = catbox.create_album(&playlist.name, &list, &files)?;
        let url = catbox.album_url(&album);
        // It may have been changed or deleted while catbox was at it.
        if !self.edit_playlist(id, |p| p.shared = Some(album.clone()))? {
            let _ = catbox.delete_album(&album);
            return Err(missing());
        }
        Ok(url)
    }

    /// Deletes the public album of a playlist. Its tracks stay on catbox.
    pub fn stop_sharing(&mut self, id: &str, catbox: &Catbox) -> Result<()> {
        let playlist = self.playlists()?.into_iter().find(|p| p.id == id);
        if let Some(album) = playlist.and_then(|p| p.shared) {
            match catbox.delete_album(&album) {
                // Gone already.
                Ok(()) | Err(Error::Rejected { .. }) => {}
                Err(error) => return Err(error),
            }
            self.edit_playlist(id, |p| p.shared = None)?;
        }
        Ok(())
    }

    fn require(&self, file: &FileName) -> Result<()> {
        match self.track(file)? {
            Some(_) => Ok(()),
            None => Err(Error::Invalid(format!("{file} is not in the library"))),
        }
    }
}

fn lyrics_beside(path: &Path) -> Option<String> {
    let path = path.with_extension("lrc");
    let size = std::fs::metadata(&path).ok()?.len();
    let bytes = (size <= MAX_LYRICS).then(|| std::fs::read(&path).ok())??;
    let text = String::from_utf8(bytes).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Names of tracks for the page of an album, which only shows those of files.
fn track_list(tracks: &[Track]) -> String {
    let mut list = String::new();
    for (i, track) in tracks.iter().enumerate() {
        let artist = track.artist.as_deref().map(|a| format!("{a} – "));
        let artist = artist.unwrap_or_default();
        let line = format!("{}. {artist}{}\n", i + 1, track.title);
        if list.chars().count() + line.chars().count() > MAX_TRACK_LIST {
            list.push('…');
            break;
        }
        list += &line;
    }
    list.trim_end().to_owned()
}

fn parse_track(id: &str, json: &str) -> Option<Track> {
    let track: Track = serde_json::from_str(json).ok()?;
    (track.file.as_str() == id).then_some(track)
}
