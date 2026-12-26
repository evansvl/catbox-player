//! An in-memory catbox.moe for tests: the documented API requests, album pages
//! with the real markup, and file serving with `Range` support. How the real
//! service words its answers to edits is not documented; those texts are guesses
//! and the client must not depend on them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Default)]
pub struct State {
    pub files: BTreeMap<String, Vec<u8>>,
    pub albums: BTreeMap<String, Vec<String>>,
    /// API requests in order: request type and the names it was given.
    pub calls: Vec<(String, String)>,
    /// `Range` headers received.
    pub ranges: Vec<String>,
    /// Bytes a second that each connection gets of a file, if limited.
    pub speed: Option<usize>,
    /// Request types that do not answer as they should, while the request may
    /// still be applied.
    pub failing: Vec<Failure>,
    /// How many of the next uploads get an address with an empty file.
    pub blank: usize,
    counter: u32,
}

pub struct Failure {
    pub reqtype: &'static str,
    /// Whether the server does the work before failing to answer.
    pub applied: bool,
    /// Whether it says 200 and nothing else, as catbox does at times, instead
    /// of 503.
    pub silent: bool,
}

pub struct FakeCatbox {
    server: Arc<Server>,
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
    pub url: String,
}

impl FakeCatbox {
    /// Accepts edits only with this userhash.
    pub fn start(userhash: &str) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("bind"));
        let url = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let state = Arc::new(Mutex::new(State::default()));
        let thread = std::thread::spawn({
            let (server, state) = (server.clone(), state.clone());
            let (url, userhash) = (url.clone(), userhash.to_owned());
            move || {
                for request in server.incoming_requests() {
                    handle(request, &mut state.lock().unwrap(), &url, &userhash);
                }
            }
        });
        Self {
            server,
            state,
            thread: Some(thread),
            url,
        }
    }

    /// Do not hold this while the client makes a request.
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn calls(&self, reqtype: &str) -> usize {
        self.state()
            .calls
            .iter()
            .filter(|(r, _)| r == reqtype)
            .count()
    }
}

impl Drop for FakeCatbox {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle(mut request: Request, state: &mut State, url: &str, userhash: &str) {
    let path = request.url().to_owned();
    if *request.method() == Method::Post && path == "/user/api.php" {
        let fields = read_multipart(&mut request);
        let (status, body) = api(state, url, userhash, &fields);
        let _ = request.respond(Response::from_string(body).with_status_code(status));
    } else if let Some(album) = path.strip_prefix("/c/") {
        let response = match state.albums.get(album) {
            Some(files) => Response::from_string(album_page(url, files)),
            None => Response::from_string("404").with_status_code(404),
        };
        let _ = request.respond(response);
    } else {
        serve_file(request, state, path.trim_start_matches('/'));
    }
}

fn serve_file(request: Request, state: &mut State, name: &str) {
    let range = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.to_string());
    let Some(data) = state.files.get(name) else {
        let _ = request.respond(Response::from_string("404").with_status_code(404));
        return;
    };
    let Some(range) = range else {
        let _ = request.respond(Response::from_data(data.clone()));
        return;
    };
    let start: usize = range
        .strip_prefix("bytes=")
        .and_then(|r| r.split_once('-'))
        .and_then(|(start, _)| start.parse().ok())
        .expect("bytes=N-");
    let end = range.split_once('-').and_then(|(_, end)| end.parse().ok());
    let end = end.map_or(data.len(), |last: usize| data.len().min(last + 1));
    state.ranges.push(range);
    let _ = if start >= data.len() {
        request.respond(Response::from_string("").with_status_code(416))
    } else {
        let content_range = format!("bytes {start}-{}/{}", end - 1, data.len());
        let header = Header::from_bytes("Content-Range", content_range).unwrap();
        let slow = Slow {
            data: std::io::Cursor::new(data[start..end].to_vec()),
            speed: state.speed,
        };
        let response = Response::new(206.into(), vec![header], slow, Some(end - start), None);
        // Others are served meanwhile.
        std::thread::spawn(move || request.respond(response));
        Ok(())
    };
}

struct Slow {
    data: std::io::Cursor<Vec<u8>>,
    speed: Option<usize>,
}

impl std::io::Read for Slow {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let most = buffer.len().min(8 * 1024);
        let n = self.data.read(&mut buffer[..most])?;
        if let Some(speed) = self.speed {
            std::thread::sleep(std::time::Duration::from_secs_f64(n as f64 / speed as f64));
        }
        Ok(n)
    }
}

fn api(
    state: &mut State,
    url: &str,
    userhash: &str,
    fields: &BTreeMap<String, Vec<u8>>,
) -> (u16, String) {
    let text = |key: &str| {
        fields
            .get(key)
            .map(|v| String::from_utf8_lossy(v).into_owned())
            .unwrap_or_default()
    };
    let reqtype = text("reqtype");
    let files = text("files");
    state.calls.push((reqtype.clone(), files.clone()));
    let failure = state
        .failing
        .iter()
        .position(|f| f.reqtype == reqtype)
        .map(|i| state.failing.remove(i));
    let failed = failure.as_ref().map(|f| match f.silent {
        true => (200, String::new()),
        false => (503, "unavailable".into()),
    });
    if let Some(failed) = &failed
        && failure.is_some_and(|f| !f.applied)
    {
        return failed.clone();
    }
    let answer = if text("userhash") != userhash {
        (412, "Invalid userhash.".into())
    } else {
        apply(state, url, &reqtype, &text("short"), &files, fields)
    };
    failed.unwrap_or(answer)
}

fn apply(
    state: &mut State,
    url: &str,
    reqtype: &str,
    short: &str,
    files: &str,
    fields: &BTreeMap<String, Vec<u8>>,
) -> (u16, String) {
    let names: Vec<String> = files.split(' ').map(str::to_owned).collect();
    let refuse = |why: &str| (412, why.to_owned());
    match reqtype {
        "fileupload" => {
            let extension = String::from_utf8_lossy(&fields["fileToUpload.filename"])
                .rsplit_once('.')
                .expect("extension")
                .1
                .to_owned();
            state.counter += 1;
            let name = format!("f{:05}.{extension}", state.counter);
            let mut data = fields["fileToUpload"].clone();
            if state.blank > 0 {
                state.blank -= 1;
                data.clear();
            }
            state.files.insert(name.clone(), data);
            (200, format!("{url}/{name}"))
        }
        "deletefiles" => {
            for name in &names {
                if state.files.remove(name).is_none() {
                    return refuse("File doesn't exist?");
                }
            }
            (200, "Files successfully deleted.".into())
        }
        "createalbum" => {
            state.counter += 1;
            let short = format!("a{:05}", state.counter);
            state.albums.insert(short.clone(), names);
            (200, format!("{url}/c/{short}"))
        }
        "editalbum" => match state.albums.get_mut(short) {
            Some(album) => {
                *album = names;
                (200, format!("{url}/c/{short}"))
            }
            None => refuse("No album found for user specified."),
        },
        "deletealbum" => match state.albums.remove(short) {
            Some(_) => (200, String::new()),
            None => refuse("No album found for user specified."),
        },
        "addtoalbum" | "removefromalbum" => {
            let Some(album) = state.albums.get_mut(short) else {
                return refuse("No album found for user specified.");
            };
            album.retain(|f| !names.contains(f));
            if reqtype == "addtoalbum" {
                album.extend(names);
            }
            (200, format!("{url}/c/{short}"))
        }
        _ => refuse("No request type given?"),
    }
}

fn album_page(url: &str, files: &[String]) -> String {
    let links: String = files
        .iter()
        .map(|f| format!("<a href='{url}/{f}' target='_blank'>{url}/{f}</a><br>"))
        .collect();
    format!("<!DOCTYPE html><html><title>Catbox Collection</title><body>{links}</body></html>")
}

fn read_multipart(request: &mut Request) -> BTreeMap<String, Vec<u8>> {
    let content_type = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.to_string())
        .expect("content type");
    let boundary = content_type.split_once("boundary=").expect("boundary").1;
    let delimiter = format!("\r\n--{}", boundary.trim_matches('"'));
    // A leading CRLF makes the first delimiter look like the others.
    let mut body = b"\r\n".to_vec();
    request.as_reader().read_to_end(&mut body).expect("body");

    let mut fields = BTreeMap::new();
    let mut rest = &body[..];
    while let Some(start) = find(rest, delimiter.as_bytes()) {
        let part = &rest[start + delimiter.len()..];
        if part.starts_with(b"--") {
            break;
        }
        let end = find(part, delimiter.as_bytes()).expect("closing boundary");
        let split = find(part, b"\r\n\r\n").expect("part headers");
        let headers = String::from_utf8_lossy(&part[..split]).into_owned();
        let attribute = |key: &str| {
            let (_, value) = headers.split_once(&format!("{key}=\""))?;
            Some(value.split('"').next()?.to_owned())
        };
        let name = attribute(" name").expect("field name");
        if let Some(filename) = attribute("filename") {
            fields.insert(format!("{name}.filename"), filename.into_bytes());
        }
        fields.insert(name, part[split + 4..end].to_vec());
        rest = &part[end..];
    }
    fields
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A short silent WAV; `seed` makes the bytes unique.
pub fn wav(seed: u8) -> Vec<u8> {
    let samples = [seed; 8000];
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(&samples);
    out
}
