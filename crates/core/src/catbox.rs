//! Client for <https://catbox.moe/tools.php>.

use std::io::Read;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::multipart::{Form, Part};
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_RANGE, RANGE};

use crate::account::validate_album;
use crate::{Error, FileName, Result, Userhash};

/// Catbox rejects bigger files.
pub const MAX_FILE_SIZE: u64 = 200 * 1024 * 1024;
const GET_ATTEMPTS: u32 = 3;
/// Pauses before looking whether an uploaded file is there, in milliseconds.
const LOOK_AFTER: [u64; 3] = [0, 1000, 3000];
/// Slowest connection an upload is still allowed to finish on, bytes/s.
const MIN_SPEED: u64 = 16 * 1024;

/// Where catbox lives. Overridden only in tests.
#[derive(Clone, Debug)]
pub struct Endpoints {
    /// Serves `/user/api.php` and album pages under `/c/`.
    pub site: String,
    /// Serves the files themselves.
    pub files: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            site: "https://catbox.moe".into(),
            files: "https://files.catbox.moe".into(),
        }
    }
}

impl Endpoints {
    /// Everything at one address, as the server of the tests has it.
    pub fn at(url: &str) -> Self {
        Self {
            site: url.into(),
            files: url.into(),
        }
    }
}

#[derive(Clone)]
pub struct Catbox {
    http: Client,
    endpoints: Endpoints,
    userhash: Userhash,
}

/// A file that tells how much of it has been read.
struct Watched<F> {
    file: std::fs::File,
    read: u64,
    size: u64,
    progress: F,
}

impl<F: Fn(f32)> Read for Watched<F> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buffer)?;
        self.read += n as u64;
        (self.progress)((self.read as f64 / self.size.max(1) as f64).min(1.0) as f32);
        Ok(n)
    }
}

impl Catbox {
    pub fn new(userhash: Userhash, endpoints: Endpoints) -> Result<Self> {
        let http = crate::http::builder()
            .user_agent(concat!("catbox-player/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self {
            http,
            endpoints,
            userhash,
        })
    }

    pub fn file_url(&self, file: &FileName) -> String {
        format!("{}/{file}", self.endpoints.files)
    }

    /// Uploads a file from disk without loading it into memory. `progress` is
    /// told how much of it has been sent, from 0 to 1.
    pub fn upload_path(
        &self,
        path: &Path,
        upload_name: &str,
        progress: impl Fn(f32) + Send + 'static,
    ) -> Result<FileName> {
        let file = std::fs::File::open(path).map_err(|e| Error::file(path, e))?;
        let size = file.metadata().map_err(|e| Error::file(path, e))?.len();
        let watched = Watched {
            file,
            read: 0,
            size,
            progress,
        };
        let part = Part::reader_with_length(watched, size);
        self.upload(part, size, upload_name)
    }

    pub fn upload_bytes(&self, bytes: Vec<u8>, upload_name: &str) -> Result<FileName> {
        let size = bytes.len() as u64;
        self.upload(Part::bytes(bytes), size, upload_name)
    }

    fn upload(&self, part: Part, size: u64, upload_name: &str) -> Result<FileName> {
        if size > MAX_FILE_SIZE {
            return Err(Error::Invalid(format!(
                "file is {} MB, catbox accepts at most 200 MB",
                size / 1024 / 1024
            )));
        }
        // Never retried: a lost answer may hide an upload that did succeed.
        let form = self
            .form("fileupload")
            .part("fileToUpload", part.file_name(upload_name.to_owned()));
        let timeout = Duration::from_secs(60 + size / MIN_SPEED);
        let answer = self.call(form, timeout)?;
        let file = answer
            .strip_prefix(&self.endpoints.files)
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|name| name.parse().ok())
            .ok_or_else(|| unexpected(&answer))?;
        // When catbox is short of space, there may be nothing at the address.
        for pause in LOOK_AFTER {
            sleep(Duration::from_millis(pause));
            if self.is_kept(&file, size) {
                return Ok(file);
            }
        }
        // Not deleted: it could be an older file of the same contents that
        // catbox only fails to serve now.
        Err(Error::NotKept)
    }

    /// Whether all of a file is there. Yes, if that cannot be found out.
    pub(crate) fn is_kept(&self, file: &FileName, size: u64) -> bool {
        match self.open_part(file, 0, 1) {
            Ok(response) => match response.status() {
                StatusCode::PARTIAL_CONTENT => whole_size(&response).is_none_or(|n| n == size),
                _ => response.content_length().is_none_or(|n| n == size),
            },
            Err(Error::NotFound(_)) => false,
            Err(Error::Rejected { status, .. }) => status != StatusCode::RANGE_NOT_SATISFIABLE,
            Err(_) => true,
        }
    }

    pub fn delete_file(&self, file: &FileName) -> Result<()> {
        let form = self.form("deletefiles").text("files", file.to_string());
        self.call_default(form).map(drop)
    }

    /// Returns the album's short id.
    pub fn create_album(
        &self,
        title: &str,
        description: &str,
        files: &[FileName],
    ) -> Result<String> {
        let form = self
            .form("createalbum")
            .text("title", title.to_owned())
            .text("desc", description.to_owned())
            .text("files", names(files));
        let answer = self.call_default(form)?;
        parse_album_url(&answer).ok_or_else(|| unexpected(&answer))
    }

    /// The public page of an album.
    pub fn album_url(&self, album: &str) -> String {
        format!("{}/c/{album}", self.endpoints.site)
    }

    /// Replaces all there is in an album.
    pub fn edit_album(
        &self,
        album: &str,
        title: &str,
        description: &str,
        files: &[FileName],
    ) -> Result<()> {
        let form = self
            .form("editalbum")
            .text("short", album.to_owned())
            .text("title", title.to_owned())
            .text("desc", description.to_owned())
            .text("files", names(files));
        self.call_default(form).map(drop)
    }

    /// Deletes an album but not the files in it.
    pub fn delete_album(&self, album: &str) -> Result<()> {
        let form = self.form("deletealbum").text("short", album.to_owned());
        self.call_default(form).map(drop)
    }

    pub fn add_to_album(&self, album: &str, file: &FileName) -> Result<()> {
        self.change_album("addtoalbum", album, file)
    }

    pub fn remove_from_album(&self, album: &str, file: &FileName) -> Result<()> {
        self.change_album("removefromalbum", album, file)
    }

    fn change_album(&self, reqtype: &'static str, album: &str, file: &FileName) -> Result<()> {
        let form = self
            .form(reqtype)
            .text("short", album.to_owned())
            .text("files", file.to_string());
        self.call_default(form).map(drop)
    }

    /// Lists an album's files. The API has no request for this, so the public
    /// album page is read instead.
    pub fn album_files(&self, album: &str) -> Result<Vec<FileName>> {
        validate_album(album)?;
        let url = format!("{}/c/{album}", self.endpoints.site);
        let page = retrying(|| Ok(self.get(&url, None, "album")?.text()?))?;
        Ok(parse_album_page(&page, &self.endpoints.files))
    }

    /// Reads a whole small file into memory.
    pub fn read_file(&self, file: &FileName, max_size: u64) -> Result<Vec<u8>> {
        let url = self.file_url(file);
        retrying(|| {
            let mut out = Vec::new();
            let response = self.get(&url, None, file.as_str())?;
            let expected = response.content_length();
            response
                .take(max_size + 1)
                .read_to_end(&mut out)
                .map_err(Error::Interrupted)?;
            if out.len() as u64 > max_size {
                return Err(Error::Invalid(format!("{file} is unexpectedly large")));
            }
            if expected.is_some_and(|n| n != out.len() as u64) {
                return Err(Error::Interrupted(std::io::ErrorKind::UnexpectedEof.into()));
            }
            Ok(out)
        })
    }

    /// Opens a file to read as much of its start as is needed.
    pub(crate) fn open(&self, file: &FileName) -> Result<impl Read + use<>> {
        self.get(&self.file_url(file), None, file.as_str())
    }

    /// Opens a file for reading from `offset`. The caller must check the status:
    /// 206 continues from the offset, 200 starts over.
    pub(crate) fn open_file(&self, file: &FileName, offset: u64) -> Result<Response> {
        let range = (offset > 0).then(|| format!("bytes={offset}-"));
        self.get(&self.file_url(file), range, file.as_str())
    }

    /// Opens the bytes from `start` to before `end`. The caller must check the
    /// status, as for [`open_file`](Self::open_file).
    pub(crate) fn open_part(&self, file: &FileName, start: u64, end: u64) -> Result<Response> {
        let range = format!("bytes={start}-{}", end - 1);
        // A connection that hangs should not hold up the music for long.
        let timeout = Duration::from_secs(15 + (end - start) / (MIN_SPEED / 2));
        self.get_within(&self.file_url(file), Some(range), file.as_str(), timeout)
    }

    fn get(&self, url: &str, range: Option<String>, what: &str) -> Result<Response> {
        let timeout = Duration::from_secs(60 + MAX_FILE_SIZE / MIN_SPEED);
        self.get_within(url, range, what, timeout)
    }

    fn get_within(
        &self,
        url: &str,
        range: Option<String>,
        what: &str,
        timeout: Duration,
    ) -> Result<Response> {
        let mut request = self.http.get(url).timeout(timeout);
        if let Some(range) = range {
            request = request.header(RANGE, range);
        }
        let response = request.send()?;
        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::NOT_FOUND | StatusCode::GONE => Err(Error::NotFound(what.to_owned())),
            status if is_temporary(status) => Err(Error::Unavailable(status.as_u16())),
            status => Err(Error::Rejected {
                status: status.as_u16(),
                message: what.to_owned(),
            }),
        }
    }

    fn form(&self, reqtype: &'static str) -> Form {
        Form::new()
            .text("reqtype", reqtype)
            .text("userhash", self.userhash.expose().to_owned())
    }

    fn call_default(&self, form: Form) -> Result<String> {
        self.call(form, Duration::from_secs(60))
    }

    fn call(&self, form: Form, timeout: Duration) -> Result<String> {
        let response = self
            .http
            .post(format!("{}/user/api.php", self.endpoints.site))
            .multipart(form)
            .timeout(timeout)
            .send()?;
        let status = response.status();
        let body = response.text()?;
        if status.is_success() {
            Ok(body.trim().to_owned())
        } else if is_temporary(status) {
            Err(Error::Unavailable(status.as_u16()))
        } else {
            Err(Error::Rejected {
                status: status.as_u16(),
                message: excerpt(&body),
            })
        }
    }
}

/// The size of a file that a part was asked of.
pub(crate) fn whole_size(response: &Response) -> Option<u64> {
    let range = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    range.rsplit_once('/')?.1.parse().ok()
}

fn is_temporary(status: StatusCode) -> bool {
    status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS
}

fn retrying<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let mut tries = 1;
    loop {
        match attempt() {
            Err(error) if error.is_transient() && tries < GET_ATTEMPTS => {
                sleep(Duration::from_millis(400 << tries));
                tries += 1;
            }
            result => return result,
        }
    }
}

fn unexpected(answer: &str) -> Error {
    match answer.trim() {
        "" => Error::NoAnswer,
        answer => Error::UnexpectedResponse(excerpt(answer)),
    }
}

fn excerpt(text: &str) -> String {
    text.trim().chars().take(200).collect()
}

/// Accepts `https://catbox.moe/c/pd412w` and returns `pd412w`.
pub fn parse_album_url(url: &str) -> Option<String> {
    let (_, short) = url.trim().trim_end_matches('/').rsplit_once("/c/")?;
    validate_album(short).ok()?;
    Some(short.to_owned())
}

fn names(files: &[FileName]) -> String {
    let names: Vec<&str> = files.iter().map(FileName::as_str).collect();
    names.join(" ")
}
/// Collects links to `<files>/<name>` in page order. Thumbnails live one level
/// deeper and are therefore not valid file names.
fn parse_album_page(page: &str, files: &str) -> Vec<FileName> {
    let mut found: Vec<FileName> = Vec::new();
    for rest in page.split(files).skip(1) {
        let Some(rest) = rest.strip_prefix('/') else {
            continue;
        };
        let end = rest.find(['\'', '"', '<', '>', ' ']).unwrap_or(rest.len());
        if let Ok(name) = rest[..end].parse::<FileName>()
            && !found.contains(&name)
        {
            found.push(name);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_album_markup() {
        // Copied from https://catbox.moe/c/pd412w, the album in catbox's docs.
        let page = "<meta property='og:image' content='https://files.catbox.moe/c19d8a.jpg' />
<a href='https://files.catbox.moe/c19d8a.jpg'  data-fancybox='gallery'><img src='https://files.catbox.moe/thumbs/t_c19d8a.jpg' loading='lazy'></a><a href='https://files.catbox.moe/f9cb5d.gif'  data-fancybox='gallery'><img src='https://files.catbox.moe/f9cb5d.gif' loading='lazy'></a>
<a href='https://files.catbox.moe/c19d8a.jpg' target='_blank'>https://files.catbox.moe/c19d8a.jpg</a><br>";
        let names: Vec<_> = parse_album_page(page, "https://files.catbox.moe")
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(names, ["c19d8a.jpg", "f9cb5d.gif"]);
    }

    #[test]
    fn parses_album_urls() {
        assert_eq!(
            parse_album_url("https://catbox.moe/c/pd412w\n").as_deref(),
            Some("pd412w")
        );
        assert_eq!(parse_album_url("No files given."), None);
    }
}
