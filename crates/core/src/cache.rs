//! Tracks downloaded to disk. A file appears under its final name only once it
//! is complete and verified; interrupted downloads resume.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use reqwest::StatusCode;

use crate::media::hash_file;
use crate::parts;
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
        self.fetch_with(catbox, track, &|| Ok(true), &mut |_| Ok(()))
    }

    /// Like [`fetch`](Self::fetch), reporting how many bytes of the file are
    /// in place. The number drops to zero if the download has to start over.
    /// It pauses between parts of the file while `may_go` says no. An error of
    /// either ends it, and the next time it goes on from there.
    pub(crate) fn fetch_with(
        &self,
        catbox: &Catbox,
        track: &Track,
        may_go: &(dyn Fn() -> Result<bool> + Sync),
        progress: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<PathBuf> {
        if let Some(path) = self.get(&track.file) {
            return Ok(path);
        }
        let part = match self.download_parts(catbox, track, may_go, progress)? {
            Some(part) => part,
            None => self.download(catbox, &track.file, progress)?,
        };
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
        let part = self.download(catbox, file, &mut |_| Ok(()))?;
        self.finish(&part, file)
    }

    /// Keeps a copy of a file that was just uploaded, so that it need not be
    /// downloaded to be played. Only while there is room within `max_bytes`:
    /// a big upload must not push out what is being listened to.
    pub fn add_local(&self, source: &Path, track: &Track, max_bytes: u64) -> Result<bool> {
        if self.used()? + track.size > max_bytes || self.get(&track.file).is_some() {
            return Ok(false);
        }
        let part = self.part_path(&track.file);
        fs::copy(source, &part).map_err(|e| Error::file(source, e))?;
        // The original may have been edited since it was uploaded.
        if hash_file(&part)?.0 != track.sha256 {
            remove_if_exists(&part)?;
            return Ok(false);
        }
        self.finish(&part, &track.file)?;
        self.touch(&track.file);
        Ok(true)
    }

    pub fn remove(&self, file: &FileName) -> Result<()> {
        remove_if_exists(&self.path(file))?;
        remove_if_exists(&self.part_path(file))
    }

    /// Marks a track as recently used, so that [`trim`](Self::trim) spares it.
    pub fn touch(&self, file: &FileName) {
        // Failing to update the time only makes eviction less precise.
        if let Ok(file) = OpenOptions::new().append(true).open(self.path(file)) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    /// Bytes taken up by complete tracks.
    pub fn used(&self) -> Result<u64> {
        Ok(self.files()?.iter().map(|(_, size, _)| size).sum())
    }

    /// Deletes least recently used tracks until the rest fit in `max_bytes`.
    pub fn trim(&self, max_bytes: u64, keep: &[FileName]) -> Result<()> {
        let mut files = self.files()?;
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        files.sort();
        for (_, size, name) in files {
            if total <= max_bytes {
                break;
            }
            if !keep.contains(&name) {
                self.remove(&name)?;
                total -= size;
            }
        }
        Ok(())
    }

    /// Deletes all but the tracks that `wanted` names, what was begun of others
    /// included. It is asked after looking what is there, so that a track that
    /// comes meanwhile is safe.
    pub fn keep_only(&self, wanted: impl FnOnce() -> Result<HashSet<FileName>>) -> Result<()> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| Error::file(&self.dir, e))? {
            let name = entry.map_err(|e| Error::file(&self.dir, e))?.file_name();
            let name = name.to_str().unwrap_or_default();
            found.extend(
                name.strip_suffix(".part")
                    .unwrap_or(name)
                    .parse::<FileName>(),
            );
        }
        let wanted = wanted()?;
        for file in found.iter().filter(|file| !wanted.contains(file)) {
            self.remove(file)?;
        }
        Ok(())
    }

    /// Moves the tracks of another folder here, also from another disk. What
    /// does not work out stays there.
    pub fn take_over(&self, dir: &Path) -> Result<()> {
        for entry in fs::read_dir(dir).map_err(|e| Error::file(dir, e))? {
            let from = entry.map_err(|e| Error::file(dir, e))?.path();
            let name = from.file_name().and_then(|n| n.to_str());
            let file = name.and_then(|n| n.parse::<FileName>().ok());
            if let Some(file) = file.filter(|file| self.get(file).is_none()) {
                let to = self.path(&file);
                if fs::rename(&from, &to).is_err() {
                    let half = self.dir.join(format!("{file}.moving"));
                    let copied = fs::copy(&from, &half).and_then(|_| {
                        // The time tells when it was last played.
                        let time = fs::metadata(&from).and_then(|m| m.modified());
                        let copy = OpenOptions::new().append(true).open(&half);
                        if let (Ok(time), Ok(copy)) = (time, copy) {
                            let _ = copy.set_modified(time);
                        }
                        fs::rename(&half, &to)
                    });
                    if let Err(error) = copied {
                        remove_if_exists(&half)?;
                        return Err(Error::file(&from, error));
                    }
                }
            }
            remove_if_exists(&from)?;
        }
        fs::remove_dir(dir).map_err(|e| Error::file(dir, e))
    }

    /// Complete tracks: time of last use, size and name.
    fn files(&self) -> Result<Vec<(Option<SystemTime>, u64, FileName)>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| Error::file(&self.dir, e))? {
            let entry = entry.map_err(|e| Error::file(&self.dir, e))?;
            // Skips partial downloads, whose names do not parse.
            let Some(name) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<FileName>().ok())
            else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            files.push((meta.modified().ok(), meta.len(), name));
        }
        Ok(files)
    }

    /// Over several connections. Returns nothing if that is not worth it, or
    /// not possible.
    fn download_parts(
        &self,
        catbox: &Catbox,
        track: &Track,
        may_go: &(dyn Fn() -> Result<bool> + Sync),
        progress: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        let part = self.part_path(&track.file);
        let mut total = fs::metadata(&part).map_or(0, |m| m.len());
        if total + parts::WORTH > track.size {
            return Ok(None);
        }
        progress(total)?;
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&part)
            .map_err(|e| Error::file(&part, e))?;
        out.seek(SeekFrom::Start(total))
            .map_err(|e| Error::file(&part, e))?;
        let range = (total, track.size);
        let result = parts::download(catbox, &track.file, range, may_go, &mut |data| {
            out.write_all(data).map_err(|e| Error::file(&part, e))?;
            total += data.len() as u64;
            progress(total)
        });
        match result {
            Err(Error::UnexpectedResponse(_)) => return Ok(None),
            other => other?,
        }
        out.sync_all().map_err(|e| Error::file(&part, e))?;
        Ok(Some(part))
    }

    fn download(
        &self,
        catbox: &Catbox,
        file: &FileName,
        progress: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let part = self.part_path(file);
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        let mut response = match catbox.open_file(file, have) {
            // The partial file is already complete, or not a prefix of the
            // real one. Start over rather than guess.
            Err(Error::Rejected { status: 416, .. }) => catbox.open_file(file, 0)?,
            other => other?,
        };
        let resumed = response.status() == StatusCode::PARTIAL_CONTENT;
        let mut total = if resumed { have } else { 0 };
        let expected = response.content_length().map(|n| n + total);
        progress(total)?;
        // Starting over truncates instead of recreating: a reader may already
        // hold the file open. Append mode would not do, as Windows refuses to
        // change the length of a file opened that way.
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&part)
            .map_err(|e| Error::file(&part, e))?;
        out.set_len(total)
            .and_then(|()| out.seek(SeekFrom::Start(total)))
            .map_err(|e| Error::file(&part, e))?;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let n = response.read(&mut buffer).map_err(Error::Interrupted)?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n])
                .map_err(|e| Error::file(&part, e))?;
            total += n as u64;
            progress(total)?;
        }
        out.sync_all().map_err(|e| Error::file(&part, e))?;
        if expected.is_some_and(|n| n != total) {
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

    pub(crate) fn part_path(&self, file: &FileName) -> PathBuf {
        self.dir.join(format!("{file}.part"))
    }
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(Error::file(path, e)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_are_kept_only_when_unchanged_and_there_is_room() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("song.mp3");
        fs::write(&source, b"sound").unwrap();
        let (sha256, size) = hash_file(&source).unwrap();
        let track: Track = serde_json::from_value(serde_json::json!({
            "file": "a.mp3", "title": "t", "sha256": sha256, "size": size,
        }))
        .unwrap();
        let cache = Cache::open(dir.path().join("tracks")).unwrap();

        assert!(!cache.add_local(&source, &track, size - 1).unwrap());
        assert!(cache.get(&track.file).is_none());

        fs::write(&source, b"other").unwrap();
        assert!(!cache.add_local(&source, &track, 100).unwrap());
        assert!(cache.get(&track.file).is_none());

        fs::write(&source, b"sound").unwrap();
        assert!(cache.add_local(&source, &track, 100).unwrap());
        let copy = cache.get(&track.file).unwrap();
        assert_eq!(fs::read(copy).unwrap(), b"sound");
    }

    #[test]
    fn tracks_move_in_and_unwanted_ones_leave() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        fs::create_dir(&old).unwrap();
        for name in ["aaaaaa.mp3", "bbbbbb.mp3", "cccccc.mp3.part"] {
            fs::write(old.join(name), name).unwrap();
        }
        let cache = Cache::open(dir.path().join("tracks")).unwrap();
        let [a, b] = ["aaaaaa.mp3", "bbbbbb.mp3"].map(|n| n.parse::<FileName>().unwrap());
        fs::write(cache.path(&a), "newer").unwrap();
        let played = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let song = OpenOptions::new().append(true).open(old.join("bbbbbb.mp3"));
        song.unwrap().set_modified(played).unwrap();
        cache.take_over(&old).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read(cache.get(&a).unwrap()).unwrap(), b"newer");
        assert_eq!(fs::read(cache.get(&b).unwrap()).unwrap(), b"bbbbbb.mp3");
        let time = fs::metadata(cache.path(&b)).unwrap().modified().unwrap();
        assert_eq!(time, played);

        fs::write(cache.part_path(&a), "half").unwrap();
        fs::write(cache.part_path(&"dddddd.mp3".parse().unwrap()), "half").unwrap();
        cache.keep_only(|| Ok(HashSet::from([b.clone()]))).unwrap();
        assert!(cache.get(&b).is_some());
        assert_eq!(fs::read_dir(&cache.dir).unwrap().count(), 1);
    }
}
