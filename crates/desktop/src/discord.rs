//! Shows the current track in Discord, through the socket its app listens on.
//! Nothing is sent unless that is turned on.

use std::io::{self, Read, Write};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use serde_json::{Value, json};

/// The number of the player's entry at discord.com/developers. It is public.
const APPLICATION: &str = "1520529131211849921";

/// How soon to look for Discord again, which may be started later.
const RETRY: Duration = Duration::from_secs(20);
/// Discord cuts longer texts off with an error.
const MAX_TEXT: usize = 128;

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Address of a picture.
    pub cover: Option<String>,
    /// Where a button leads that offers the player to others.
    pub button: Option<&'static str>,
    /// In milliseconds since 1970.
    pub start: i64,
    pub end: i64,
}

pub fn application() -> Option<String> {
    let given = std::env::var("CATBOX_PLAYER_DISCORD").ok();
    given.or_else(|| Some(APPLICATION.to_owned()).filter(|id| !id.is_empty()))
}

/// Says what is playing, until dropped.
pub struct Discord(Sender<Option<Playing>>);

impl Discord {
    pub fn start(application: String) -> Self {
        let (sender, receiver) = channel::<Option<Playing>>();
        std::thread::spawn(move || {
            let mut shown = None;
            let mut wanted: Option<Playing> = None;
            let mut connection = None;
            loop {
                if connection.is_none() && wanted.is_some() {
                    connection = connect(&application).ok();
                    shown = None;
                }
                if let Some(pipe) = &mut connection
                    && shown != wanted
                {
                    match show(pipe, wanted.as_ref()) {
                        Ok(()) => shown.clone_from(&wanted),
                        Err(_) => connection = None,
                    }
                }
                match receiver.recv_timeout(RETRY) {
                    // Only the latest matters.
                    Ok(playing) => wanted = receiver.try_iter().last().unwrap_or(playing),
                    Err(RecvTimeoutError::Timeout) => {}
                    // Discord forgets the track once the connection is closed.
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self(sender)
    }

    pub fn show(&self, playing: Option<Playing>) {
        // The thread lives as long as this does.
        let _ = self.0.send(playing);
    }
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn connect(application: &str) -> io::Result<Box<dyn Pipe>> {
    let mut pipe = open()?;
    greet(&mut pipe, application)?;
    Ok(pipe)
}

fn greet(pipe: &mut impl Pipe, application: &str) -> io::Result<()> {
    let hello = json!({"v": 1, "client_id": application});
    send(pipe, HANDSHAKE, &hello)?;
    receive(pipe)
}

#[cfg(windows)]
fn open() -> io::Result<Box<dyn Pipe>> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        match std::fs::File::options().read(true).write(true).open(path) {
            Ok(pipe) => return Ok(Box::new(pipe)),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[cfg(unix)]
fn open() -> io::Result<Box<dyn Pipe>> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    let dir = std::path::PathBuf::from(dir);
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    // The second is where Flatpak puts it.
    for dir in [dir.clone(), dir.join("app/com.discordapp.Discord")] {
        for i in 0..10 {
            let path = dir.join(format!("discord-ipc-{i}"));
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(pipe) => return Ok(Box::new(pipe)),
                Err(error) => last = error,
            }
        }
    }
    Err(last)
}

fn show(pipe: &mut impl Pipe, playing: Option<&Playing>) -> io::Result<()> {
    let activity = playing.map(activity);
    let command = json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": activity},
        "nonce": fastrand::u64(..).to_string(),
    });
    send(pipe, FRAME, &command)?;
    receive(pipe)
}

fn activity(playing: &Playing) -> Value {
    let mut activity = json!({
        "type": 2, // "Listening to"
        "details": text(&playing.title),
        "timestamps": {"start": playing.start, "end": playing.end},
    });
    let by = match (playing.artist.as_str(), playing.album.as_str()) {
        ("", album) => album.to_owned(),
        (artist, "") => artist.to_owned(),
        (artist, album) => format!("{artist} · {album}"),
    };
    if !by.is_empty() {
        activity["state"] = text(&by).into();
    }
    if let Some(cover) = &playing.cover {
        activity["assets"] = json!({"large_image": through_cache(cover)});
    }
    if let Some(page) = playing.button {
        activity["buttons"] = json!([{"label": "Get Catbox Player", "url": page}]);
    }
    activity
}

/// Discord's servers fetch the picture themselves, and mostly fail to get it
/// from catbox. This public cache gets it reliably and passes it on.
fn through_cache(address: &str) -> String {
    match address.strip_prefix("https://files.catbox.moe/") {
        Some(file) => format!("https://wsrv.nl/?url=files.catbox.moe/{file}"),
        None => address.to_owned(),
    }
}

/// Discord wants at least two characters.
fn text(text: &str) -> String {
    let mut text: String = text.chars().take(MAX_TEXT).collect();
    while text.chars().count() < 2 {
        text.push(' ');
    }
    text
}

fn send(pipe: &mut impl Write, kind: u32, message: &Value) -> io::Result<()> {
    let body = message.to_string();
    let mut packet = kind.to_le_bytes().to_vec();
    packet.extend((body.len() as u32).to_le_bytes());
    packet.extend(body.as_bytes());
    pipe.write_all(&packet)?;
    pipe.flush()
}

/// Reads an answer. What it says does not matter, except that it is one.
fn receive(pipe: &mut impl Read) -> io::Result<()> {
    let mut head = [0; 8];
    pipe.read_exact(&mut head)?;
    let [kind, length] = [0, 4].map(|i| u32::from_le_bytes([0, 1, 2, 3].map(|j| head[i + j])));
    if kind != FRAME || length > 64 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    pipe.read_exact(&mut vec![0; length as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Discord with its answers ready, which keeps what it is told.
    struct Fake {
        answers: io::Cursor<Vec<u8>>,
        heard: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.answers.read(buffer)
        }
    }

    impl Write for Fake {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.heard.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_conversation() {
        let mut answers = Vec::new();
        for _ in 0..3 {
            send(&mut answers, FRAME, &json!({"evt": "READY"})).unwrap();
        }
        send(&mut answers, 2, &json!({"code": 4000})).unwrap();
        let mut pipe = Fake {
            answers: io::Cursor::new(answers),
            heard: Vec::new(),
        };
        let playing = Playing {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            cover: Some("https://files.catbox.moe/abc123.jpg".into()),
            button: Some("https://example.com"),
            start: 1_000,
            end: 61_000,
        };
        greet(&mut pipe, "42").unwrap();
        show(&mut pipe, Some(&playing)).unwrap();
        show(&mut pipe, None).unwrap();
        // It hangs up.
        assert!(show(&mut pipe, None).is_err());

        let mut heard = pipe.heard.as_slice();
        let mut next = || {
            let (head, rest) = heard.split_at(8);
            let length = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
            let (body, rest) = rest.split_at(length);
            heard = rest;
            (head[0], serde_json::from_slice::<Value>(body).unwrap())
        };
        assert_eq!(next(), (0, json!({"v": 1, "client_id": "42"})));
        let (kind, command) = next();
        assert_eq!((kind, &command["cmd"]), (1, &json!("SET_ACTIVITY")));
        let activity = &command["args"]["activity"];
        assert_eq!(activity["details"], "Song");
        assert_eq!(activity["state"], "Artist · Album");
        assert_eq!(
            activity["assets"]["large_image"],
            "https://wsrv.nl/?url=files.catbox.moe/abc123.jpg"
        );
        assert_eq!(activity["buttons"][0]["url"], "https://example.com");
        assert_eq!(
            activity["timestamps"],
            json!({"start": 1_000, "end": 61_000})
        );
        assert!(next().1["args"]["activity"].is_null());
    }

    #[test]
    fn packets_and_texts() {
        let mut packet = Vec::new();
        send(&mut packet, FRAME, &json!({"a": 1})).unwrap();
        assert_eq!(packet, b"\x01\0\0\0\x07\0\0\0{\"a\":1}");
        receive(&mut packet.as_slice()).unwrap();
        assert!(receive(&mut &packet[..9]).is_err());

        let playing = Playing {
            title: "я".into(),
            artist: String::new(),
            album: String::new(),
            cover: None,
            button: None,
            start: 1,
            end: 2,
        };
        let activity = activity(&playing);
        assert_eq!(activity["details"], "я ");
        assert_eq!(activity.get("state"), None);
        assert_eq!(activity.get("assets"), None);
        assert_eq!(activity.get("buttons"), None);
        assert_eq!(text(&"ы".repeat(500)).chars().count(), MAX_TEXT);
    }
}
