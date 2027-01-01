//! Everything slow about the library happens here, one job at a time, on a
//! thread with its own database connection.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};

use anyhow::Result;
use catbox_core::cache::Cache;
use catbox_core::media::{audio_extension, write_tags};
use catbox_core::{Account, AddOutcome, Catbox, Endpoints, Library, Track};

use crate::app::cache_limit;
use crate::fetch::{self, Fetched};
use crate::secrets::Secrets;

pub enum Job {
    LoadAccount,
    /// Start a new library with this userhash.
    Create(String),
    /// Join with a pairing code.
    Join(String),
    Sync,
    Upload(Vec<PathBuf>),
    Import(Import),
    /// Make a playlist public, or bring its page up to date.
    Share(String),
    /// Take the page of a playlist down, and maybe the playlist itself.
    Unshare {
        id: String,
        remove: bool,
    },
}

pub struct Import {
    /// See [`fetch::program`].
    pub program: PathBuf,
    pub items: Vec<fetch::Item>,
    /// Also make a playlist of this name.
    pub playlist: Option<String>,
    pub stop: Arc<AtomicBool>,
}

pub enum Update {
    /// Known now, or missing: ask the user.
    Account(Option<(Account, Catbox)>),
    LibraryChanged,
    /// Progress or an outcome for the status line.
    Status(String),
    /// How far along the work of the last status is, from 0 to 1.
    Progress(f32),
    Failed(String),
    Synced,
    /// Changes could not be exchanged now, and why. It is worth trying again.
    NotSynced(String),
    /// The address of a playlist that is public now.
    Shared(String),
    /// Work on an [`Import`] is over, well or not.
    Imported,
    /// Changes were made that other devices should get.
    NeedsSync,
}

pub fn start(
    dir: &Path,
    endpoints: Endpoints,
    cache: Arc<Cache>,
    notify: impl Fn(Update) + Send + Sync + 'static,
) -> Result<Sender<Job>> {
    let mut worker = Worker {
        library: Library::open(&dir.join("library.db"))?,
        secrets: Secrets::new(dir),
        endpoints,
        cache,
        incoming: std::path::absolute(dir)?.join("incoming"),
        account: None,
        notify: Arc::new(notify),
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
    /// For files on their way from other sites to catbox.
    incoming: PathBuf,
    account: Option<(Account, Catbox)>,
    notify: Arc<dyn Fn(Update) + Send + Sync>,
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
            Job::Sync => match self.sync() {
                Err(error) if is_transient(&error) => {
                    (self.notify)(Update::NotSynced(error.to_string()));
                }
                result => {
                    result?;
                    (self.notify)(Update::Synced);
                }
            },
            Job::Upload(paths) => self.upload(paths)?,
            Job::Import(import) => {
                let result = self.import(import);
                if let Err(error) = result {
                    (self.notify)(Update::Failed(error.to_string()));
                }
                (self.notify)(Update::Imported);
            }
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
            match self.library.upload_watched(path, catbox, self.progress()) {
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
        if added > 0 {
            (self.notify)(Update::NeedsSync);
        }
        self.sum_up("Added", added, known, &errors);
        Ok(())
    }

    /// Downloads tracks from other sites and uploads them. One that does not
    /// work does not stop the others.
    fn import(&mut self, import: Import) -> Result<()> {
        if self.account.is_none() {
            return Ok(());
        }
        let count = import.items.len();
        let (mut added, mut known) = (0, 0);
        let mut tracks: Vec<Track> = Vec::new();
        let mut errors = Vec::new();
        for (i, item) in import.items.iter().enumerate() {
            if import.stop.load(Ordering::Relaxed) {
                break;
            }
            let what = format!("{} of {count}: {}", i + 1, item.title);
            match self.import_one(&import, item, &what, &mut errors) {
                Ok(outcomes) => {
                    for outcome in outcomes {
                        let (AddOutcome::Added(track) | AddOutcome::AlreadyThere(track)) = &outcome;
                        tracks.push(track.clone());
                        match outcome {
                            AddOutcome::Added(_) => added += 1,
                            AddOutcome::AlreadyThere(_) => known += 1,
                        }
                    }
                }
                Err(_) if import.stop.load(Ordering::Relaxed) => {}
                Err(error) => errors.push(format!("{}: {error}", item.title)),
            }
            let _ = std::fs::remove_dir_all(&self.incoming);
        }
        if let Some(name) = import.playlist.filter(|_| !tracks.is_empty()) {
            // The rest of an album goes where the first part went.
            let known = self
                .library
                .playlists()?
                .into_iter()
                .find(|p| p.name == name);
            let mut playlist = match known {
                Some(playlist) => playlist,
                None => self.library.create_playlist(&name)?,
            };
            for track in &tracks {
                if !playlist.tracks.contains(&track.file) {
                    playlist.tracks.push(track.file.clone());
                }
            }
            self.library.save_playlist(&playlist)?;
        }
        if !tracks.is_empty() {
            (self.notify)(Update::LibraryChanged);
            (self.notify)(Update::NeedsSync);
        }
        self.sum_up("Imported", added, known, &errors);
        Ok(())
    }

    fn import_one(
        &mut self,
        import: &Import,
        item: &fetch::Item,
        what: &str,
        errors: &mut Vec<String>,
    ) -> Result<Vec<AddOutcome>> {
        // Sites may give another file each time, so the contents do not tell.
        let mark = format!("imported.{}.{}", item.index.unwrap_or(0), item.url);
        if let Some(file) = self.library.setting(&mark)?
            && let Some(track) = self.library.track(&file)?
        {
            return Ok(vec![AddOutcome::AlreadyThere(track)]);
        }
        std::fs::create_dir_all(&self.incoming)?;
        self.status(&format!("Downloading {what}…"));
        let fetched = fetch::fetch(
            &import.program,
            item,
            &self.incoming,
            &import.stop,
            self.progress(),
        )?;
        self.status(&format!("Uploading {what}…"));
        let single = fetched.len() == 1;
        let mut outcomes = Vec::new();
        for file in &fetched {
            match self.add_fetched(file) {
                Ok(outcome) => outcomes.push(outcome),
                // The others of the same link are still of use.
                Err(error) => errors.push(format!("{}: {error}", item.title)),
            }
        }
        if let [AddOutcome::Added(track) | AddOutcome::AlreadyThere(track)] = &outcomes[..]
            && single
        {
            self.library.set_setting(&mark, &track.file)?;
        }
        Ok(outcomes)
    }

    fn add_fetched(&mut self, Fetched { path, tags }: &Fetched) -> Result<AddOutcome> {
        let Some((_, catbox)) = &self.account else {
            anyhow::bail!("there is no library");
        };
        // Without tags in the file the library still gets the names.
        let _ = write_tags(path, tags);
        let mut outcome = self.library.upload_watched(path, catbox, self.progress())?;
        if let AddOutcome::Added(track) = &mut outcome {
            let some = |text: &str| Some(text.to_owned()).filter(|t| !t.is_empty());
            let mut named = track.clone();
            named.title = some(&tags.title).unwrap_or(named.title);
            named.artist = some(&tags.artist).or(named.artist);
            named.album = some(&tags.album).or(named.album);
            named.genre = some(&tags.genre).or(named.genre);
            if named != *track {
                self.library.update_track(&named)?;
                *track = named;
            }
            // Without the copy the track is simply downloaded later.
            let _ = self.cache.add_local(path, track, cache_limit());
            (self.notify)(Update::LibraryChanged);
        }
        Ok(outcome)
    }

    fn sum_up(&self, what: &str, added: usize, known: usize, errors: &[String]) {
        let mut summary = format!("{what}: {added}");
        if known > 0 {
            summary += &format!(", already there: {known}");
        }
        match errors.first() {
            Some(first) => (self.notify)(Update::Failed(format!(
                "{summary}, errors: {}. {first}",
                errors.len()
            ))),
            None => self.status(&summary),
        }
    }

    /// Passes progress on, in whole percents so as not to flood the window.
    fn progress(&self) -> impl Fn(f32) + Send + Sync + 'static {
        let notify = self.notify.clone();
        let last = AtomicU32::new(u32::MAX);
        move |done| {
            let percent = (done * 100.0) as u32;
            if last.swap(percent, Ordering::Relaxed) != percent {
                notify(Update::Progress(done));
            }
        }
    }

    fn status(&self, text: &str) {
        (self.notify)(Update::Status(text.to_owned()));
    }
}

fn is_transient(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<catbox_core::Error>()
        .is_some_and(catbox_core::Error::is_transient)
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
