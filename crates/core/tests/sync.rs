use std::fs;
use std::path::PathBuf;

use catbox_core::cache::Cache;
use catbox_core::{
    Account, AddOutcome, Catbox, Endpoints, Error, FileName, Library, Track, Userhash,
};
use fake_catbox::{Failure, FakeCatbox, wav};
use tempfile::TempDir;

const HASH: &str = "098f6bcd4621d373cade4e832";

struct Device {
    dir: TempDir,
    library: Library,
    catbox: Catbox,
}

fn client(server: &FakeCatbox, hash: &str) -> Catbox {
    let endpoints = Endpoints {
        site: server.url.clone(),
        files: server.url.clone(),
    };
    Catbox::new(hash.parse().unwrap(), endpoints).unwrap()
}

impl Device {
    fn new(server: &FakeCatbox) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            library: Library::open(&dir.path().join("library.db")).unwrap(),
            catbox: client(server, HASH),
            dir,
        }
    }

    fn wav(&self, seed: u8) -> PathBuf {
        let path = self.dir.path().join(format!("song {seed}.wav"));
        fs::write(&path, wav(seed)).unwrap();
        path
    }

    fn upload(&mut self, seed: u8) -> Track {
        let path = self.wav(seed);
        match self.library.upload(&path, &self.catbox).unwrap() {
            AddOutcome::Added(track) => track,
            other => panic!("{other:?}"),
        }
    }

    fn sync(&mut self, account: &Account) -> catbox_core::SyncReport {
        let report = self.library.sync(account, &self.catbox).unwrap();
        assert_eq!(report.skipped, []);
        report
    }

    fn files(&self) -> Vec<FileName> {
        let tracks = self.library.tracks().unwrap();
        let mut files: Vec<_> = tracks.into_iter().map(|t| t.file).collect();
        files.sort();
        files
    }
}

fn hash() -> Userhash {
    HASH.parse().unwrap()
}

/// Two devices sharing one library.
fn pair(server: &FakeCatbox) -> (Device, Device, Account) {
    let mut a = Device::new(server);
    let mut b = Device::new(server);
    let account = a.library.create_shared(hash(), &a.catbox).unwrap();
    let scanned: Account = account.pair_code().parse().unwrap();
    b.library.join(&scanned, &b.catbox).unwrap();
    (a, b, account)
}

fn snapshots(server: &FakeCatbox, account: &Account) -> Vec<String> {
    server.state().albums[&account.album].clone()
}

#[test]
fn changes_travel_both_ways() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);

    let one = a.upload(1);
    assert_eq!((one.title.as_str(), one.duration_ms), ("song 1", 1000));
    a.library.set_liked(&one.file, true).unwrap();
    a.sync(&account);
    b.sync(&account);
    assert!(b.library.is_liked(&one.file).unwrap());

    let two = b.upload(2);
    let mut playlist = b.library.create_playlist("Дорога").unwrap();
    playlist.tracks = vec![two.file.clone(), one.file.clone()];
    b.library.save_playlist(&playlist).unwrap();
    b.library.set_liked(&one.file, false).unwrap();
    b.sync(&account);
    a.sync(&account);

    assert_eq!(a.files(), b.files());
    assert_eq!(a.library.playlists().unwrap(), [playlist]);
    assert!(!a.library.is_liked(&one.file).unwrap());

    a.library.remove_track(&two.file).unwrap();
    a.sync(&account);
    b.sync(&account);
    assert_eq!(b.files(), [one.file]);
}

#[test]
fn simultaneous_edits_both_survive() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    a.upload(1);
    b.upload(2);
    a.sync(&account);
    b.sync(&account);
    a.sync(&account);
    assert_eq!(a.files().len(), 2);
    assert_eq!(a.files(), b.files());
}

#[test]
fn settles_with_one_snapshot_per_device() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    for seed in 1..4 {
        a.upload(seed);
        a.sync(&account);
        b.upload(seed + 10);
        b.sync(&account);
    }
    a.sync(&account);
    let album = snapshots(&server, &account);
    assert_eq!(album.len(), 2);
    let stored = server
        .state()
        .files
        .keys()
        .filter(|f| f.ends_with(".bin"))
        .count();
    assert_eq!(stored, 2, "replaced snapshots are deleted");

    let uploads = server.calls("fileupload");
    for _ in 0..3 {
        assert_eq!(a.sync(&account), Default::default());
        assert_eq!(b.sync(&account), Default::default());
    }
    assert_eq!(
        server.calls("fileupload"),
        uploads,
        "idle syncs upload nothing"
    );
}

#[test]
fn joining_keeps_what_the_device_already_had() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    let mut b = Device::new(&server);
    a.upload(1);
    b.upload(2);
    let account = a.library.create_shared(hash(), &a.catbox).unwrap();
    b.library.join(&account, &b.catbox).unwrap();
    a.sync(&account);
    assert_eq!(a.files().len(), 2);
    assert_eq!(a.files(), b.files());
}

#[test]
fn nothing_readable_is_published() {
    let server = FakeCatbox::start(HASH);
    let (mut a, _, account) = pair(&server);
    a.library.create_playlist("secret name").unwrap();
    a.sync(&account);
    for name in snapshots(&server, &account) {
        let data = server.state().files[&name].clone();
        assert!(data.starts_with(b"CBXP"));
        assert!(!data.windows(6).any(|w| w == b"secret"));
    }
}

#[test]
fn a_wrong_key_does_not_join_or_change_anything() {
    let server = FakeCatbox::start(HASH);
    let (_, mut b, account) = pair(&server);
    let other = Account {
        userhash: "198f6bcd4621d373cade4e832".parse().unwrap(),
        ..account.clone()
    };
    let error = b.library.join(&other, &b.catbox).unwrap_err();
    assert!(matches!(error, Error::Decrypt), "{error}");
    b.sync(&account);
}

#[test]
fn a_foreign_file_is_reported_and_the_rest_still_syncs() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    {
        let mut state = server.state();
        state.files.insert("junk1.bin".into(), b"not ours".to_vec());
        state.files.insert("cover.jpg".into(), b"picture".to_vec());
        let album = state.albums.get_mut(&account.album).unwrap();
        album.push("junk1.bin".into());
        album.push("cover.jpg".into());
    }
    a.upload(1);
    a.library.sync(&account, &a.catbox).unwrap();
    let report = b.library.sync(&account, &b.catbox).unwrap();
    assert_eq!(b.files(), a.files());
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].0.as_str(), "junk1.bin");
    assert!(server.state().files.contains_key("junk1.bin"));
}

#[test]
fn an_empty_or_missing_album_is_an_error() {
    let server = FakeCatbox::start(HASH);
    let (mut a, _, account) = pair(&server);
    server
        .state()
        .albums
        .get_mut(&account.album)
        .unwrap()
        .clear();
    let error = a.library.sync(&account, &a.catbox).unwrap_err();
    assert!(matches!(error, Error::UnexpectedResponse(_)), "{error}");
    server.state().albums.clear();
    let error = a.library.sync(&account, &a.catbox).unwrap_err();
    assert!(matches!(error, Error::NotFound(_)), "{error}");
}

/// Whatever request breaks, with or without taking effect, the next sync must
/// deliver the change and clean up.
#[test]
fn recovers_from_a_failure_at_every_step() {
    for reqtype in ["fileupload", "addtoalbum", "removefromalbum", "deletefiles"] {
        for applied in [false, true] {
            let case = format!("{reqtype}, applied: {applied}");
            let server = FakeCatbox::start(HASH);
            let (mut a, mut b, account) = pair(&server);
            a.upload(1);
            server.state().failing.push(Failure { reqtype, applied });
            let _ = a.library.sync(&account, &a.catbox);
            assert!(server.state().failing.is_empty(), "{case}");

            a.sync(&account);
            a.sync(&account);
            b.sync(&account);
            assert_eq!(b.files(), a.files(), "{case}");
            assert_eq!(b.files().len(), 1, "{case}");
            assert_eq!(snapshots(&server, &account).len(), 1, "{case}");
        }
    }
}

#[test]
fn a_deleted_snapshot_is_uploaded_again() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    b.upload(1);
    b.sync(&account);
    let mine = snapshots(&server, &account)[0].clone();
    server
        .state()
        .albums
        .get_mut(&account.album)
        .unwrap()
        .retain(|f| *f != mine);
    assert!(a.sync(&account).published);
    assert_eq!(snapshots(&server, &account).len(), 2);
}

#[test]
fn the_same_file_is_uploaded_once() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    let track = a.upload(1);
    let copy = a.dir.path().join("copy.WAV");
    fs::write(&copy, wav(1)).unwrap();
    let outcome = a.library.upload(&copy, &a.catbox).unwrap();
    assert_eq!(outcome, AddOutcome::AlreadyThere(track));
    assert_eq!(server.calls("fileupload"), 1);
}

#[test]
fn files_that_are_not_audio_are_not_uploaded() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    for name in ["notes.txt", "fake.flac"] {
        let path = a.dir.path().join(name);
        fs::write(&path, b"just text").unwrap();
        assert!(a.library.upload(&path, &a.catbox).is_err(), "{name}");
    }
    assert_eq!(server.calls("fileupload"), 0);
}

#[test]
fn a_refused_upload_adds_nothing() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    a.catbox = client(&server, "198f6bcd4621d373cade4e832");
    let path = a.wav(1);
    let error = a.library.upload(&path, &a.catbox).unwrap_err();
    assert!(
        matches!(error, Error::Rejected { status: 412, .. }),
        "{error}"
    );
    assert!(a.files().is_empty());
}

#[test]
fn downloads_resume_and_are_verified() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    let track = a.upload(1);
    let dir = a.dir.path().join("tracks");
    let cache = Cache::open(&dir).unwrap();
    let part = dir.join(format!("{}.part", track.file));

    fs::write(&part, &wav(1)[..5000]).unwrap();
    let path = cache.fetch(&a.catbox, &track).unwrap();
    assert_eq!(fs::read(&path).unwrap(), wav(1));
    assert_eq!(server.state().ranges, ["bytes=5000-"]);
    assert!(!part.exists());

    // A complete partial file has nothing left to ask for.
    cache.remove(&track.file).unwrap();
    fs::write(&part, wav(1)).unwrap();
    assert_eq!(
        fs::read(cache.fetch(&a.catbox, &track).unwrap()).unwrap(),
        wav(1)
    );

    // Damage is noticed, and does not poison the next attempt.
    cache.remove(&track.file).unwrap();
    fs::write(&part, b"garbage").unwrap();
    let error = cache.fetch(&a.catbox, &track).unwrap_err();
    assert!(matches!(error, Error::Checksum(_)), "{error}");
    assert!(cache.get(&track.file).is_none());
    cache.fetch(&a.catbox, &track).unwrap();
}

#[test]
fn imports_files_uploaded_earlier() {
    let server = FakeCatbox::start(HASH);
    let mut a = Device::new(&server);
    server.state().files.insert("old123.wav".into(), wav(9));
    let cache = Cache::open(a.dir.path().join("tracks")).unwrap();
    let file: FileName = "old123.wav".parse().unwrap();
    let AddOutcome::Added(track) = a.library.import(&file, &a.catbox, &cache).unwrap() else {
        panic!()
    };
    assert_eq!((track.file, track.duration_ms), (file, 1000));
    assert_eq!(server.calls("fileupload"), 0);
}
