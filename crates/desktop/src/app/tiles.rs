//! Albums, artists and genres with their covers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

use catbox_core::same_name;
use slint::Model;

use super::*;
use crate::TileRow;

const COVER_SIZE: u32 = 256;
/// Covers looked for at the same time.
const FINDERS: usize = 6;

/// One album, or everything by one artist or in one genre.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Album(Option<String>, String),
    Artist(String),
    Genre(String),
}

impl Group {
    pub(super) fn contains(&self, track: &Track) -> bool {
        match self {
            Self::Album(artist, album) => {
                track.album.as_ref() == Some(album) && track.main_artist() == artist.as_deref()
            }
            Self::Artist(artist) => track.artists().iter().any(|a| same_name(a, artist)),
            Self::Genre(genre) => track.genres().iter().any(|g| same_name(g, genre)),
        }
    }

    /// Those a track belongs to: many, if several artists made it.
    fn of(track: &Track, kind: View) -> Vec<Self> {
        let names = |names: Vec<&str>, group: fn(String) -> Self| {
            names.into_iter().map(|n| group(n.to_owned())).collect()
        };
        match kind {
            View::Artists => names(track.artists(), Self::Artist),
            View::Genres => names(track.genres(), Self::Genre),
            _ => {
                let artist = track.main_artist().map(str::to_owned);
                let album = track.album.clone();
                album.map(|a| Self::Album(artist, a)).into_iter().collect()
            }
        }
    }

    /// The list it is in.
    fn kind(&self) -> View {
        match self {
            Self::Album(..) => View::Albums,
            Self::Artist(_) => View::Artists,
            Self::Genre(_) => View::Genres,
        }
    }

    /// Artists and genres are the same in any letters.
    fn key(&self) -> Self {
        match self {
            Self::Album(..) => self.clone(),
            Self::Artist(name) => Self::Artist(name.to_lowercase()),
            Self::Genre(name) => Self::Genre(name.to_lowercase()),
        }
    }

    pub(super) fn title(&self) -> &str {
        match self {
            Self::Album(_, name) | Self::Artist(name) | Self::Genre(name) => name,
        }
    }
}

pub(super) struct Tile {
    group: Group,
    /// Its tracks in order; the first that has a cover lends it.
    tracks: Vec<Track>,
}

/// Albums in the order their first tracks have, the others by name.
fn tiles(tracks: &[Track], kind: View) -> Vec<Tile> {
    let mut tiles: Vec<Tile> = Vec::new();
    let mut places = HashMap::new();
    for track in tracks {
        for group in Group::of(track, kind) {
            let place = *places.entry(group.key()).or_insert_with(|| {
                tiles.push(Tile {
                    group,
                    tracks: Vec::new(),
                });
                tiles.len() - 1
            });
            tiles[place].tracks.push(track.clone());
        }
    }
    if kind != View::Albums {
        tiles.sort_by_cached_key(|tile| tile.group.title().to_lowercase());
    }
    tiles
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn row(tile: &Tile) -> TileRow {
    let tracks = count(tile.tracks.len(), "track", "tracks");
    let details = match &tile.group {
        Group::Album(Some(main), _) => {
            // All of them may be by the same two.
            let first = tile.tracks[0].artist.as_deref().unwrap_or(main);
            let same = tile
                .tracks
                .iter()
                .all(|t| t.artist.as_deref() == Some(first));
            format!("{} · {tracks}", if same { first } else { main })
        }
        Group::Album(None, _) => tracks,
        Group::Artist(_) | Group::Genre(_) => {
            let albums: HashSet<_> = tile
                .tracks
                .iter()
                .filter_map(|t| t.album.as_ref())
                .collect();
            match albums.len() {
                0 => tracks,
                n => format!("{} · {tracks}", count(n, "album", "albums")),
            }
        }
    };
    TileRow {
        title: tile.group.title().into(),
        details: details.into(),
        cover: Image::default(),
    }
}

impl App {
    /// Shows a grid of albums, artists or genres that match the search.
    pub(super) fn show_tiles(&self, tracks: Vec<Track>) {
        let kind = self.ui.get_view();
        let tiles = tiles(&tracks, kind);
        let (one, many) = match kind {
            View::Artists => ("artist", "artists"),
            View::Genres => ("genre", "genres"),
            _ => ("album", "albums"),
        };
        let summary = count(tiles.len(), one, many);
        self.ui.set_summary(summary.into());
        let covers = self.covers.borrow();
        let mut wanted = Vec::new();
        let rows: Vec<_> = tiles
            .iter()
            .map(|tile| {
                let mut row = row(tile);
                match covers.get(&tile.group) {
                    Some(cover) => row.cover = cover.clone(),
                    None => wanted.push((tile.group.clone(), tile.tracks.clone())),
                }
                row
            })
            .collect();
        drop(covers);
        self.ui.set_tiles(ModelRc::new(VecModel::from(rows)));
        *self.tiles.borrow_mut() = tiles;
        self.ask_for_covers(wanted);
    }

    pub(super) fn open_tile(&self, index: usize) {
        let opened = self.tiles.borrow().get(index).map(|tile| {
            let mut row = row(tile);
            let covers = self.covers.borrow();
            row.cover = covers.get(&tile.group).cloned().unwrap_or_default();
            (tile.group.clone(), row)
        });
        if let Some((group, row)) = opened {
            self.open_group(group, row);
        }
    }

    /// The albums or artists that a track belongs to.
    pub(super) fn groups_of(&self, file: &str, kind: View) -> Vec<Group> {
        let tracks = self.library.borrow().tracks().unwrap_or_default();
        let track = tracks.iter().find(|t| t.file.as_str() == file);
        track.map_or_else(Vec::new, |track| Group::of(track, kind))
    }

    /// Opens one of them, from anywhere.
    pub(super) fn visit(&self, file: &str, kind: View, index: usize) {
        let Some(group) = self.groups_of(file, kind).into_iter().nth(index) else {
            return;
        };
        let mut all = self.library.borrow().tracks().unwrap_or_default();
        sort(&mut all, self.ui.get_sort(), self.ui.get_sort_descending());
        let same = |tile: &Tile| tile.group.key() == group.key();
        let Some(tile) = tiles(&all, kind).into_iter().find(same) else {
            return;
        };
        let mut row = row(&tile);
        let cover = self.covers.borrow().get(&tile.group).cloned();
        let wanted = cover.is_none();
        row.cover = cover.unwrap_or_default();
        self.ui.invoke_close_search();
        self.open_group(tile.group.clone(), row);
        if wanted {
            self.ask_for_covers(vec![(tile.group, tile.tracks)]);
        }
    }

    fn open_group(&self, group: Group, row: TileRow) {
        self.ui.set_group_kind(group.kind());
        self.ui.set_group(row);
        *self.group.borrow_mut() = Some(group);
        self.ui.invoke_show(View::Group, "".into());
    }

    fn ask_for_covers(&self, wanted: Vec<(Group, Vec<Track>)>) {
        let downloader = self.playback.borrow().downloader.clone();
        if let Some(downloader) = downloader {
            self.cover_jobs.replace(downloader, wanted);
        }
    }

    fn on_cover(&self, group: Group, cover: SharedPixelBuffer<Rgba8Pixel>) {
        let cover = Image::from_rgba8(cover);
        let place = self.tiles.borrow().iter().position(|t| t.group == group);
        if self.group.borrow().as_ref() == Some(&group) {
            let mut row = self.ui.get_group();
            row.cover = cover.clone();
            self.ui.set_group(row);
        }
        let rows = self.ui.get_tiles();
        if let Some(place) = place
            && let Some(mut row) = rows.row_data(place)
        {
            row.cover = cover.clone();
            rows.set_row_data(place, row);
        }
        self.covers.borrow_mut().insert(group, cover);
    }
}

/// Covers to find. A new list takes the place of the old one.
#[derive(Default)]
pub(super) struct CoverJobs {
    state: Mutex<Wanted>,
    changed: Condvar,
}

#[derive(Default)]
struct Wanted {
    downloader: Option<Downloader>,
    waiting: VecDeque<(Group, Vec<Track>)>,
    /// Being looked for right now.
    busy: HashSet<Group>,
}

impl CoverJobs {
    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn replace(&self, downloader: Downloader, wanted: Vec<(Group, Vec<Track>)>) {
        let mut state = self.lock();
        state.downloader = Some(downloader);
        state.waiting = wanted.into();
        state.waiting = std::mem::take(&mut state.waiting)
            .into_iter()
            .filter(|(group, _)| !state.busy.contains(group))
            .collect();
        drop(state);
        self.changed.notify_all();
    }

    fn next(&self) -> (Downloader, Group, Vec<Track>) {
        let mut state = self.lock();
        loop {
            if let Some(downloader) = state.downloader.clone()
                && let Some((group, tracks)) = state.waiting.pop_front()
            {
                state.busy.insert(group.clone());
                return (downloader, group, tracks);
            }
            state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

pub(super) fn find_covers(dir: &Path) -> Arc<CoverJobs> {
    let dir = dir.join("covers");
    let _ = std::fs::create_dir_all(&dir);
    let jobs = Arc::new(CoverJobs::default());
    for _ in 0..FINDERS {
        let (jobs, dir) = (jobs.clone(), dir.clone());
        std::thread::spawn(move || {
            loop {
                let (downloader, group, tracks) = jobs.next();
                let cover = find_cover(&dir, &downloader, &tracks);
                jobs.lock().busy.remove(&group);
                if let Some(cover) = cover {
                    post(move |app| app.on_cover(group, cover));
                }
            }
        });
    }
    jobs
}

fn cover_path(dir: &Path, track: &Track) -> PathBuf {
    dir.join(format!("{}.jpg", track.file))
}

/// Writes down a small copy of a cover, or that there is none.
pub(super) fn keep_cover(
    dir: &Path,
    track: &Track,
    cover: Option<Vec<u8>>,
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let picture = cover.and_then(|data| image::load_from_memory(&data).ok());
    let small = picture.map(|p| p.thumbnail(COVER_SIZE, COVER_SIZE).to_rgb8());
    // Two artists of one track may be looked at together, so that a file must
    // not be seen half written. Without it the cover is found again next time.
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let draft = dir.join(format!("{number}.tmp"));
    let written = match &small {
        Some(small) => small
            .save_with_format(&draft, image::ImageFormat::Jpeg)
            .is_ok(),
        None => std::fs::write(&draft, "").is_ok(),
    };
    if !written || std::fs::rename(&draft, cover_path(dir, track)).is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    small.map(|small| pixels(&image::DynamicImage::from(small).to_rgba8()))
}

fn find_cover(
    dir: &Path,
    downloader: &Downloader,
    tracks: &[Track],
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    // An empty file stands for a track without a cover.
    let known = |track: &&Track| cover_path(dir, track).exists();
    if let Some(picture) = tracks
        .iter()
        .filter(known)
        .find_map(|t| image::open(cover_path(dir, t)).ok())
    {
        return Some(pixels(&picture.to_rgba8()));
    }
    // Reading those on disk costs nothing; of the others a few will do.
    let on_disk = |track: &&Track| downloader.cache().get(&track.file).is_some();
    let (near, far): (Vec<_>, Vec<_>) = tracks.iter().filter(|t| !known(t)).partition(on_disk);
    for track in near.into_iter().chain(far.into_iter().take(3)) {
        // A failure may be due to the network, so it is not remembered.
        let Ok(embedded) = downloader.peek(track) else {
            continue;
        };
        let cover = keep_cover(dir, track, embedded.cover);
        if cover.is_some() {
            return cover;
        }
    }
    None
}

pub(super) fn pixels(picture: &image::RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(picture.as_raw(), picture.width(), picture.height())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_are_grouped_by_album_and_artist() {
        let track = |file: &str, artist: Option<&str>, album: Option<&str>| -> Track {
            serde_json::from_value(serde_json::json!({
                "file": file, "title": file, "sha256": "", "artist": artist, "album": album,
            }))
            .unwrap()
        };
        let all = vec![
            track("a.mp3", Some("X"), Some("Best")),
            track("b.mp3", Some("Y"), Some("Best")),
            track("c.mp3", Some("X"), Some("Best")),
            track("d.mp3", Some("X"), None),
            track("e.mp3", None, None),
        ];
        let albums = tiles(&all, View::Albums);
        assert_eq!(albums.len(), 2, "albums of one name by two artists");
        assert_eq!(row(&albums[0]).details, "X · 2 tracks");
        assert!(albums[0].group.contains(&all[2]) && !albums[0].group.contains(&all[1]));
        let artists = tiles(&all, View::Artists);
        assert_eq!(artists.len(), 2);
        assert_eq!(row(&artists[0]).details, "1 album · 3 tracks");
        assert_eq!(row(&artists[1]).details, "1 album · 1 track");
    }

    #[test]
    fn a_track_by_two_is_with_both() {
        let track = |file: &str, artist: &str, genre: &str| -> Track {
            serde_json::from_value(serde_json::json!({
                "file": file, "title": file, "sha256": "",
                "artist": artist, "album": "Best", "genre": genre,
            }))
            .unwrap()
        };
        let all = [
            track("a.mp3", "X", "Rock"),
            track("b.mp3", "x feat. B", "rock; Pop"),
        ];
        let titles = |kind| -> Vec<(String, usize)> {
            let tiles = tiles(&all, kind);
            let title = |t: &Tile| (t.group.title().to_owned(), t.tracks.len());
            tiles.iter().map(title).collect()
        };
        assert_eq!(titles(View::Artists), [("B".into(), 1), ("X".into(), 2)]);
        assert_eq!(
            titles(View::Genres),
            [("Pop".into(), 1), ("Rock".into(), 2)]
        );
        assert!(Group::Artist("X".into()).contains(&all[1]));
    }
}
