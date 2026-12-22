//! Everything slow about the library happens here, one job at a time, on a
//! thread with its own database connection.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use anyhow::Result;
use catbox_core::cache::Cache;
use catbox_core::media::audio_extension;
use catbox_core::{Account, AddOutcome, Catbox, Endpoints, Library};

use crate::app::cache_limit;
use crate::secrets::Secrets;

pub enum Job {
    LoadAccount,
    /// Start a new library with this userhash.
    Create(String),
    /// Join with a pairing code.
    Join(String),
    Sync,
    Upload(Vec<PathBuf>),
    /// Make a playlist public, or bring its page up to date.
    Share(String),
    /// Take the page of a playlist down, and maybe the playlist itself.
    Unshare {
        id: String,
        remove: bool,
    },
}

pub enum Update {
    /// Known now, or missing: ask the user.
    Account(Option<(Account, Catbox)>),
    LibraryChanged,
    /// Progress or an outcome for the status line.
    Status(String),
    Failed(String),
    /// The address of a playlist that is public now.
    Shared(String),
    /// Changes were made that other devices should get.
    NeedsSync,
}

pub fn start(
    dir: &Path,
    endpoints: Endpoints,
    cache: Arc<Cache>,
    notify: impl Fn(Update) + Send + 'static,
) -> Result<Sender<Job>> {
    let mut worker = Worker {
        library: Library::open(&dir.join("library.db"))?,
        secrets: Secrets::new(dir),
        endpoints,
        cache,
        account: None,
        notify: Box::new(notify),
    };
    let (jobs, queue) = channel();
    std::thread::Builder::new()
        .name("library".into())
        .spawn(move || {
            for job in queue {
                if let Err(error) = worker.run(job) {
                    (worker.notify)(Update::Failed(error.to_string()));
                }
            }
        })?;
    Ok(jobs)
}

struct Worker {
    library: Library,
    secrets: Secrets,
    endpoints: Endpoints,
    cache: Arc<Cache>,
    account: Option<(Account, Catbox)>,
    notify: Box<dyn Fn(Update) + Send>,
}

impl Worker {
    fn run(&mut self, job: Job) -> Result<()> {
        match job {
            Job::LoadAccount => {
                self.account = match self.secrets.load() {
                    Ok(Some(account)) => {
                        let catbox = self.catbox(&account)?;
                        Some((account, catbox))
                    }
                    Ok(None) => None,
                    Err(error) => {
                        (self.notify)(Update::Account(None));
                        return Err(error.into());
                    }
                };
                (self.notify)(Update::Account(self.account.clone()));
            }
            Job::Create(userhash) => {
                self.status("Creating the library…");
                let userhash: catbox_core::Userhash = userhash.parse()?;
                let catbox = Catbox::new(userhash.clone(), self.endpoints.clone())?;
                let account = self.library.create_shared(userhash, &catbox)?;
                self.signed_in(account, catbox)?;
                self.status("Library created");
            }
            Job::Join(code) => {
                self.status("Connecting…");
                let account: Account = code.parse()?;
                let catbox = self.catbox(&account)?;
                self.library.join(&account, &catbox)?;
                self.signed_in(account, catbox)?;
                (self.notify)(Update::LibraryChanged);
                self.status("Device connected");
            }
            Job::Sync => self.sync()?,
            Job::Upload(paths) => self.upload(paths)?,
            Job::Share(id) => {
                if let Some((_, catbox)) = &self.account {
                    self.status("Sharing the playlist…");
                    let url = self.library.share_playlist(&id, catbox)?;
                    self.status("Playlist shared");
                    (self.notify)(Update::LibraryChanged);
                    (self.notify)(Update::NeedsSync);
                    (self.notify)(Update::Shared(url));
                }
            }
            Job::Unshare { id, remove } => {
                if let Some((_, catbox)) = &self.account {
                    self.status("Deleting the page of the playlist…");
                    self.library.stop_sharing(&id, catbox)?;
                    if remove {
                        self.library.remove_playlist(&id)?;
                    }
                    self.status("The page of the playlist is deleted");
                    (self.notify)(Update::LibraryChanged);
                    (self.notify)(Update::NeedsSync);
                }
            }
        }
        Ok(())
    }

    fn catbox(&self, account: &Account) -> Result<Catbox> {
        Ok(Catbox::new(
            account.userhash.clone(),
            self.endpoints.clone(),
        )?)
    }

    fn signed_in(&mut self, account: Account, catbox: Catbox) -> Result<()> {
        self.secrets.save(&account)?;
        self.account = Some((account, catbox));
        (self.notify)(Update::Account(self.account.clone()));
        Ok(())
    }

    fn sync(&mut self) -> Result<()> {
        let Some((account, catbox)) = &self.account else {
            return Ok(());
        };
        self.status("Syncing…");
        let report = self.library.sync(account, catbox)?;
        if report.received > 0 {
            (self.notify)(Update::LibraryChanged);
        }
        match report.skipped.first() {
            Some((name, reason)) => self.status(&format!("Skipped {name}: {reason}")),
            None => self.status("Synced"),
        }
        Ok(())
    }

    fn upload(&mut self, paths: Vec<PathBuf>) -> Result<()> {
        let Some((_, catbox)) = &self.account else {
            return Ok(());
        };
        let mut files = Vec::new();
        for path in paths {
            collect_audio(path, &mut files);
        }
        let (mut added, mut known) = (0, 0);
        let mut errors = Vec::new();
        for (i, path) in files.iter().enumerate() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.status(&format!("Uploading {} of {}: {name}", i + 1, files.len()));
            match self.library.upload(path, catbox) {
                Ok(AddOutcome::Added(track)) => {
                    added += 1;
                    // Without the copy the track is simply downloaded later.
                    let _ = self.cache.add_local(path, &track, cache_limit());
                    (self.notify)(Update::LibraryChanged);
                }
                Ok(AddOutcome::AlreadyThere(_)) => known += 1,
                Err(error) => errors.push(format!("{name}: {error}")),
            }
        }
        let mut summary = format!("Added: {added}");
        if known > 0 {
            summary += &format!(", already there: {known}");
        }
        if added > 0 {
            (self.notify)(Update::NeedsSync);
        }
        match errors.first() {
            Some(first) => (self.notify)(Update::Failed(format!(
                "{summary}, errors: {}. {first}",
                errors.len()
            ))),
            None => self.status(&summary),
        }
        Ok(())
    }

    fn status(&self, text: &str) {
        (self.notify)(Update::Status(text.to_owned()));
    }
}

/// Audio files under `path`, in name order. Unreadable folders are skipped.
fn collect_audio(path: PathBuf, files: &mut Vec<PathBuf>) {
    if !path.is_dir() {
        files.push(path);
        return;
    }
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        // Links are not followed, so folders cannot loop.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() || (kind.is_file() && audio_extension(&entry.path()).is_some()) {
            collect_audio(entry.path(), files);
        }
    }
}
