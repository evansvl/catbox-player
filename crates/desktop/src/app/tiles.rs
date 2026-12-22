//! Albums and artists with their covers.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use slint::Model;

use super::*;
use crate::TileRow;

const COVER_SIZE: u32 = 256;

/// One album, or everything by one artist.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Album(Option<String>, String),
    Artist(String),
}

impl Group {
    pub(super) fn contains(&self, track: &Track) -> bool {
        match self {
            Self::Album(artist, album) => {
                track.album.as_ref() == Some(album) && track.artist == *artist
            }
            Self::Artist(artist) => track.artist.as_ref() == Some(artist),
        }
    }

    fn of(track: &Track, artists: bool) -> Option<Self> {
        if artists {
            return track.artist.clone().map(Self::Artist);
        }
        Some(Self::Album(track.artist.clone(), track.album.clone()?))
    }

    fn title(&self) -> &str {
        match self {
            Self::Album(_, name) | Self::Artist(name) => name,
        }
    }
}

pub(super) struct Tile {
    group: Group,
    /// Its tracks in order; the first that has a cover lends it.
    tracks: Vec<Track>,
}

/// Groups in the order their first tracks have.
fn tiles(tracks: Vec<Track>, artists: bool) -> Vec<Tile> {
    let mut tiles: Vec<Tile> = Vec::new();
    let mut places = HashMap::new();
    for track in tracks {
        let Some(group) = Group::of(&track, artists) else {
            continue;
        };
        let place = *places.entry(group.clone()).or_insert_with(|| {
            tiles.push(Tile {
                group,
                tracks: Vec::new(),
            });
            tiles.len() - 1
        });
        tiles[place].tracks.push(track);
    }
    tiles
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn row(tile: &Tile) -> TileRow {
    let tracks = count(tile.tracks.len(), "track", "tracks");
    let details = match &tile.group {
        Group::Album(Some(artist), _) => format!("{artist} · {tracks}"),
        Group::Album(None, _) => tracks,
        Group::Artist(_) => {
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
    /// Shows a grid of albums or artists that match the search.
    pub(super) fn show_tiles(&self, tracks: Vec<Track>) {
        let artists = self.ui.get_view() == View::Artists;
        let tiles = tiles(tracks, artists);
        let summary = if artists {
            count(tiles.len(), "artist", "artists")
        } else {
            count(tiles.len(), "album", "albums")
        };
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
        let Some((group, row)) = opened else { return };
        self.ui
            .set_group_is_artist(matches!(group, Group::Artist(_)));
        self.ui.set_group(row);
        *self.group.borrow_mut() = Some(group);
        self.ui.invoke_show(View::Group, "".into());
    }

    fn ask_for_covers(&self, wanted: Vec<(Group, Vec<Track>)>) {
        let downloader = self.playback.borrow().downloader.clone();
        if let Some(downloader) = downloader {
            // Fails only if the thread has died; then there are no covers.
            let _ = self.cover_jobs.send((downloader, wanted));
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

pub(super) type CoverJob = (Downloader, Vec<(Group, Vec<Track>)>);

/// Finds covers one by one. A new list takes the place of the old one.
pub(super) fn find_covers(dir: &Path, jobs: Receiver<CoverJob>) {
    let dir = dir.join("covers");
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        let mut job = jobs.recv().ok();
        while let Some((downloader, wanted)) = job.take() {
            for (group, tracks) in wanted {
                if let Some(cover) = find_cover(&dir, &downloader, &tracks) {
                    post(move |app| app.on_cover(group, cover));
                }
                job = jobs.try_iter().last();
                if job.is_some() {
                    break;
                }
            }
            if job.is_none() {
                job = jobs.recv().ok();
            }
        }
    });
}

fn find_cover(
    dir: &Path,
    downloader: &Downloader,
    tracks: &[Track],
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let path = |track: &Track| dir.join(format!("{}.jpg", track.file));
    // An empty file stands for a track without a cover.
    let known = |track: &&Track| path(track).exists();
    if let Some(picture) = tracks
        .iter()
        .filter(known)
        .find_map(|t| image::open(path(t)).ok())
    {
        return Some(pixels(&picture.to_rgba8()));
    }
    // Reading those on disk costs nothing; of the others the first will do.
    let on_disk = |track: &&Track| downloader.cache().get(&track.file).is_some();
    let (near, far): (Vec<_>, Vec<_>) = tracks.iter().filter(|t| !known(t)).partition(on_disk);
    for track in near.into_iter().chain(far.into_iter().take(1)) {
        // A failure may be due to the network, so it is not remembered.
        let Ok(embedded) = downloader.peek(track) else {
            continue;
        };
        let picture = embedded
            .cover
            .and_then(|data| image::load_from_memory(&data).ok());
        let Some(picture) = picture else {
            let _ = std::fs::write(path(track), "");
            continue;
        };
        let small = picture.thumbnail(COVER_SIZE, COVER_SIZE).to_rgb8();
        // Without the file it is found again next time.
        let _ = small.save(path(track));
        return Some(pixels(&image::DynamicImage::from(small).to_rgba8()));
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
        let albums = tiles(all.clone(), false);
        assert_eq!(albums.len(), 2, "albums of one name by two artists");
        assert_eq!(row(&albums[0]).details, "X · 2 tracks");
        assert!(albums[0].group.contains(&all[2]) && !albums[0].group.contains(&all[1]));
        let artists = tiles(all, true);
        assert_eq!(artists.len(), 2);
        assert_eq!(row(&artists[0]).details, "1 album · 3 tracks");
        assert_eq!(row(&artists[1]).details, "1 album · 1 track");
    }
}
