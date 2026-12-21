use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use catbox_core::cache::Cache;
use catbox_core::catbox::parse_album_url;
use catbox_core::media::audio_extension;
use catbox_core::{
    Account, AddOutcome, Catbox, Endpoints, FileName, Library, Playlist, SyncReport, Track,
    Userhash,
};
use clap::{Parser, Subcommand};
use walkdir::WalkDir;

/// Music library on catbox.moe, shared between your devices.
///
/// Edits stay on this device until `sync`.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Where the library, downloads and account are kept.
    #[arg(long, env = "CATBOX_PLAYER_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Test server used instead of catbox.moe.
    #[arg(long, env = "CATBOX_PLAYER_SERVER", global = true, hide = true)]
    server: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a shared library. Asks for the userhash.
    Init,
    /// Join a library from another device. Asks for its pairing code.
    Join,
    /// Print the pairing code. It contains the userhash: treat it as a password.
    Pair,
    /// Exchange changes with other devices.
    Sync,
    /// Upload audio files, or folders of them.
    Upload {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Add files already on catbox, by file link or album link.
    Import {
        #[arg(required = true)]
        links: Vec<String>,
    },
    /// List tracks, optionally only those matching all words.
    List { query: Vec<String> },
    /// Download tracks for offline use and print their paths.
    Download {
        #[arg(required = true)]
        tracks: Vec<FileName>,
    },
    Like {
        #[arg(required = true)]
        tracks: Vec<FileName>,
    },
    Unlike {
        #[arg(required = true)]
        tracks: Vec<FileName>,
    },
    /// Remove tracks from the library.
    Remove {
        #[arg(required = true)]
        tracks: Vec<FileName>,
        /// Also delete the files from catbox. Cannot be undone.
        #[arg(long)]
        delete_file: bool,
    },
    #[command(subcommand)]
    Playlist(PlaylistCommand),
}

#[derive(Subcommand)]
enum PlaylistCommand {
    /// List playlists.
    List,
    /// Create a playlist.
    Create { name: String },
    /// Show the tracks of a playlist, given its name or id.
    Show { playlist: String },
    /// Append tracks to a playlist.
    Add {
        playlist: String,
        #[arg(required = true)]
        tracks: Vec<FileName>,
    },
    /// Delete a playlist; its tracks stay in the library.
    Remove { playlist: String },
}

struct App {
    dir: PathBuf,
    endpoints: Endpoints,
    library: Library,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let dir = match cli.data_dir {
        Some(dir) => dir,
        None => dirs::data_dir()
            .context("cannot find the data folder, use --data-dir")?
            .join("catbox-player"),
    };
    create_private_dir(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let endpoints = cli.server.map_or_else(Endpoints::default, |url| Endpoints {
        site: url.clone(),
        files: url,
    });
    let library = Library::open(&dir.join("library.db"))?;
    App {
        dir,
        endpoints,
        library,
    }
    .run(cli.command)
}

impl App {
    fn run(mut self, command: Command) -> Result<()> {
        match command {
            Command::Init => {
                self.ensure_no_account()?;
                let userhash: Userhash = ask("Userhash", "CATBOX_USERHASH")?.parse()?;
                let catbox = self.catbox(&userhash)?;
                let account = self.library.create_shared(userhash, &catbox)?;
                self.save_account(&account)?;
                println!("Library created. Run `catbox-player pair` to connect another device.");
            }
            Command::Join => {
                self.ensure_no_account()?;
                let account: Account = ask("Pairing code", "CATBOX_PAIR_CODE")?.parse()?;
                let catbox = self.catbox(&account.userhash)?;
                let report = self.library.join(&account, &catbox)?;
                self.save_account(&account)?;
                print_report(&report);
            }
            Command::Pair => println!("{}", self.account()?.pair_code()),
            Command::Sync => {
                let account = self.account()?;
                let catbox = self.catbox(&account.userhash)?;
                print_report(&self.library.sync(&account, &catbox)?);
            }
            Command::Upload { paths } => self.upload(&paths)?,
            Command::Import { links } => self.import(&links)?,
            Command::List { query } => {
                for track in self.library.search(&query.join(" "))? {
                    self.print_track(&track)?;
                }
            }
            Command::Download { tracks } => {
                let catbox = self.catbox(&self.account()?.userhash)?;
                let cache = self.cache()?;
                for file in &tracks {
                    let track = self
                        .library
                        .track(file)?
                        .with_context(|| format!("{file} is not in the library"))?;
                    println!("{}", cache.fetch(&catbox, &track)?.display());
                }
            }
            Command::Like { tracks } => {
                for file in &tracks {
                    self.library.set_liked(file, true)?;
                }
            }
            Command::Unlike { tracks } => {
                for file in &tracks {
                    self.library.set_liked(file, false)?;
                }
            }
            Command::Remove {
                tracks,
                delete_file,
            } => {
                let catbox = if delete_file {
                    Some(self.catbox(&self.account()?.userhash)?)
                } else {
                    None
                };
                let cache = self.cache()?;
                for file in &tracks {
                    self.library.remove_track(file)?;
                    cache.remove(file)?;
                    if let Some(catbox) = &catbox {
                        catbox.delete_file(file)?;
                    }
                }
            }
            Command::Playlist(command) => self.playlist(command)?,
        }
        Ok(())
    }

    fn upload(&mut self, paths: &[PathBuf]) -> Result<()> {
        let catbox = self.catbox(&self.account()?.userhash)?;
        let mut files = Vec::new();
        let mut failed = 0;
        for path in paths {
            if !path.is_dir() {
                files.push(path.clone());
                continue;
            }
            for entry in WalkDir::new(path).sort_by_file_name() {
                match entry {
                    Ok(e) if e.file_type().is_file() && audio_extension(e.path()).is_some() => {
                        files.push(e.into_path());
                    }
                    Ok(_) => {}
                    Err(error) => {
                        failed += 1;
                        eprintln!("error: {error}");
                    }
                }
            }
        }
        for path in &files {
            let outcome = self.library.upload(path, &catbox);
            failed += usize::from(!self.print_outcome(&path.display().to_string(), outcome)?);
        }
        self.finish_adding(failed)
    }

    fn import(&mut self, links: &[String]) -> Result<()> {
        let catbox = self.catbox(&self.account()?.userhash)?;
        let cache = self.cache()?;
        let mut failed = 0;
        for link in links {
            let files = if let Some(album) = parse_album_url(link) {
                let mut files = catbox.album_files(&album)?;
                files.retain(|f| audio_extension(Path::new(f.as_str())).is_some());
                files
            } else {
                let name = link
                    .strip_prefix(&self.endpoints.files)
                    .map_or(link.as_str(), |rest| rest.trim_start_matches('/'));
                vec![name.parse()?]
            };
            for file in &files {
                let outcome = self.library.import(file, &catbox, &cache);
                failed += usize::from(!self.print_outcome(file.as_str(), outcome)?);
            }
        }
        self.finish_adding(failed)
    }

    fn print_outcome(
        &self,
        source: &str,
        outcome: catbox_core::Result<AddOutcome>,
    ) -> Result<bool> {
        match outcome {
            Ok(AddOutcome::Added(track)) => self.print_track(&track)?,
            Ok(AddOutcome::AlreadyThere(track)) => {
                eprintln!("{source}: already in the library as {}", track.file);
            }
            Err(error) => {
                eprintln!("error: {source}: {error}");
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn finish_adding(&self, failed: usize) -> Result<()> {
        if self.library.has_unsynced_changes()? {
            eprintln!("Run `catbox-player sync` to share the changes.");
        }
        ensure!(failed == 0, "{failed} file(s) failed");
        Ok(())
    }

    fn playlist(&mut self, command: PlaylistCommand) -> Result<()> {
        match command {
            PlaylistCommand::List => {
                for p in self.library.playlists()? {
                    println!("{}\t{}\t{}", p.id, p.name, p.tracks.len());
                }
            }
            PlaylistCommand::Create { name } => {
                println!("{}", self.library.create_playlist(&name)?.id);
            }
            PlaylistCommand::Show { playlist } => {
                for file in self.find_playlist(&playlist)?.tracks {
                    // Tracks removed from the library may still be listed.
                    if let Some(track) = self.library.track(&file)? {
                        self.print_track(&track)?;
                    }
                }
            }
            PlaylistCommand::Add { playlist, tracks } => {
                let mut playlist = self.find_playlist(&playlist)?;
                for file in &tracks {
                    ensure!(
                        self.library.track(file)?.is_some(),
                        "{file} is not in the library"
                    );
                }
                playlist.tracks.extend(tracks);
                self.library.save_playlist(&playlist)?;
            }
            PlaylistCommand::Remove { playlist } => {
                let id = self.find_playlist(&playlist)?.id;
                self.library.remove_playlist(&id)?;
            }
        }
        Ok(())
    }

    fn find_playlist(&self, name_or_id: &str) -> Result<Playlist> {
        let mut found: Vec<Playlist> = self.library.playlists()?;
        found.retain(|p| p.id == name_or_id || p.name == name_or_id);
        match found.len() {
            0 => bail!("no playlist {name_or_id:?}"),
            1 => Ok(found.remove(0)),
            _ => bail!("several playlists are called {name_or_id:?}; use the id"),
        }
    }

    fn print_track(&self, track: &Track) -> Result<()> {
        let liked = if self.library.is_liked(&track.file)? {
            "♥"
        } else {
            " "
        };
        let seconds = track.duration_ms / 1000;
        println!(
            "{}\t{liked}\t{}:{:02}\t{} — {}",
            track.file,
            seconds / 60,
            seconds % 60,
            track.artist.as_deref().unwrap_or("?"),
            track.title,
        );
        Ok(())
    }

    fn catbox(&self, userhash: &Userhash) -> Result<Catbox> {
        Ok(Catbox::new(userhash.clone(), self.endpoints.clone())?)
    }

    fn cache(&self) -> Result<Cache> {
        Ok(Cache::open(self.dir.join("tracks"))?)
    }

    fn account_path(&self) -> PathBuf {
        self.dir.join("account")
    }

    fn account(&self) -> Result<Account> {
        let text = fs::read_to_string(self.account_path())
            .context("no account on this device; run `init` or `join` first")?;
        Ok(text.parse()?)
    }

    fn ensure_no_account(&self) -> Result<()> {
        ensure!(
            !self.account_path().exists(),
            "this device already has a library in {}",
            self.dir.display()
        );
        Ok(())
    }

    fn save_account(&self, account: &Account) -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let path = self.account_path();
        options
            .open(&path)
            .and_then(|mut file| file.write_all(account.pair_code().as_bytes()))
            .with_context(|| format!("cannot write {}", path.display()))
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Secrets come from the terminal, stdin or the environment, never from
/// arguments, which end up in shell history and process lists.
fn ask(what: &str, variable: &str) -> Result<String> {
    if let Ok(value) = std::env::var(variable) {
        return Ok(value);
    }
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password(format!("{what} (hidden): "))?);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line)
}

fn print_report(report: &SyncReport) {
    println!(
        "Received {} change(s), {}.",
        report.received,
        if report.published {
            "uploaded ours"
        } else {
            "nothing to upload"
        }
    );
    for (name, reason) in &report.skipped {
        eprintln!("warning: skipped {name}: {reason}");
    }
}
