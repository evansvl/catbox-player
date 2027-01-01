use std::time::{Duration, Instant};

use fake_catbox::FakeCatbox;

use super::*;

const USERHASH: &str = "098f6bcd4621d373cade4e832";

fn core(dir: &Path, server: &str) -> Arc<Core> {
    let text = |name: &str| dir.join(name).to_string_lossy().into_owned();
    Core::open(&text("files"), &text("cache"), Some(server.into())).unwrap()
}

fn picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(1500, 1200, image::Rgb([200, 100, 50]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[test]
fn a_phone_joins_and_plays() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let (computer, phone) = (dir.path().join("computer"), dir.path().join("phone"));

    // The computer has a track, a like and a playlist.
    let first = core(&computer, &server.url);
    let code = first.create(USERHASH).unwrap();
    let song = dir.path().join("song.wav");
    std::fs::write(&song, fake_catbox::wav(7)).unwrap();
    let catbox = first.session().unwrap().catbox.clone();
    lock(&first.library).upload(&song, &catbox).unwrap();
    let file = first.songs().unwrap()[0].file.clone();
    first.set_liked(vec![file.clone()], true).unwrap();
    let list = first.create_playlist("Mine").unwrap();
    for _ in 0..2 {
        first.add_to_playlist(&list, vec![file.clone()]).unwrap();
    }
    first.sync().unwrap();

    let second = core(&phone, &server.url);
    assert!(matches!(second.play(&file), Err(Failure::Unknown(_))));
    second.join(&code).unwrap();
    let songs = second.songs().unwrap();
    assert_eq!(songs.len(), 1);
    assert!(songs[0].liked && !songs[0].on_device);
    assert_eq!(second.playlists().unwrap()[0].files, [file.as_str()]);

    // It arrives as it was, from any place.
    let bytes = std::fs::read(&song).unwrap();
    let sound = second.play(&file).unwrap();
    assert_eq!(sound.length(), bytes.len() as u64);
    let mut heard = Vec::new();
    loop {
        let part = sound.read(heard.len() as u64, 1000).unwrap();
        if part.is_empty() {
            break;
        }
        heard.extend(part);
    }
    assert!(heard == bytes);
    assert_eq!(sound.read(100, 10).unwrap(), bytes[100..110]);
    // Its last bytes are heard a moment before the file is complete.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !second.songs().unwrap()[0].on_device {
        assert!(Instant::now() < deadline, "never saved");
        std::thread::sleep(Duration::from_millis(5));
    }
    sound.cancel();

    // Started again, it needs no network for what it has.
    drop(server);
    let again = core(&phone, "http://127.0.0.1:1");
    assert!(matches!(again.sync(), Err(Failure::SignedOut)));
    again.resume(&code).unwrap();
    assert!(again.songs().unwrap()[0].on_device);
    assert_eq!(again.play(&file).unwrap().read(0, 4).unwrap(), b"RIFF");
    assert!(again.sync().is_err());
}

#[test]
fn lists_and_statistics_come_from_listening() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), &server.url);
    core.create(USERHASH).unwrap();
    let catbox = core.session().unwrap().catbox.clone();
    for seed in 1..=3 {
        let song = dir.path().join(format!("{seed}.wav"));
        std::fs::write(&song, fake_catbox::wav(seed)).unwrap();
        lock(&core.library).upload(&song, &catbox).unwrap();
    }
    let songs = core.songs().unwrap();
    assert!(songs.iter().all(|song| song.added > 0));
    let home = core.home().unwrap();
    assert_eq!((home.recent.len(), home.history.len()), (3, 0));
    core.add_listening(&songs[1].file, 90_000, true).unwrap();
    let home = core.home().unwrap();
    assert_eq!(home.history, [songs[1].file.as_str()]);
    assert_eq!(home.most_played, home.history);
    assert!(home.forgotten.is_empty());
    let stats = core.stats(Span::Month).unwrap();
    assert_eq!(
        (stats.seconds, stats.plays, stats.different_tracks),
        (90, 1, 1)
    );
    assert_eq!(stats.tracks[0].what, songs[1].file);
}

#[derive(Default)]
struct Told(Mutex<Vec<f32>>);

impl Progress for Told {
    fn sent(&self, done: f32) {
        lock(&self.0).push(done);
    }
}

#[test]
fn a_phone_adds_music() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let phone = core(&dir.path().join("phone"), &server.url);
    let computer = core(&dir.path().join("computer"), &server.url);
    let song = dir.path().join("From the phone.wav");
    std::fs::write(&song, fake_catbox::wav(5)).unwrap();
    let path = song.to_str().unwrap();
    let told = Arc::new(Told::default());
    let signed_out = phone.add(path, u64::MAX, told.clone());
    assert!(matches!(signed_out, Err(Failure::SignedOut)));

    let code = phone.create(USERHASH).unwrap();
    assert!(phone.add(path, u64::MAX, told.clone()).unwrap().new);
    assert_eq!(lock(&told.0).last(), Some(&1.0));
    assert!(
        !phone.add(path, u64::MAX, told.clone()).unwrap().new,
        "known"
    );
    let songs = phone.songs().unwrap();
    assert_eq!(songs.len(), 1);
    assert_eq!(songs[0].title, "From the phone");
    assert!(songs[0].on_device, "no need to download it");

    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "text").unwrap();
    let error = phone.add(notes.to_str().unwrap(), u64::MAX, told);
    assert!(error.is_err());

    phone.sync().unwrap();
    computer.join(&code).unwrap();
    assert_eq!(computer.songs().unwrap()[0].title, "From the phone");
}

#[test]
fn playlists_are_renamed_and_removed() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), &server.url);
    core.create(USERHASH).unwrap();
    let id = core.create_playlist("Mine").unwrap();
    core.rename_playlist(&id, "Yours").unwrap();
    assert_eq!(core.playlists().unwrap()[0].name, "Yours");
    core.remove_playlist(&id).unwrap();
    assert!(core.playlists().unwrap().is_empty());
    assert!(core.rename_playlist(&id, "Gone").is_err());
}

#[test]
fn an_album_has_one_cover() {
    let dir = tempfile::tempdir().unwrap();
    let track = |file: &str, album: &str| Track {
        file: file.parse().unwrap(),
        title: "Song".into(),
        artist: Some("X".into()),
        album: (!album.is_empty()).then(|| album.into()),
        genre: None,
        track_number: None,
        disc_number: None,
        duration_ms: 0,
        size: 0,
        sha256: String::new(),
        added: None,
        extra: Default::default(),
    };
    let (a, b, single) = (
        track("a.mp3", "Best"),
        track("b.mp3", "Best"),
        track("c.mp3", ""),
    );
    assert_eq!(covers::known(dir.path(), &a), None);
    assert_eq!(covers::keep(dir.path(), &b, None).unwrap(), None);
    assert_eq!(covers::known(dir.path(), &b), Some(None));
    let kept = covers::keep(dir.path(), &a, Some(picture()))
        .unwrap()
        .unwrap();
    assert_eq!(image::image_dimensions(&kept).unwrap(), (1000, 800));
    assert_eq!(covers::known(dir.path(), &b), Some(Some(kept.clone())));
    assert_eq!(covers::known(dir.path(), &single), None);

    // The phone went off while it was being written.
    std::fs::write(kept, "").unwrap();
    assert_eq!(covers::known(dir.path(), &a), None);
}

#[test]
fn a_phone_changes_and_shares_the_library() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let phone = core(dir.path(), &server.url);
    phone.create(USERHASH).unwrap();
    struct Quiet;
    impl Progress for Quiet {
        fn sent(&self, _: f32) {}
    }
    for seed in 1..4 {
        let path = dir.path().join(format!("song {seed}.wav"));
        std::fs::write(&path, fake_catbox::wav(seed)).unwrap();
        let path = path.to_string_lossy();
        assert!(phone.add(&path, 1 << 30, Arc::new(Quiet)).unwrap().new);
    }
    let files: Vec<_> = phone.songs().unwrap().into_iter().map(|s| s.file).collect();

    phone
        .edit(&files[0], " New ", "A feat. B", "", "Pop; Rock")
        .unwrap();
    let song = phone.songs().unwrap().into_iter();
    let song = song.clone().find(|s| s.file == files[0]).unwrap();
    assert_eq!(
        (song.title.as_str(), song.genre.as_str()),
        ("New", "Pop; Rock")
    );
    assert_eq!(song.genres, ["Pop", "Rock"]);
    phone.edit(&files[0], "", "", "", "").unwrap();
    assert!(phone.songs().unwrap().iter().any(|s| s.title == "New"));

    let list = phone.create_playlist("Mine").unwrap();
    phone.add_to_playlist(&list, files.clone()).unwrap();
    phone
        .move_in_playlist(&list, &files[2], Some(files[0].clone()))
        .unwrap();
    phone.move_in_playlist(&list, &files[0], None).unwrap();
    let moved = [&files[2], &files[1], &files[0]].map(Clone::clone);
    assert_eq!(phone.playlists().unwrap()[0].files, moved);

    let page = phone.share_playlist(&list).unwrap();
    assert!(page.starts_with(&server.url));
    assert_eq!(phone.playlists().unwrap()[0].page, Some(page.clone()));
    assert_eq!(phone.share_playlist(&list).unwrap(), page);
    phone.stop_sharing(&list).unwrap();
    assert_eq!(phone.playlists().unwrap()[0].page, None);
    assert!(phone.link(&files[0]).unwrap().ends_with(&files[0]));

    assert!(!phone.has_added_lyrics(&files[0]).unwrap());
    phone
        .set_lyrics(&files[0], Some("[00:01.00]One".into()))
        .unwrap();
    assert!(phone.has_added_lyrics(&files[0]).unwrap());
    assert_eq!(
        phone.lyrics(&files[0], false).unwrap()[0].time_ms,
        Some(1000)
    );

    phone.remove(files[..2].to_vec()).unwrap();
    assert_eq!(phone.songs().unwrap().len(), 1);
}

#[test]
fn a_phone_reads_looks_of_the_computer() {
    let dir = tempfile::tempdir().unwrap();
    let book = looks::LookBook::open(&dir.path().to_string_lossy());
    for look in book.list() {
        let view = book.read(&look.text);
        assert_eq!(view.problems, [""; 0], "{}", look.name);
        let solid = |color: &u32| color >> 24 == 255;
        assert!(view.background.iter().all(solid) && solid(&view.bar));
    }
    let usual = book.read(&book.current());
    assert_eq!(usual.background, [0xFF11_1215]);
    assert_eq!((usual.corners, usual.lyrics_size), (1.0, 1.0));

    let text = book.with(&book.current(), "colors", "accent", "cover #ff0000");
    let text = book.with(&text, "phone", "corners", "0.5");
    let view = book.read(&book.choose(&text).unwrap());
    assert!(view.accent_of_cover && view.corners == 0.5);
    assert_eq!(view.accent, 0xFFFF_0000);
    // It is kept when another takes its place.
    let gold = book.list()[0].text.clone();
    book.choose(&gold).unwrap();
    let own: Vec<_> = book.list().into_iter().filter(|l| l.own).collect();
    assert_eq!(own.len(), 1);
    book.remove(&own[0].name).unwrap();
    assert!(book.remove("Gold").is_err());
}

#[test]
fn the_filter_works_on_samples_of_android() {
    let filter = sound::SoundFilter::new();
    let tone: Vec<u8> = (0..48_000)
        .map(|i| (f64::from(i) * 0.13).sin() * 8000.0)
        .flat_map(|s| [s as i16; 2])
        .flat_map(i16::to_le_bytes)
        .collect();
    let loudest = |sound: &[u8]| {
        let (samples, _) = sound[sound.len() / 2..].as_chunks::<2>();
        samples.iter().map(|b| i16::from_le_bytes(*b)).max()
    };
    filter.start(48_000, 2);
    assert_eq!(filter.process(tone.clone()), tone);
    // About 1 kHz; the boost makes all else quieter instead.
    filter.set_bands(vec![0.0, 0.0, 0.0, 0.0, 0.0, 12.0]);
    let raised = loudest(&filter.process(tone.clone())).unwrap();
    assert!((7500..8500).contains(&raised), "{raised}");
    filter.set_bands(vec![0.0, 0.0, 0.0, 0.0, 0.0, -12.0]);
    filter.start(48_000, 2);
    let lowered = loudest(&filter.process(tone)).unwrap();
    assert!((1800..2300).contains(&lowered), "{lowered}");
}

#[test]
fn playlists_can_be_kept_on_the_phone() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let computer = core(&dir.path().join("computer"), &server.url);
    let code = computer.create(USERHASH).unwrap();
    let mut files = Vec::new();
    for seed in 1..=4 {
        let song = dir.path().join(format!("Song {seed}.wav"));
        std::fs::write(&song, fake_catbox::wav(seed)).unwrap();
        let added = computer.add(song.to_str().unwrap(), 0, Arc::new(Told::default()));
        files.push(added.unwrap().file);
    }
    let list = |places: &[usize]| places.iter().map(|i| files[*i].clone()).collect::<Vec<_>>();
    let road = computer.create_playlist("Road").unwrap();
    computer.add_to_playlist(&road, list(&[2, 0])).unwrap();
    let home = computer.create_playlist("Home").unwrap();
    computer.add_to_playlist(&home, list(&[0, 1])).unwrap();
    computer.sync().unwrap();

    let phone = core(&dir.path().join("phone"), &server.url);
    phone.join(&code).unwrap();
    let kept = phone.kept(vec![road.clone()]).unwrap();
    assert_eq!((kept.files, kept.bytes), (list(&[2, 0]), 0));
    for song in &kept.missing {
        phone.download(&song.file).unwrap().finish().unwrap();
    }
    phone.download(&files[3]).unwrap().finish().unwrap();
    let here = phone.kept(vec![road.clone()]).unwrap();
    assert!(here.missing.is_empty());
    assert!(here.bytes > 0 && here.bytes < phone.cache_used().unwrap());

    // A song of both counts once.
    let both = phone.kept(vec![road.clone(), home.clone()]).unwrap();
    assert_eq!(both.files.len(), 3);
    assert_eq!(both.missing.len(), 1);
    assert_eq!(both.missing[0].file, files[1]);

    // Others make room for them.
    phone.trim_cache(here.bytes, here.files).unwrap();
    assert_eq!(phone.cache_used().unwrap(), here.bytes);
    assert!(phone.kept(vec![road.clone()]).unwrap().missing.is_empty());

    phone.forget(list(&[2])).unwrap();
    let left = phone.kept(vec![road, "gone".into()]).unwrap();
    assert_eq!(left.missing.len(), 1);
    assert_eq!(left.missing[0].file, files[2]);
}

#[test]
fn all_music_can_be_kept_on_the_phone() {
    let server = FakeCatbox::start(USERHASH);
    let dir = tempfile::tempdir().unwrap();
    let computer = core(&dir.path().join("computer"), &server.url);
    let code = computer.create(USERHASH).unwrap();
    let told = Arc::new(Told::default());
    let mut files = Vec::new();
    for seed in 1..=3 {
        let song = dir.path().join(format!("Song {seed}.wav"));
        std::fs::write(&song, fake_catbox::wav(seed)).unwrap();
        let added = computer.add(song.to_str().unwrap(), 0, told.clone());
        files.push(added.unwrap().file);
    }
    computer.set_liked(vec![files[2].clone()], true).unwrap();
    computer.sync().unwrap();

    let home = dir.path().join("phone");
    let phone = core(&home, &server.url);
    phone.join(&code).unwrap();
    let missing = phone.missing().unwrap();
    assert_eq!((missing.len(), &missing[0].file), (3, &files[2]));
    assert_eq!(missing[0].size, fake_catbox::wav(3).len() as u64);
    for song in &missing {
        phone.download(&song.file).unwrap().finish().unwrap();
    }
    assert!(phone.missing().unwrap().is_empty());
    let stopped = phone.download(&files[0]).unwrap();
    stopped.cancel();
    stopped.finish().expect("it is there already");

    computer.remove(vec![files[0].clone()]).unwrap();
    computer.sync().unwrap();
    phone.sync().unwrap();
    let all = phone.cache_used().unwrap();
    phone.forget_removed().unwrap();
    assert!(phone.cache_used().unwrap() < all);
    assert!(phone.missing().unwrap().is_empty());

    let (old, new) = (home.join("cache/tracks"), home.join("files/tracks"));
    // The next song is on its way while all is deleted.
    phone.trim_cache(0, vec![files[1].clone()]).unwrap();
    let long = dir.path().join("Long.wav");
    let sound = [fake_catbox::wav(4), vec![0; 600_000]].concat();
    std::fs::write(&long, sound).unwrap();
    let added = computer.add(long.to_str().unwrap(), 0, told.clone());
    let long = added.unwrap().file;
    computer.sync().unwrap();
    phone.sync().unwrap();
    server.state().speed = Some(200_000);
    phone.prefetch(&long).unwrap();
    let wait_for = |file: String| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !new.join(&file).exists() {
            assert!(std::time::Instant::now() < end, "no {file}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait_for(format!("{long}.part"));
    phone.trim_cache(0, Vec::new()).unwrap();
    assert!(!new.join(&files[1]).exists());
    wait_for(long);
    server.state().speed = None;
    for file in &files[1..] {
        phone.download(file).unwrap().finish().unwrap();
    }

    // An update finds the music where 0.3.0 had it.
    drop(phone);
    std::fs::rename(&new, &old).unwrap();
    let phone = core(&home, &server.url);
    assert!(phone.missing().unwrap().is_empty() && !old.exists());
    std::fs::write(new.join("aaaaaa.mp3.part"), "half").unwrap();
    phone.trim_cache(0, vec![files[1].clone()]).unwrap();
    assert_eq!(std::fs::read_dir(&new).unwrap().count(), 1);
}
