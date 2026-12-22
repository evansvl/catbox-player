//! How much each track was listened to.
//!
//! Each device keeps one record per month and never changes those of others,
//! so nothing is lost when two devices are used at once. Totals are sums.

use std::collections::{BTreeMap, HashMap};
use std::ops::AddAssign;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store::PLAYS;
use crate::{FileName, Library, Result};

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
