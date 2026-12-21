//! Tracks downloaded to disk. A file appears under its final name only once it
//! is complete and verified; interrupted downloads resume.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use reqwest::StatusCode;

use crate::media::hash_file;
use crate::{Catbox, Error, FileName, Result, Track};

pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|e| Error::file(&dir, e))?;
        Ok(Self { dir })
    }

    /// Path of a fully downloaded track.
    pub fn get(&self, file: &FileName) -> Option<PathBuf> {
        let path = self.path(file);
        path.is_file().then_some(path)
    }

    /// Returns the cached track, downloading it first if needed.
    pub fn fetch(&self, catbox: &Catbox, track: &Track) -> Result<PathBuf> {
        if let Some(path) = self.get(&track.file) {
            return Ok(path);
        }
        let part = self.download(catbox, &track.file)?;
        let (sha256, _) = hash_file(&part)?;
        if sha256 != track.sha256 {
            remove_if_exists(&part)?;
            return Err(Error::Checksum(track.file.to_string()));
        }
        self.finish(&part, &track.file)
    }

    /// Downloads a file nothing is known about yet.
    pub(crate) fn fetch_unverified(&self, catbox: &Catbox, file: &FileName) -> Result<PathBuf> {
        if let Some(path) = self.get(file) {
            return Ok(path);
        }
        let part = self.download(catbox, file)?;
        self.finish(&part, file)
    }

    pub fn remove(&self, file: &FileName) -> Result<()> {
        remove_if_exists(&self.path(file))?;
        remove_if_exists(&self.part_path(file))
    }

    fn download(&self, catbox: &Catbox, file: &FileName) -> Result<PathBuf> {
        let part = self.part_path(file);
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        let mut response = match catbox.open_file(file, have) {
            // The partial file is already complete, or not a prefix of the
            // real one. Start over rather than guess.
            Err(Error::Rejected { status: 416, .. }) => {
                remove_if_exists(&part)?;
                catbox.open_file(file, 0)?
            }
            other => other?,
        };
        let resumed = response.status() == StatusCode::PARTIAL_CONTENT;
        let expected = response.content_length();
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .map_err(|e| Error::file(&part, e))?;
        let written = io::copy(&mut response, &mut out).map_err(|e| Error::file(&part, e))?;
        out.sync_all().map_err(|e| Error::file(&part, e))?;
        if expected.is_some_and(|n| n != written) {
            return Err(Error::Interrupted(io::ErrorKind::UnexpectedEof.into()));
        }
        Ok(part)
    }

    fn finish(&self, part: &Path, file: &FileName) -> Result<PathBuf> {
        let path = self.path(file);
        fs::rename(part, &path).map_err(|e| Error::file(&path, e))?;
        Ok(path)
    }

    fn path(&self, file: &FileName) -> PathBuf {
        self.dir.join(file.as_str())
    }

    fn part_path(&self, file: &FileName) -> PathBuf {
        self.dir.join(format!("{file}.part"))
    }
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(Error::file(path, e)),
        _ => Ok(()),
    }
}
