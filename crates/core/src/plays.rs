//! How much each track was listened to.
//!
//! Each device keeps one record per month and never changes those of others,
//! so nothing is lost when two devices are used at once. Totals are sums.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::ops::AddAssign;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store::PLAYS;
use crate::{FileName, Library, Result, Track};

/// The most tracks a list that makes itself has.
const LIST_LENGTH: usize = 100;
const MONTH: i64 = 30 * 24 * 60 * 60;

/// Written as `[count, seconds, last]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(u32, u64, i64)", into = "(u32, u64, i64)")]
pub struct Plays {
    /// Times it was heard for the most part.
    pub count: u32,
    /// All the time it was heard.
    pub seconds: u64,
    /// When it was last heard, in seconds since 1970.
    pub last: i64,
}

impl From<(u32, u64, i64)> for Plays {
    fn from((count, seconds, last): (u32, u64, i64)) -> Self {
        Self {
            count,
            seconds,
            last,
        }
    }
}

impl From<Plays> for (u32, u64, i64) {
    fn from(plays: Plays) -> Self {
        (plays.count, plays.seconds, plays.last)
    }
}

impl AddAssign for Plays {
    fn add_assign(&mut self, other: Self) {
        self.count = self.count.saturating_add(other.count);
        self.seconds = self.seconds.saturating_add(other.seconds);
        self.last = self.last.max(other.last);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    /// Calendar months and years, in UTC.
    Month(i64, u32),
    Year(i64),
    AllTime,
}

impl Period {
    pub fn this_month(now: i64) -> Self {
        let (year, month) = month_of(now);
        Self::Month(year, month)
    }

    pub fn this_year(now: i64) -> Self {
        Self::Year(month_of(now).0)
    }

    fn contains(self, month: &str) -> bool {
        match self {
            Self::Month(year, number) => month == month_name(year, number),
            Self::Year(year) => month.starts_with(&format!("{year:04}-")),
            Self::AllTime => true,
        }
    }
}

/// Lists that make themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnList {
    /// Those added last come first.
    Recent,
    MostPlayed,
    /// Not heard for a month, the longest first.
    Forgotten,
    /// Those heard last come first.
    History,
}

/// What such lists are made from.
pub struct Habits {
    plays: HashMap<FileName, Plays>,
    added: HashMap<FileName, i64>,
    now: i64,
}

impl Habits {
    pub fn plays(&self, track: &Track) -> Plays {
        self.plays.get(&track.file).copied().unwrap_or_default()
    }

    fn added(&self, track: &Track) -> i64 {
        self.added.get(&track.file).copied().unwrap_or_default()
    }

    /// Keeps and orders the tracks that belong in the list.
    pub fn pick(&self, list: OwnList, mut tracks: Vec<Track>) -> Vec<Track> {
        match list {
            OwnList::Recent => tracks.sort_by_key(|t| Reverse(self.added(t))),
            OwnList::MostPlayed => {
                tracks.retain(|t| self.plays(t).count > 0);
                tracks.sort_by_key(|t| Reverse((self.plays(t).count, self.plays(t).seconds)));
            }
            OwnList::Forgotten => {
                // New ones have not had their chance yet.
                let last = |t: &Track| self.plays(t).last.max(self.added(t));
                tracks.retain(|t| last(t) < self.now - MONTH);
                tracks.sort_by_key(last);
            }
            OwnList::History => {
                tracks.retain(|t| self.plays(t).last > 0);
                tracks.sort_by_key(|t| Reverse(self.plays(t).last));
            }
        }
        tracks.truncate(LIST_LENGTH);
        tracks
    }
}

/// What was listened to in a period; the most played come first.
pub struct Stats {
    /// Includes tracks that are not in the library any more.
    pub total: Plays,
    pub different_tracks: usize,
    pub tracks: Vec<(Track, Plays)>,
    /// Everyone who takes part in a track gets all of it.
    pub artists: Vec<(String, Plays)>,
}

type Month = BTreeMap<FileName, Plays>;

impl Library {
    /// Adds listening on this device. `counted` if it makes for a whole play.
    pub fn add_listening(
        &mut self,
        file: &FileName,
        heard: Duration,
        counted: bool,
        now: i64,
    ) -> Result<()> {
        let (year, month) = month_of(now);
        let id = format!("{}.{}", self.store.device(), month_name(year, month));
        let json = self.store.get(PLAYS, &id)?;
        let mut plays: Month = json
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        *plays.entry(file.clone()).or_default() += Plays {
            count: counted.into(),
            seconds: heard.as_secs(),
            last: now,
        };
        self.store.put(PLAYS, &id, Some(&plays))
    }

    /// Listening on all devices. May have tracks that were removed since.
    pub fn plays(&self, period: Period) -> Result<HashMap<FileName, Plays>> {
        let mut total = HashMap::<FileName, Plays>::new();
        for (id, json) in self.store.all(PLAYS)? {
            let month = id.rsplit_once('.').map_or("", |(_, month)| month);
            if !period.contains(month) {
                continue;
            }
            for (file, plays) in serde_json::from_str::<Month>(&json).unwrap_or_default() {
                *total.entry(file).or_default() += plays;
            }
        }
        Ok(total)
    }

    pub fn habits(&self, tracks: &[Track]) -> Result<Habits> {
        let added = tracks.iter().map(|t| Ok((t.file.clone(), self.added(t)?)));
        Ok(Habits {
            plays: self.plays(Period::AllTime)?,
            added: added.collect::<Result<_>>()?,
            now: now(),
        })
    }

    pub fn stats(&self, period: Period) -> Result<Stats> {
        let plays = self.plays(period)?;
        let mut total = Plays::default();
        plays.values().for_each(|p| total += *p);
        let mut artists = HashMap::<String, (String, Plays)>::new();
        let mut tracks = Vec::new();
        for track in self.tracks()? {
            // Those only begun do not belong to the top.
            let Some(plays) = plays.get(&track.file).filter(|p| p.count > 0) else {
                continue;
            };
            for artist in track.artists() {
                let known = artists.entry(artist.to_lowercase());
                known
                    .or_insert_with(|| (artist.to_owned(), Plays::default()))
                    .1 += *plays;
            }
            tracks.push((track, *plays));
        }
        tracks.sort_by_key(|(_, p)| Reverse((p.count, p.seconds)));
        let mut artists: Vec<_> = artists.into_values().collect();
        artists.sort_by(|(a, p), (b, q)| (q.count, q.seconds, a).cmp(&(p.count, p.seconds, b)));
        Ok(Stats {
            total,
            different_tracks: plays.len(),
            tracks,
            artists,
        })
    }
}

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn month_name(year: i64, month: u32) -> String {
    format!("{year:04}-{month:02}")
}

/// Year and month of a time. Counts in years that begin in March, so that the
/// leap day comes last.
fn month_of(time: i64) -> (i64, u32) {
    let days = time.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    (year + era * 400 + next, month as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_make_themselves() {
        let names = ["a", "b", "c", "d"];
        let file = |name: &str| -> FileName { format!("{name}.mp3").parse().unwrap() };
        let tracks: Vec<Track> = names
            .iter()
            .map(|n| {
                serde_json::from_value(serde_json::json!({
                    "file": file(n), "title": n, "sha256": "",
                }))
                .unwrap()
            })
            .collect();
        let day = 24 * 60 * 60;
        let now = 1000 * day;
        // Old and loved, old and never heard, new, old and heard yesterday.
        let added = [100, 200, 999, 300].map(|d| d * day);
        let added = names.iter().zip(added).map(|(n, t)| (file(n), t)).collect();
        let plays = HashMap::from([
            (file("a"), Plays::from((9, 900, 900 * day))),
            (file("d"), Plays::from((2, 200, 999 * day))),
        ]);
        let habits = Habits { plays, added, now };
        let list = |list| -> String {
            let picked = habits.pick(list, tracks.clone());
            picked.into_iter().map(|t| t.title).collect()
        };
        assert_eq!(list(OwnList::Recent), "cdba");
        assert_eq!(list(OwnList::MostPlayed), "ad");
        assert_eq!(list(OwnList::Forgotten), "ba");
        assert_eq!(list(OwnList::History), "da");
    }

    #[test]
    fn months() {
        for (time, expected) in [
            (0, (1970, 1)),
            (951_782_400, (2000, 2)),    // February 29
            (951_868_800, (2000, 3)),    // March 1
            (1_798_761_599, (2026, 12)), // the last second of the year
            (1_798_761_600, (2027, 1)),
        ] {
            assert_eq!(month_of(time), expected, "{time}");
        }
    }

    #[test]
    fn listening_adds_up_by_period() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("library.db")).unwrap();
        let file: FileName = "a.mp3".parse().unwrap();
        let (december, january) = (1_798_761_000, 1_798_762_000);
        let minute = Duration::from_secs(60);
        library
            .add_listening(&file, minute, true, december)
            .unwrap();
        library
            .add_listening(&file, minute, false, december + 60)
            .unwrap();
        library.add_listening(&file, minute, true, january).unwrap();

        let plays = |period| library.plays(period).unwrap()[&file];
        assert_eq!(
            plays(Period::this_month(december)),
            (1, 120, december + 60).into()
        );
        assert_eq!(plays(Period::this_year(january)).count, 1);
        assert_eq!(plays(Period::AllTime), (2, 180, january).into());
    }
}
