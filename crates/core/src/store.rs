//! Local database: a set of last-writer-wins records.
//!
//! Every value (a track, a like, a playlist) is a record stamped with the time
//! and device of its last change. Merging keeps the greater stamp, so devices
//! converge whatever order they see each other's snapshots in. A deletion is a
//! record without a value.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::Result;

pub(crate) const TRACK: &str = "track";
pub(crate) const LIKE: &str = "like";
pub(crate) const PLAYLIST: &str = "playlist";
pub(crate) const LYRICS: &str = "lyrics";
pub(crate) const LOUDNESS: &str = "loudness";
pub(crate) const PLAYS: &str = "plays";

pub(crate) const SNAPSHOT_FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(rename = "k")]
    kind: String,
    #[serde(rename = "i")]
    id: String,
    #[serde(rename = "t")]
    time: i64,
    #[serde(rename = "d")]
    device: String,
    #[serde(rename = "v", default, skip_serializing_if = "Option::is_none")]
    value: Option<Box<RawValue>>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub format: u32,
    /// The device that wrote this snapshot.
    pub device: String,
    pub records: Vec<Record>,
}

impl Snapshot {
    /// When the last change in it was made. Later changes on the device that
    /// wrote it have later times, whatever its clock says.
    pub fn latest(&self) -> i64 {
        self.records.iter().map(|r| r.time).max().unwrap_or(0)
    }
}

pub(crate) struct Store {
    db: Connection,
    device: String,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS records (
                 kind TEXT NOT NULL,
                 id TEXT NOT NULL,
                 time INTEGER NOT NULL,
                 device TEXT NOT NULL,
                 value TEXT,
                 PRIMARY KEY (kind, id)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS records_time ON records (time);
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             ) WITHOUT ROWID;",
        )?;
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES ('device', ?1)",
            [random_id()],
        )?;
        let device = db.query_row("SELECT value FROM meta WHERE key = 'device'", [], |r| {
            r.get(0)
        })?;
        Ok(Self { db, device })
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// Records a local change. `None` deletes. Writing the value a record
    /// already has is not a change.
    pub fn put(&mut self, kind: &str, id: &str, value: Option<&impl Serialize>) -> Result<()> {
        let value = value.map(serde_json::to_string).transpose()?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if value_of(&tx, kind, id)? != value {
            write(&tx, &self.device, kind, id, value)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Changes a record as it is now, whatever else writes to the database.
    /// Returns whether it is there.
    pub fn edit<T: Serialize + for<'de> serde::Deserialize<'de>>(
        &mut self,
        kind: &str,
        id: &str,
        edit: impl FnOnce(&mut T),
    ) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(old) = value_of(&tx, kind, id)? else {
            return Ok(false);
        };
        let mut value: T = serde_json::from_str(&old)?;
        edit(&mut value);
        let new = serde_json::to_string(&value)?;
        if new != old {
            write(&tx, &self.device, kind, id, Some(new))?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn get(&self, kind: &str, id: &str) -> Result<Option<String>> {
        value_of(&self.db, kind, id)
    }

    /// When a record was last changed, in milliseconds since 1970.
    pub fn changed_at(&self, kind: &str, id: &str) -> Result<Option<i64>> {
        let mut query = self
            .db
            .prepare_cached("SELECT time FROM records WHERE kind = ?1 AND id = ?2")?;
        Ok(query.query_row([kind, id], |r| r.get(0)).optional()?)
    }

    /// Ids and values of all live records of a kind.
    pub fn all(&self, kind: &str) -> Result<Vec<(String, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, value FROM records WHERE kind = ?1 AND value IS NOT NULL ORDER BY id",
        )?;
        let rows = query.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns how many records changed.
    pub fn merge(&mut self, snapshot: &Snapshot) -> Result<usize> {
        let tx = self.db.transaction()?;
        let mut changed = 0;
        {
            let mut upsert = tx.prepare(
                "INSERT INTO records VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (kind, id) DO UPDATE
                 SET time = excluded.time, device = excluded.device, value = excluded.value
                 WHERE (excluded.time, excluded.device) > (records.time, records.device)",
            )?;
            for r in &snapshot.records {
                let value = r.value.as_ref().map(|v| v.get());
                changed += upsert.execute(params![r.kind, r.id, r.time, r.device, value])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The whole library plus the change counter it corresponds to.
    pub fn snapshot(&mut self) -> Result<(Snapshot, u64)> {
        self.read("", i64::MIN)
    }

    /// Like [`snapshot`](Self::snapshot), with only what was changed on this
    /// device after `time`.
    pub fn changes_since(&mut self, time: i64) -> Result<(Snapshot, u64)> {
        let device = self.device.clone();
        self.read(&device, time)
    }

    /// Records later than `time` of one device, or of all if it is empty.
    fn read(&mut self, device: &str, time: i64) -> Result<(Snapshot, u64)> {
        let tx = self.db.transaction()?;
        let changes = counter(&tx, "changes")?;
        let rows = tx
            .prepare(
                "SELECT kind, id, time, device, value FROM records
                 WHERE time > ?1 AND ?2 IN ('', device) ORDER BY kind, id",
            )?
            .query_map(params![time, device], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut records = Vec::with_capacity(rows.len());
        for (kind, id, time, device, value) in rows {
            records.push(Record {
                kind,
                id,
                time,
                device,
                value: value.map(RawValue::from_string).transpose()?,
            });
        }
        let snapshot = Snapshot {
            format: SNAPSHOT_FORMAT,
            device: self.device.clone(),
            records,
        };
        Ok((snapshot, changes))
    }

    pub fn has_unpublished_changes(&self) -> Result<bool> {
        Ok(counter(&self.db, "changes")? != counter(&self.db, "published")?)
    }

    pub fn set_published(&self, changes: u64) -> Result<()> {
        self.set_meta("published", &changes)
    }

    /// Forces the next sync to publish, as if something had been edited.
    pub fn touch(&self) -> Result<()> {
        mark_changed(&self.db)
    }

    pub fn meta<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Result<Option<T>> {
        let value: Option<String> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(value.map(|v| serde_json::from_str(&v)).transpose()?)
    }

    pub fn set_meta(&self, key: &str, value: &impl Serialize) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO meta VALUES (?1, ?2)",
            [key, &serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}

fn counter(db: &Connection, key: &str) -> Result<u64> {
    let value: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?;
    Ok(value
        .map(|v| serde_json::from_str(&v))
        .transpose()?
        .unwrap_or(0))
}

fn mark_changed(db: &Connection) -> Result<()> {
    db.execute(
        "INSERT INTO meta VALUES ('changes', '1')
         ON CONFLICT (key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT)",
        [],
    )?;
    Ok(())
}

pub(crate) fn random_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("system random generator");
    crate::media::hex(&bytes)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn value_of(db: &Connection, kind: &str, id: &str) -> Result<Option<String>> {
    let mut query = db.prepare_cached("SELECT value FROM records WHERE kind = ?1 AND id = ?2")?;
    Ok(query
        .query_row([kind, id], |r| r.get(0))
        .optional()?
        .flatten())
}

/// Records a change of this device.
fn write(db: &Connection, device: &str, kind: &str, id: &str, value: Option<String>) -> Result<()> {
    // Never behind anything already seen, even if this device's clock is.
    let latest: i64 = db.query_row("SELECT COALESCE(MAX(time), 0) FROM records", [], |r| {
        r.get(0)
    })?;
    let time = now_ms().max(latest.saturating_add(1));
    db.execute(
        "INSERT OR REPLACE INTO records VALUES (?1, ?2, ?3, ?4, ?5)",
        params![kind, id, time, device, value],
    )?;
    mark_changed(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(device: &str) -> Store {
        let mut store = Store::init(Connection::open_in_memory().unwrap()).unwrap();
        store.device = device.into();
        store
    }

    fn record(time: i64, device: &str, value: Option<&str>) -> Snapshot {
        Snapshot {
            format: 1,
            device: device.into(),
            records: vec![Record {
                kind: LIKE.into(),
                id: "a.mp3".into(),
                time,
                device: device.into(),
                value: value.map(|v| RawValue::from_string(v.into()).unwrap()),
            }],
        }
    }

    #[test]
    fn merge_order_does_not_matter() {
        let edits = [
            record(5, "a", Some("1")),
            record(7, "a", Some("2")),
            record(7, "b", Some("3")),
            record(6, "c", None),
        ];
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1], [1, 3, 0, 2]] {
            let mut s = store("x");
            for i in order {
                s.merge(&edits[i]).unwrap();
            }
            assert_eq!(s.get(LIKE, "a.mp3").unwrap().as_deref(), Some("3"));
            assert_eq!(s.merge(&edits[2]).unwrap(), 0, "merge is idempotent");
        }
    }

    #[test]
    fn deletion_beats_older_value_but_not_newer() {
        let mut s = store("x");
        s.merge(&record(5, "a", Some("1"))).unwrap();
        s.merge(&record(6, "a", None)).unwrap();
        s.merge(&record(5, "b", Some("1"))).unwrap();
        assert!(s.all(LIKE).unwrap().is_empty());
        s.merge(&record(7, "b", Some("1"))).unwrap();
        assert_eq!(s.all(LIKE).unwrap().len(), 1);
    }

    #[test]
    fn local_edit_wins_over_seen_edit_from_fast_clock() {
        let mut s = store("x");
        let future = now_ms() + 86_400_000;
        s.merge(&record(future, "a", Some("1"))).unwrap();
        s.put(LIKE, "a.mp3", None::<&bool>).unwrap();
        let (snapshot, _) = s.snapshot().unwrap();
        assert_eq!(snapshot.records[0].time, future + 1);
        assert!(s.all(LIKE).unwrap().is_empty());
    }

    #[test]
    fn only_real_local_changes_need_publishing() {
        let mut s = store("x");
        assert!(!s.has_unpublished_changes().unwrap());
        s.merge(&record(5, "a", Some("true"))).unwrap();
        s.put(LIKE, "a.mp3", Some(&true)).unwrap();
        assert!(!s.has_unpublished_changes().unwrap());
        s.put(LIKE, "b.mp3", Some(&true)).unwrap();
        assert!(s.has_unpublished_changes().unwrap());
        let (_, changes) = s.snapshot().unwrap();
        s.put(LIKE, "c.mp3", Some(&true)).unwrap();
        s.set_published(changes).unwrap();
        assert!(s.has_unpublished_changes().unwrap(), "edit during publish");
    }
}
