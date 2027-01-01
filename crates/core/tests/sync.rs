use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use catbox_core::cache::Cache;
use catbox_core::media::{NewTags, write_tags};
use catbox_core::{
    Account, AddOutcome, Catbox, Downloader, Endpoints, Error, FileName, Library, Track, Userhash,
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
    Catbox::new(hash.parse().unwrap(), Endpoints::at(&server.url)).unwrap()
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
    let mut playlist = b.library.create_playlist("Café").unwrap();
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
fn lyrics_travel_with_the_library() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    fs::write(a.dir.path().join("song 1.lrc"), "\u{feff}[00:01.00]Été\n").unwrap();
    let one = a.upload(1).file;
    let two = a.upload(2).file;
    a.library.set_lyrics(&two, Some("words")).unwrap();
    a.sync(&account);
    b.sync(&account);
    let lyrics = |d: &Device, file| d.library.lyrics(file).unwrap();
    assert_eq!(lyrics(&b, &one).as_deref(), Some("[00:01.00]Été"));
    assert_eq!(lyrics(&b, &two).as_deref(), Some("words"));

    b.library.set_lyrics(&one, None).unwrap();
    b.library.remove_track(&two).unwrap();
    b.sync(&account);
    a.sync(&account);
    assert_eq!((lyrics(&a, &one), lyrics(&a, &two)), (None, None));
}

#[test]
fn a_track_is_measured_once_for_all_devices() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    let file = a.upload(1).file;
    let loudness = catbox_core::Loudness {
        gain: -7.5,
        peak: Some(0.98),
        album_gain: None,
        album_peak: None,
    };
    a.library.set_loudness(&file, &loudness).unwrap();
    a.sync(&account);
    b.sync(&account);
    assert_eq!(b.library.loudness().unwrap().get(&file), Some(&loudness));
    b.library.remove_track(&file).unwrap();
    assert!(b.library.loudness().unwrap().is_empty());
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

/// Text that does not get smaller when it is packed.
fn noise(length: usize) -> String {
    let mut state = 1u64;
    let next = |_| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        char::from(b'a' + (state >> 33) as u8 % 26)
    };
    (0..length).map(next).collect()
}

/// A pair whose library is big enough for changes to be sent alone.
fn big_pair(server: &FakeCatbox) -> (Device, Device, Account, FileName) {
    let (mut a, mut b, account) = pair(server);
    let file = a.upload(1).file;
    a.library.set_lyrics(&file, Some(&noise(50_000))).unwrap();
    a.sync(&account);
    b.library.create_playlist("Mine").unwrap();
    b.sync(&account);
    (a, b, account, file)
}

fn sizes(server: &FakeCatbox, account: &Account) -> Vec<usize> {
    let names = snapshots(server, account);
    let state = server.state();
    names.iter().map(|name| state.files[name].len()).collect()
}

#[test]
fn small_changes_are_sent_alone() {
    use catbox_core::Period;
    use std::time::Duration;

    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account, file) = big_pair(&server);
    let whole = snapshots(&server, &account);
    assert_eq!(whole.len(), 2);
    let minute = Duration::from_secs(60);
    for i in 1..=5 {
        a.library.add_listening(&file, minute, true, i).unwrap();
        b.library.add_listening(&file, minute, true, i).unwrap();
        // At once, before either knows of the other.
        a.sync(&account);
        b.sync(&account);
        a.sync(&account);
        for device in [&a, &b] {
            let plays = device.library.plays(Period::AllTime).unwrap()[&file];
            assert_eq!((plays.count, plays.seconds), (2 * i as u32, 120 * i as u64));
        }
        let now = snapshots(&server, &account);
        assert_eq!(now.len(), 4, "{now:?}");
        assert!(whole.iter().all(|name| now.contains(name)));
    }
    let small = sizes(&server, &account).into_iter().filter(|n| *n < 1000);
    assert_eq!(small.count(), 2);
    let stored = server
        .state()
        .files
        .keys()
        .filter(|f| f.ends_with(".bin"))
        .count();
    assert_eq!(stored, 4, "replaced snapshots are deleted");

    // All of it is there for a new device.
    let mut c = Device::new(&server);
    c.library.join(&account, &c.catbox).unwrap();
    assert_eq!(c.files(), a.files());
    assert_eq!(c.library.plays(Period::AllTime).unwrap()[&file].count, 10);
    assert_eq!(c.library.playlists().unwrap().len(), 1);
}

#[test]
fn many_changes_make_a_new_whole_snapshot() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account, file) = big_pair(&server);
    a.library.set_liked(&file, true).unwrap();
    a.sync(&account);
    assert_eq!(snapshots(&server, &account).len(), 3);
    a.library.set_lyrics(&file, Some(&noise(60_000))).unwrap();
    a.sync(&account);
    assert_eq!(snapshots(&server, &account).len(), 2);
    assert_eq!(server.state().files.len(), 3, "a track and two snapshots");
    b.sync(&account);
    assert!(b.library.is_liked(&file).unwrap());
    assert_eq!(b.library.lyrics(&file).unwrap().unwrap().len(), 60_000);
}

#[test]
fn whichever_snapshot_is_deleted_all_is_uploaded_again() {
    for which in 0..2 {
        let server = FakeCatbox::start(HASH);
        let (mut a, _, account, file) = big_pair(&server);
        let others = snapshots(&server, &account);
        a.library.set_liked(&file, true).unwrap();
        a.sync(&account);
        let all = snapshots(&server, &account);
        let small = all.iter().find(|name| !others.contains(name)).unwrap();
        let gone = [small, &others[0]][which].clone();
        let album = account.album.as_str();
        let keep = |f: &String| *f != gone;
        server.state().albums.get_mut(album).unwrap().retain(keep);
        assert!(a.sync(&account).published);
        assert_eq!(snapshots(&server, &account).len(), 2, "{which}");

        let mut c = Device::new(&server);
        c.library.join(&account, &c.catbox).unwrap();
        assert!(c.library.is_liked(&file).unwrap());
    }
}

#[test]
fn a_blank_library_is_replaced_with_the_next_change() {
    for content in [None, Some(Vec::new())] {
        let server = FakeCatbox::start(HASH);
        let (mut a, _, account, file) = big_pair(&server);
        a.sync(&account);
        // Both devices' copies are still listed, but cannot be read.
        for name in snapshots(&server, &account) {
            match &content {
                Some(data) => server.state().files.insert(name, data.clone()),
                None => server.state().files.remove(&name),
            };
        }
        a.library.set_liked(&file, true).unwrap();
        assert!(a.sync(&account).published);
        let mut c = Device::new(&server);
        c.library.join(&account, &c.catbox).unwrap();
        assert!(c.library.is_liked(&file).unwrap());
        assert_eq!(c.files(), a.files());
    }
}

#[test]
fn an_older_copy_of_the_library_catches_up() {
    let server = FakeCatbox::start(HASH);
    let (mut a, _, account, file) = big_pair(&server);
    let database = a.dir.path().join("library.db");
    let copy = a.dir.path().join("copy.db");
    drop(std::mem::replace(
        &mut a.library,
        Library::open(&a.dir.path().join("other.db")).unwrap(),
    ));
    fs::copy(&database, &copy).unwrap();
    a.library = Library::open(&database).unwrap();
    a.library.set_liked(&file, true).unwrap();
    a.sync(&account);

    a.library = Library::open(&copy).unwrap();
    a.library.create_playlist("New").unwrap();
    a.sync(&account);
    a.sync(&account);
    assert!(a.library.is_liked(&file).unwrap());
    assert_eq!(snapshots(&server, &account).len(), 2);
    let mut c = Device::new(&server);
    c.library.join(&account, &c.catbox).unwrap();
    assert!(c.library.is_liked(&file).unwrap());
    assert_eq!(c.library.playlists().unwrap().len(), 2);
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
            server.state().failing.push(Failure {
                reqtype,
                applied,
                silent: false,
            });
            let _ = a.library.sync(&account, &a.catbox);
            assert!(server.state().failing.is_empty(), "{case}");

            a.sync(&account);
            a.sync(&account);
            b.sync(&account);
            assert_eq!(b.files(), a.files(), "{case}");
            assert_eq!(b.files().len(), 1, "{case}");
            assert_eq!(snapshots(&server, &account).len(), 1, "{case}");

            // The same for changes that are sent alone.
            let server = FakeCatbox::start(HASH);
            let (mut a, mut b, account, file) = big_pair(&server);
            a.library.set_liked(&file, true).unwrap();
            a.sync(&account);
            a.upload(2);
            server.state().failing.push(Failure {
                reqtype,
                applied,
                silent: false,
            });
            let _ = a.library.sync(&account, &a.catbox);
            assert!(server.state().failing.is_empty(), "{case}");
            a.sync(&account);
            a.sync(&account);
            b.sync(&account);
            assert_eq!(b.files(), a.files(), "{case}");
            assert_eq!(b.files().len(), 2, "{case}");
            assert_eq!(snapshots(&server, &account).len(), 3, "{case}");
        }
    }
}

/// Catbox sometimes takes an upload and answers 200 with nothing.
#[test]
fn an_empty_answer_is_temporary() {
    for applied in [false, true] {
        let server = FakeCatbox::start(HASH);
        let (mut a, mut b, account) = pair(&server);
        a.upload(1);
        server.state().failing.push(Failure {
            reqtype: "fileupload",
            applied,
            silent: true,
        });
        let error = a.library.sync(&account, &a.catbox).unwrap_err();
        assert!(matches!(error, Error::NoAnswer), "{error}");
        assert!(error.is_transient());

        a.sync(&account);
        b.sync(&account);
        assert_eq!(b.files(), a.files());
        assert_eq!(b.files().len(), 1);
    }
}

/// When it is short of space, catbox may give an address with nothing there.
#[test]
fn a_blank_upload_replaces_nothing() {
    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    let before = snapshots(&server, &account);

    server.state().blank = 1;
    let path = a.wav(1);
    let error = a.library.upload(&path, &a.catbox).unwrap_err();
    assert!(matches!(error, Error::NotKept), "{error}");
    assert!(a.files().is_empty());

    a.upload(1);
    server.state().blank = 1;
    let error = a.library.sync(&account, &a.catbox).unwrap_err();
    assert!(matches!(error, Error::NotKept), "{error}");
    assert_eq!(snapshots(&server, &account), before);

    a.sync(&account);
    b.sync(&account);
    assert_eq!(b.files(), a.files());
    assert_eq!(b.files().len(), 1);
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

    server.state().ranges.clear();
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

mod streaming {
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use catbox_core::Downloader;

    use super::*;

    fn downloader(a: &Device) -> Downloader {
        let cache = Cache::open(a.dir.path().join("tracks")).unwrap();
        Downloader::new(a.catbox.clone(), Arc::new(cache))
    }

    #[test]
    fn reads_while_downloading_then_from_the_cache() {
        let server = FakeCatbox::start(HASH);
        let mut a = Device::new(&server);
        let track = a.upload(1);
        let downloader = downloader(&a);

        let mut first = downloader.open(&track, Arc::default()).unwrap();
        let mut second = downloader.open(&track, Arc::default()).unwrap();
        let mut data = Vec::new();
        second.seek(SeekFrom::End(-10)).unwrap();
        second.read_to_end(&mut data).unwrap();
        assert_eq!(data, wav(1)[wav(1).len() - 10..]);
        data.clear();
        first.read_to_end(&mut data).unwrap();
        assert_eq!(data, wav(1));

        // Finishing (checksum, rename) comes after the last byte.
        let deadline = Instant::now() + Duration::from_secs(5);
        while downloader.cache().get(&track.file).is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        server.state().files.clear();
        data.clear();
        let mut cached = downloader.open(&track, Arc::default()).unwrap();
        cached.read_to_end(&mut data).unwrap();
        assert_eq!(data, wav(1));
    }

    #[test]
    fn failure_and_cancellation_end_the_wait() {
        let server = FakeCatbox::start(HASH);
        let mut a = Device::new(&server);
        let track = a.upload(1);
        let downloader = downloader(&a);
        {
            // Holding the server's lock stalls the download.
            let mut state = server.state();
            let cancel = Arc::new(AtomicBool::new(false));
            let mut reader = downloader.open(&track, cancel.clone()).unwrap();
            let waiting = std::thread::spawn(move || reader.read(&mut [0; 10]));
            cancel.store(true, Ordering::Relaxed);
            assert!(waiting.join().unwrap().is_err());
            state.files.clear();
        }
        let mut reader = downloader.open(&track, Arc::default()).unwrap();
        let error = reader.read(&mut [0; 10]).unwrap_err();
        assert!(error.to_string().contains("not found"), "{error}");
    }

    #[test]
    fn trimming_drops_the_least_recently_used() {
        let server = FakeCatbox::start(HASH);
        let mut a = Device::new(&server);
        let tracks: Vec<_> = (1..5).map(|seed| a.upload(seed)).collect();
        let cache = Cache::open(a.dir.path().join("tracks")).unwrap();
        for (age, track) in tracks.iter().enumerate() {
            let path = cache.fetch(&a.catbox, track).unwrap();
            let time = std::time::SystemTime::now() - Duration::from_secs(100 - age as u64);
            let file = fs::OpenOptions::new().append(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        }
        cache.touch(&tracks[1].file);
        let size = tracks[0].size;
        cache.trim(size * 2, &[tracks[0].file.clone()]).unwrap();
        let left: Vec<bool> = tracks
            .iter()
            .map(|t| cache.get(&t.file).is_some())
            .collect();
        assert_eq!(left, [true, true, false, false]);
    }
}

#[test]
fn listening_on_two_devices_adds_up() {
    use catbox_core::Period;
    use std::time::Duration;

    let server = FakeCatbox::start(HASH);
    let (mut a, mut b, account) = pair(&server);
    let file: FileName = "a.mp3".parse().unwrap();
    let minute = Duration::from_secs(60);
    a.library.add_listening(&file, minute, true, 1000).unwrap();
    b.library.add_listening(&file, minute, true, 2000).unwrap();
    b.library.add_listening(&file, minute, false, 1500).unwrap();
    a.sync(&account);
    b.sync(&account);
    a.sync(&account);
    for device in [&a, &b] {
        let plays = device.library.plays(Period::AllTime).unwrap()[&file];
        assert_eq!((plays.count, plays.seconds, plays.last), (2, 180, 2000));
    }
}

#[test]
fn a_shared_playlist_follows_changes_and_can_be_taken_back() {
    let server = FakeCatbox::start(HASH);
    let mut device = Device::new(&server);
    let tracks = [device.upload(1), device.upload(2)];
    let mut playlist = device.library.create_playlist("Mix").unwrap();
    assert!(
        device
            .library
            .share_playlist(&playlist.id, &device.catbox)
            .is_err()
    );

    playlist.tracks.push(tracks[0].file.clone());
    device.library.save_playlist(&playlist).unwrap();
    let url = device
        .library
        .share_playlist(&playlist.id, &device.catbox)
        .unwrap();
    let album = url.rsplit('/').next().unwrap().to_owned();
    assert_eq!(server.state().albums[&album], [tracks[0].file.to_string()]);

    let mut playlist = device.library.playlists().unwrap().remove(0);
    assert_eq!(playlist.shared.as_deref(), Some(album.as_str()));
    playlist.tracks.push(tracks[1].file.clone());
    device.library.save_playlist(&playlist).unwrap();
    let again = device
        .library
        .share_playlist(&playlist.id, &device.catbox)
        .unwrap();
    assert_eq!(again, url, "the address stays");
    assert_eq!(server.state().albums[&album].len(), 2);

    device
        .library
        .stop_sharing(&playlist.id, &device.catbox)
        .unwrap();
    assert!(server.state().albums.is_empty());
    assert_eq!(device.library.playlists().unwrap()[0].shared, None);
    assert_eq!(server.state().files.len(), 2, "tracks stay");
}

#[test]
fn an_upload_tells_how_far_it_is() {
    let fake = FakeCatbox::start(HASH);
    let mut device = Device::new(&fake);
    let path = device.dir.path().join("long.wav");
    std::fs::write(&path, wav(7)).unwrap();
    let (sender, told) = std::sync::mpsc::channel();
    let progress = move |done| sender.send(done).unwrap();
    device
        .library
        .upload_watched(&path, &device.catbox, progress)
        .unwrap();
    let told: Vec<f32> = told.iter().collect();
    assert!(told.is_sorted());
    assert_eq!(told.last(), Some(&1.0));
}

#[test]
fn genre_and_cover_come_with_the_start_of_a_file() {
    let server = FakeCatbox::start(HASH);
    let mut device = Device::new(&server);
    // One silent frame, many times over, is an mp3.
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    let path = device.dir.path().join("song.mp3");
    fs::write(&path, frame.repeat(3000)).unwrap();
    let tags = NewTags {
        title: "Song (feat. C)".into(),
        artist: "A & B".into(),
        genre: "Rock; Indie".into(),
        cover: Some(vec![7; 100_000]),
        ..NewTags::default()
    };
    write_tags(&path, &tags).unwrap();
    let track = match device.library.upload(&path, &device.catbox).unwrap() {
        AddOutcome::Added(track) => track,
        other => panic!("{other:?}"),
    };
    assert_eq!(track.artists(), ["A", "B", "C"]);
    assert_eq!(track.genres(), ["Rock", "Indie"]);
    assert!(track.matches("genre:indie artist:c song") && !track.matches("genre:pop"));

    let cache = Arc::new(Cache::open(device.dir.path().join("cache")).unwrap());
    let downloader = Downloader::new(device.catbox.clone(), cache);
    let embedded = downloader.peek(&track).unwrap();
    assert_eq!(embedded.genre, track.genre);
    assert_eq!(embedded.cover.map(|c| c.len()), Some(100_000));
}

/// Puts a file of that size on the server. Its bytes are no sound.
fn big_track(server: &FakeCatbox, name: &str, size: usize) -> (Track, Vec<u8>) {
    let step = name.len() + usize::from(name.as_bytes()[0]);
    let data: Vec<u8> = (0..size).map(|i| (i * step / 7 + i / 251) as u8).collect();
    let sha256 = <sha2::Sha256 as sha2::Digest>::digest(&data);
    let sha256: String = sha256.iter().map(|b| format!("{b:02x}")).collect();
    server.state().files.insert(name.into(), data.clone());
    let track = serde_json::json!({
        "file": name, "title": name, "sha256": sha256, "size": size,
    });
    (serde_json::from_value(track).unwrap(), data)
}

#[test]
fn a_big_track_comes_over_several_connections() {
    let server = FakeCatbox::start(HASH);
    let device = Device::new(&server);
    let (track, data) = big_track(&server, "aaaaaa.flac", 3_000_000);
    let dir = device.dir.path().join("tracks");
    let cache = Cache::open(&dir).unwrap();
    fs::write(dir.join("aaaaaa.flac.part"), &data[..1000]).unwrap();

    // One connection would need six seconds.
    server.state().speed = Some(500_000);
    let start = std::time::Instant::now();
    let path = cache.fetch(&device.catbox, &track).unwrap();
    let time = start.elapsed();
    assert!(fs::read(path).unwrap() == data, "in the right order");
    assert!(time.as_secs_f32() < 4.0, "{time:?}");
    let ranges = server.state().ranges.clone();
    assert!(ranges.contains(&"bytes=1000-132071".into()), "{ranges:?}");
    assert!(ranges.len() > 4, "{ranges:?}");

    let (mut track, _) = big_track(&server, "bbbbbb.flac", 1_000_000);
    track.size += 1;
    let path = cache.fetch(&device.catbox, &track).unwrap();
    assert_eq!(fs::metadata(path).unwrap().len(), 1_000_000, "a wrong size");
    server.state().files.clear();
    let gone = cache.fetch(&device.catbox, &big_track(&server, "cccccc.flac", 9).0);
    assert!(gone.is_ok());
    let (track, _) = big_track(&server, "dddddd.flac", 1_000_000);
    server.state().files.clear();
    let error = cache.fetch(&device.catbox, &track).unwrap_err();
    assert!(matches!(error, Error::NotFound(_)), "{error}");
}

#[test]
fn the_track_that_plays_is_downloaded_first() {
    use catbox_core::Downloader;
    use std::io::Read;
    use std::sync::Arc;

    let server = FakeCatbox::start(HASH);
    let device = Device::new(&server);
    let (next, next_data) = big_track(&server, "aaaaaa.flac", 2_000_000);
    let (played, played_data) = big_track(&server, "bbbbbb.flac", 2_000_000);
    let cache = Arc::new(Cache::open(device.dir.path().join("tracks")).unwrap());
    let downloader = Downloader::new(device.catbox.clone(), cache.clone());
    server.state().speed = Some(500_000);

    downloader.prefetch(&next);
    let mut reader = downloader.open(&played, Arc::default()).unwrap();
    // Asked for later, but nobody plays it.
    downloader.prefetch(&next);
    let mut data = Vec::new();
    reader.read_to_end(&mut data).unwrap();
    assert!(data == played_data);
    assert!(cache.get(&next.file).is_none(), "it had to wait");

    // The download is over, though its reader is still there.
    let mut data = Vec::new();
    let mut reader = downloader.open_behind(&next, Arc::default()).unwrap();
    reader.read_to_end(&mut data).unwrap();
    assert!(data == next_data);
}

#[test]
fn a_change_of_a_playlist_keeps_what_others_did() {
    let server = FakeCatbox::start(HASH);
    let mut device = Device::new(&server);
    let tracks = [device.upload(1), device.upload(2)];
    let old = device.library.create_playlist("Mix").unwrap();
    let add = |device: &mut Device, i: usize| {
        let file = tracks[i].file.clone();
        device
            .library
            .edit_playlist(&old.id, |p| p.tracks.push(file))
            .unwrap()
    };
    assert!(add(&mut device, 0));
    assert!(add(&mut device, 1));
    let now = device.library.playlists().unwrap().remove(0);
    assert_eq!((now.id.as_str(), now.tracks.len()), (old.id.as_str(), 2));

    device.library.remove_playlist(&old.id).unwrap();
    assert!(!add(&mut device, 0), "it does not come back");
    assert!(device.library.playlists().unwrap().is_empty());
}

#[test]
fn a_track_for_later_can_be_stopped_and_lets_others_go_first() {
    use catbox_core::Downloader;
    use std::io::Read;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let server = FakeCatbox::start(HASH);
    let device = Device::new(&server);
    let (later, later_data) = big_track(&server, "aaaaaa.flac", 3_000_000);
    let (played, _) = big_track(&server, "bbbbbb.flac", 1_000_000);
    let cache = Arc::new(Cache::open(device.dir.path().join("tracks")).unwrap());
    let downloader = Downloader::new(device.catbox.clone(), cache.clone());
    server.state().speed = Some(300_000);

    let cancel = Arc::new(AtomicBool::new(false));
    let waiting = std::thread::spawn({
        let (downloader, later, cancel) = (downloader.clone(), later.clone(), cancel.clone());
        move || downloader.fetch(&later, &cancel)
    });
    std::thread::sleep(Duration::from_millis(600));
    cancel.store(true, Ordering::Relaxed);
    assert!(waiting.join().unwrap().is_err());
    std::thread::sleep(Duration::from_millis(700));
    let asked = server.state().ranges.len();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(server.state().ranges.len(), asked, "it asks for no more");
    let part = device.dir.path().join("tracks/aaaaaa.flac.part");
    let kept = fs::metadata(&part).unwrap().len();
    assert!(kept > 0 && kept < 3_000_000, "{kept}");

    // It goes on from there, but after what is played.
    let waiting = std::thread::spawn({
        let (downloader, later) = (downloader.clone(), later.clone());
        move || downloader.fetch(&later, &AtomicBool::new(false))
    });
    let mut reader = downloader.open(&played, Arc::default()).unwrap();
    reader.read_to_end(&mut Vec::new()).unwrap();
    assert!(cache.get(&later.file).is_none(), "it had to wait");
    drop(reader);
    server.state().speed = None;
    waiting.join().unwrap().unwrap();
    assert!(fs::read(cache.get(&later.file).unwrap()).unwrap() == later_data);

    // One that is stopped while somebody plays it arrives all the same.
    cache.remove(&later.file).unwrap();
    server.state().speed = Some(1_000_000);
    let mut reader = downloader.open(&later, Arc::default()).unwrap();
    assert!(downloader.fetch(&later, &AtomicBool::new(true)).is_err());
    let mut data = Vec::new();
    reader.read_to_end(&mut data).unwrap();
    assert!(data == later_data);
}
