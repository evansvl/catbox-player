use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use fake_catbox::{FakeCatbox, wav};

const HASH: &str = "098f6bcd4621d373cade4e832";

fn run(server: &FakeCatbox, dir: &Path, stdin: &str, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_catbox-player"))
        .args(args)
        .env("CATBOX_PLAYER_DIR", dir)
        .env("CATBOX_PLAYER_SERVER", &server.url)
        .env_remove("CATBOX_USERHASH")
        .env_remove("CATBOX_PAIR_CODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that asks for nothing may exit before reading.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn ok(server: &FakeCatbox, dir: &Path, stdin: &str, args: &[&str]) -> String {
    let output = run(server, dir, stdin, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn two_devices_share_a_library() {
    let server = FakeCatbox::start(HASH);
    let temp = tempfile::tempdir().unwrap();
    let (pc, phone) = (temp.path().join("pc"), temp.path().join("phone"));
    let music = temp.path().join("music");
    std::fs::create_dir_all(music.join("album")).unwrap();
    std::fs::write(music.join("album/Первая.wav"), wav(1)).unwrap();
    std::fs::write(music.join("second.wav"), wav(2)).unwrap();
    std::fs::write(music.join("cover.jpg"), b"x").unwrap();

    ok(&server, &pc, HASH, &["init"]);
    ok(&server, &pc, "", &["upload", music.to_str().unwrap()]);
    ok(&server, &pc, "", &["sync"]);
    let code = ok(&server, &pc, "", &["pair"]);
    ok(&server, &phone, &code, &["join"]);

    let list = ok(&server, &phone, "", &["list"]);
    assert_eq!(list.lines().count(), 2, "{list}");
    let found = ok(&server, &phone, "", &["list", "первая"]);
    let file = found.split('\t').next().unwrap();
    let path = ok(&server, &phone, "", &["download", file]);
    assert_eq!(std::fs::read(path.trim()).unwrap(), wav(1));

    ok(&server, &phone, "", &["like", file]);
    ok(&server, &phone, "", &["playlist", "create", "mix"]);
    ok(&server, &phone, "", &["playlist", "add", "mix", file]);
    ok(&server, &phone, "", &["sync"]);
    ok(&server, &pc, "", &["sync"]);
    let shown = ok(&server, &pc, "", &["playlist", "show", "mix"]);
    assert!(shown.contains("♥") && shown.contains("Первая"), "{shown}");

    ok(&server, &pc, "", &["remove", "--delete-file", file]);
    ok(&server, &pc, "", &["sync"]);
    ok(&server, &phone, "", &["sync"]);
    assert_eq!(ok(&server, &phone, "", &["list"]).lines().count(), 1);
    assert!(!server.state().files.contains_key(file));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(pc.join("account")).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
}

#[test]
fn failures_are_reported_and_the_secret_is_not() {
    let server = FakeCatbox::start(HASH);
    let temp = tempfile::tempdir().unwrap();
    let wrong = "198f6bcd4621d373cade4e832";
    let output = run(&server, temp.path(), wrong, &["init"]);
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains(wrong));
    assert!(!run(&server, temp.path(), "", &["sync"]).status.success());

    ok(&server, temp.path(), HASH, &["init"]);
    assert!(!run(&server, temp.path(), HASH, &["init"]).status.success());
    let output = run(&server, temp.path(), "", &["upload", "missing.mp3"]);
    assert!(!output.status.success());
}
