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
    first.set_liked(&file, true).unwrap();
    let list = first.create_playlist("Mine").unwrap();
    first.add_to_playlist(&list, &file).unwrap();
    first.add_to_playlist(&list, &file).unwrap();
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
