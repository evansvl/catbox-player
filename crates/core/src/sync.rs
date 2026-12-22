//! Keeps devices in step through a shared place that holds one encrypted
//! snapshot per device.
//!
//! A device only ever adds and removes its own snapshots, so two devices
//! syncing at once cannot overwrite each other.

use std::collections::BTreeSet;

use crate::account::Account;
use crate::crypto::Cipher;
use crate::store::{Snapshot, Store};
use crate::{Catbox, Error, FileName, Result};

/// Snapshots carry a neutral extension; anything else in the album is ignored.
const EXTENSION: &str = "bin";
const MAX_SNAPSHOT: u64 = 64 * 1024 * 1024;
/// A snapshot may be replaced between listing and reading it.
const LIST_ATTEMPTS: usize = 3;

const SEEN: &str = "seen";
const OWN: &str = "own";

/// Where snapshots live. The album is one implementation; reading it relies on
/// an HTML page, so it must stay replaceable.
pub trait SnapshotStorage {
    fn list(&self) -> Result<Vec<FileName>>;
    fn read(&self, name: &FileName) -> Result<Vec<u8>>;
    fn add(&self, data: Vec<u8>) -> Result<FileName>;
    fn remove(&self, name: &FileName) -> Result<()>;
}

pub(crate) struct AlbumStorage<'a> {
    catbox: &'a Catbox,
    album: &'a str,
}

impl<'a> AlbumStorage<'a> {
    pub fn new(catbox: &'a Catbox, album: &'a str) -> Self {
        Self { catbox, album }
    }
}

impl SnapshotStorage for AlbumStorage<'_> {
    fn list(&self) -> Result<Vec<FileName>> {
        let mut files = self.catbox.album_files(self.album)?;
        files.retain(|f| f.extension() == EXTENSION);
        // A library album always holds a snapshot: a new one is added before
        // the old one goes. Seeing none means the page changed or it is the
        // wrong album, and must not pass for "nothing new".
        if files.is_empty() {
            return Err(Error::UnexpectedResponse(format!(
                "album {} has no library data",
                self.album
            )));
        }
        Ok(files)
    }

    fn read(&self, name: &FileName) -> Result<Vec<u8>> {
        self.catbox.read_file(name, MAX_SNAPSHOT)
    }

    fn add(&self, data: Vec<u8>) -> Result<FileName> {
        let name = upload_snapshot(self.catbox, data)?;
        if let Err(error) = self.catbox.add_to_album(self.album, &name) {
            // After a refusal the file is certainly unreferenced. After a lost
            // connection it may be in the album, so leave it for a later sync.
            if matches!(error, Error::Rejected { .. }) {
                let _ = self.catbox.delete_file(&name);
            }
            return Err(error);
        }
        Ok(name)
    }

    fn remove(&self, name: &FileName) -> Result<()> {
        self.catbox.remove_from_album(self.album, name)?;
        self.catbox.delete_file(name)
    }
}

fn upload_snapshot(catbox: &Catbox, data: Vec<u8>) -> Result<FileName> {
    catbox.upload_bytes(data, &format!("library.{EXTENSION}"))
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// Records changed by other devices.
    pub received: usize,
    /// Whether this device's changes were uploaded.
    pub published: bool,
    /// Snapshots that could not be read, and why. The rest was still synced.
    pub skipped: Vec<(FileName, String)>,
}

/// Creates the album with this device's library as its first snapshot.
pub(crate) fn create(store: &mut Store, cipher: &Cipher, catbox: &Catbox) -> Result<String> {
    let (snapshot, changes) = store.snapshot()?;
    let name = upload_snapshot(catbox, cipher.seal(&serde_json::to_vec(&snapshot)?))?;
    let album = catbox
        .create_album(
            "catbox-player library",
            "Encrypted data of catbox-player. Do not edit or delete.",
            std::slice::from_ref(&name),
        )
        .inspect_err(|error| {
            if matches!(error, Error::Rejected { .. }) {
                let _ = catbox.delete_file(&name);
            }
        })?;
    store.set_meta(SEEN, &[&name])?;
    store.set_meta(OWN, &[&name])?;
    store.set_published(changes)?;
    Ok(album)
}

/// Connects to an existing album. Fails without touching the library unless at
/// least one snapshot opens with this account's key.
pub(crate) fn join(store: &mut Store, account: &Account, catbox: &Catbox) -> Result<SyncReport> {
    let storage = AlbumStorage::new(catbox, &account.album);
    let cipher = Cipher::new(&account.userhash);
    let mut failure = Error::Decrypt;
    let mut opened = false;
    for name in storage.list()? {
        match storage.read(&name).and_then(|data| cipher.open(&data)) {
            Ok(_) => {
                opened = true;
                break;
            }
            Err(error) => failure = error,
        }
    }
    if !opened {
        return Err(failure);
    }
    // Forget any previous album; offer it whatever this device already has.
    store.set_meta(SEEN, &[(); 0])?;
    store.set_meta(OWN, &[(); 0])?;
    if !store.snapshot()?.0.records.is_empty() {
        store.touch()?;
    }
    sync(store, &cipher, &storage)
}

pub(crate) fn sync(
    store: &mut Store,
    cipher: &Cipher,
    storage: &impl SnapshotStorage,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let listing = receive(store, cipher, storage, &mut report)?;

    let mut own: Vec<FileName> = store.meta(OWN)?.unwrap_or_default();
    let current_is_gone = own.last().is_some_and(|name| !listing.contains(name));
    if store.has_unpublished_changes()? || current_is_gone {
        let (snapshot, changes) = store.snapshot()?;
        let name = storage.add(cipher.seal(&serde_json::to_vec(&snapshot)?))?;
        own.push(name.clone());
        store.set_meta(OWN, &own)?;
        let mut seen: BTreeSet<FileName> = store.meta(SEEN)?.unwrap_or_default();
        seen.insert(name);
        store.set_meta(SEEN, &seen)?;
        store.set_published(changes)?;
        report.published = true;
    }

    // Old snapshots are redundant once a newer one is up. Leftovers do no harm,
    // so a failure here is retried next time instead of failing the sync.
    if let Some(current) = own.pop() {
        own.retain(|old| match storage.remove(old) {
            Ok(()) => false,
            Err(Error::Rejected { .. }) => listing.contains(old),
            Err(_) => true,
        });
        own.push(current);
        store.set_meta(OWN, &own)?;
    }
    Ok(report)
}

/// Merges every snapshot not seen before and returns the final listing.
fn receive(
    store: &mut Store,
    cipher: &Cipher,
    storage: &impl SnapshotStorage,
    report: &mut SyncReport,
) -> Result<BTreeSet<FileName>> {
    for attempt in 1.. {
        let listing: BTreeSet<FileName> = storage.list()?.into_iter().collect();
        let mut seen: BTreeSet<FileName> = store.meta(SEEN)?.unwrap_or_default();
        seen.retain(|name| listing.contains(name));
        let mut vanished = false;
        report.skipped.clear();

        for name in &listing {
            if seen.contains(name) {
                continue;
            }
            let snapshot = match storage.read(name) {
                Ok(data) => open_snapshot(cipher, &data),
                Err(Error::NotFound(_)) => {
                    vanished = true;
                    report.skipped.push((name.clone(), "file is gone".into()));
                    continue;
                }
                Err(error) => return Err(error),
            };
            match snapshot {
                Ok(snapshot) => {
                    let changed = store.merge(&snapshot)?;
                    if snapshot.device == store.device() {
                        adopt(store, name, changed)?;
                    }
                    report.received += changed;
                    seen.insert(name.clone());
                }
                Err(error) => report.skipped.push((name.clone(), error.to_string())),
            }
        }
        store.set_meta(SEEN, &seen)?;
        if !vanished || attempt == LIST_ATTEMPTS {
            return Ok(listing);
        }
    }
    unreachable!()
}

/// Takes back a snapshot this device wrote but has no memory of, for example
/// because the connection dropped after the upload, so that it gets cleaned up.
fn adopt(store: &Store, name: &FileName, changed: usize) -> Result<()> {
    let mut own: Vec<FileName> = store.meta(OWN)?.unwrap_or_default();
    if own.contains(name) {
        return Ok(());
    }
    if own.is_empty() || changed > 0 {
        // The current snapshot must cover it before it may be removed.
        store.touch()?;
    }
    own.insert(0, name.clone());
    store.set_meta(OWN, &own)
}

fn open_snapshot(cipher: &Cipher, data: &[u8]) -> Result<Snapshot> {
    #[derive(serde::Deserialize)]
    struct Format {
        format: u32,
    }
    let json = cipher.open(data)?;
    if serde_json::from_slice::<Format>(&json)?.format > crate::store::SNAPSHOT_FORMAT {
        return Err(Error::NewerFormat);
    }
    Ok(serde_json::from_slice(&json)?)
}
