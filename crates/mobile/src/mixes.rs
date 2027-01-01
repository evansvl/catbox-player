//! Lists around the favorite artists that change every day.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use catbox_core::Track;
use catbox_core::plays::Habits;

use crate::{SongList, hash};

const MIXES: usize = 8;
/// So many by the artist, and as many like them.
const HALF: usize = 20;
/// Shorter ones are not worth a card.
const SHORTEST: usize = 5;

/// `day` decides which tracks are taken and in which order.
pub fn mixes(tracks: &[Track], habits: &Habits, day: i64) -> Vec<SongList> {
    // Artists are the same in any letters.
    let mut artists = HashMap::<String, (&str, u64, Vec<&Track>)>::new();
    for track in tracks {
        for artist in track.artists() {
            let known = artists.entry(artist.to_lowercase());
            let known = known.or_insert((artist, 0, Vec::new()));
            known.1 += habits.plays(track).seconds;
            known.2.push(track);
        }
    }
    let mut artists: Vec<_> = artists.into_values().collect();
    // Until something was played, those with the most tracks are the favorites.
    artists.sort_by_key(|(name, seconds, own)| (Reverse((*seconds, own.len())), *name));
    let mix = |(name, _, own): (&str, u64, Vec<&Track>)| {
        let luck = |track: &Track| hash(&format!("{day} {name} {}", track.file));
        let genres: HashSet<_> = own
            .iter()
            .flat_map(|t| t.genres())
            .map(str::to_lowercase)
            .collect();
        let known: HashSet<_> = own.iter().map(|t| &t.file).collect();
        let alike = tracks.iter().filter(|t| {
            let mut own = t.genres().into_iter().map(str::to_lowercase);
            !known.contains(&t.file) && own.any(|genre| genres.contains(&genre))
        });
        let alike = some(alike.collect(), luck);
        let mut all = some(own, luck);
        all.extend(alike);
        // Mixed in another way than chosen, or it would start with the artist.
        all.sort_by_cached_key(|t| hash(&format!("{} {day}", t.file)));
        SongList {
            page: None,
            id: name.to_lowercase(),
            name: name.to_owned(),
            files: all.into_iter().map(|t| t.file.to_string()).collect(),
        }
    };
    let mixes = artists.into_iter().map(mix);
    let long = mixes.filter(|mix| mix.files.len() >= SHORTEST);
    long.take(MIXES).collect()
}

fn some(mut from: Vec<&Track>, luck: impl Fn(&Track) -> u64) -> Vec<&Track> {
    from.sort_by_cached_key(|track| luck(track));
    from.truncate(HALF);
    from
}

#[cfg(test)]
mod tests {
    use catbox_core::Library;

    use super::*;

    #[test]
    fn a_mix_is_the_artist_and_others_like_them() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        let track = |n: usize, artist: &str, genre: &str| Track {
            file: format!("{artist}{n:03}.mp3").parse().unwrap(),
            title: "Song".into(),
            artist: Some(artist.into()),
            album: None,
            genre: Some(genre.into()),
            track_number: None,
            disc_number: None,
            duration_ms: 0,
            size: 0,
            sha256: String::new(),
            added: Some(1),
            extra: Default::default(),
        };
        let mut tracks: Vec<_> = (0..30).map(|n| track(n, "many", "Rock")).collect();
        tracks.extend((0..3).map(|n| track(n, "few", "rock; Pop")));
        tracks.extend((0..4).map(|n| track(n, "other", "Jazz")));
        let habits = library.habits(&tracks).unwrap();
        let day = |day| mixes(&tracks, &habits, day);
        let today = day(1);
        let names: Vec<_> = today
            .iter()
            .map(|m| (m.name.as_str(), m.files.len()))
            .collect();
        // Four are too short for a mix.
        assert_eq!(names, [("many", 23), ("few", 23)]);
        let different: HashSet<_> = today[0].files.iter().collect();
        assert_eq!(different.len(), 23);
        assert_eq!(day(1)[0].files, today[0].files);
        assert_ne!(day(2)[0].files, today[0].files);
    }
}
