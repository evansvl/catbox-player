//! Music from other sites, by a link or by words. The work is done by yt-dlp,
//! a program of its own: the one installed on the computer, or one downloaded
//! from its releases when the listener asks for that.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use catbox_core::imported;
use catbox_core::media::NewTags;
use catbox_core::proxies::FREE;
use serde::Deserialize;

const LATEST: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const ASSET: &str = if cfg!(windows) {
    "yt-dlp.exe"
} else {
    "yt-dlp_linux"
};
const PROGRAM: &str = if cfg!(windows) {
    "yt-dlp.exe"
} else {
    "yt-dlp"
};
/// Runs the scripts of YouTube for yt-dlp, which gets nothing there without.
const ENGINES: &str = "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest";
const ENGINE_ASSET: &str = if cfg!(windows) {
    "qjs-windows-x86_64.exe"
} else {
    "qjs-linux-x86_64"
};
const ENGINE: &str = if cfg!(windows) { "qjs.exe" } else { "qjs" };
/// Another one, which yt-dlp finds by itself.
const DENO: &str = if cfg!(windows) { "deno.exe" } else { "deno" };
/// Sound the player can play as it is, so that nothing has to be converted.
/// First without surround versions, which are large. SoundCloud gives only the
/// first seconds of some tracks; those are not worth having.
const FORMATS: &str = "ba[ext=m4a][audio_channels<=?2][format_id!*=preview]/\
                       ba[ext=mp3][format_id!*=preview]/ba[ext=opus][format_id!*=preview]/\
                       ba[ext=ogg]/ba[ext=flac]/ba[ext=wav]/\
                       ba[ext=m4a][format_id!*=preview]/\
                       b[ext=mp3][format_id!*=preview]/b[ext=m4a][format_id!*=preview]";
/// Lines that start with an `@` are for [`share`].
const PROGRESS: &str = "download:@%(progress.downloaded_bytes)s \
                        %(progress.total_bytes,progress.total_bytes_estimate)s";
const MOST: usize = 500;
/// What catbox takes.
const MAX_SIZE: &str = "200M";
const MAX_COVER: u32 = 800;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Site {
    YouTube,
    SoundCloud,
}

/// A track on another site.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub url: String,
    /// Its place, counted from 1, if the address is that of a whole list.
    pub index: Option<usize>,
    pub title: String,
    pub artist: String,
    pub seconds: Option<f64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// Of the album or playlist, if the link leads to one.
    pub name: Option<String>,
    pub items: Vec<Item>,
}

/// A file that has been downloaded.
pub struct Fetched {
    pub path: PathBuf,
    pub tags: NewTags,
}

/// What yt-dlp says about a track or a list of them.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Info {
    title: Option<String>,
    track: Option<String>,
    artist: Option<String>,
    artists: Option<Vec<String>>,
    creators: Option<Vec<String>>,
    album: Option<String>,
    genre: Option<String>,
    genres: Option<Vec<String>>,
    uploader: Option<String>,
    channel: Option<String>,
    duration: Option<f64>,
    url: Option<String>,
    webpage_url: Option<String>,
    ie_key: Option<String>,
    extractor_key: Option<String>,
    filepath: Option<PathBuf>,
    entries: Option<Vec<Option<Info>>>,
}

/// The program, if there is one with all it needs. Its own copy in `dir` comes
/// first, as it was asked for after the other did not do.
pub fn program(dir: &Path) -> Option<PathBuf> {
    let own = dir.join(PROGRAM);
    if own.is_file() && dir.join(ENGINE).is_file() {
        return Some(own);
    }
    installed(PROGRAM).filter(|_| installed(DENO).is_some())
}

fn installed(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// Puts the latest versions into `dir`.
pub fn install(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    for (latest, asset, name) in [(ENGINES, ENGINE_ASSET, ENGINE), (LATEST, ASSET, PROGRAM)] {
        let data = crate::update::asset(latest, asset)?;
        let new = dir.join(format!("{name}.new"));
        std::fs::write(&new, data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
        }
        std::fs::rename(new, dir.join(name))?;
    }
    Ok(())
}

/// yt-dlp, and how it gets to the network.
#[derive(Clone)]
pub struct Tool {
    /// See [`program`].
    pub program: PathBuf,
    pub through: Through,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Through {
    Nothing,
    /// Free proxies that are found when they are needed.
    Free,
    /// See [`proxy`].
    Own(String),
}

/// The address of a proxy as yt-dlp wants it. Nothing if there is no text.
pub fn proxy(text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (kind, rest) = text.split_once("://").unwrap_or(("http", text));
    let kind = kind.to_ascii_lowercase();
    let rest = rest.trim_end_matches('/');
    let place = rest.rsplit_once('@').map_or(rest, |(_, place)| place);
    let port = place.rsplit_once(':').filter(|(host, _)| !host.is_empty());
    let port = port.and_then(|(_, port)| port.parse::<u16>().ok());
    ensure!(
        matches!(kind.as_str(), "http" | "socks5" | "socks5h")
            && port.is_some_and(|port| port > 0)
            && !rest.contains(|c: char| c.is_whitespace() || c == '/'),
        "write the proxy as socks5://address:port or http://address:port"
    );
    Ok(Some(format!("{kind}://{rest}")))
}

/// Tracks behind a link, or those found by words.
pub fn find(tool: &Tool, query: &str, site: Site, stop: &AtomicBool) -> Result<Found> {
    let query = query.trim();
    let is_link = is_link(query);
    let target = match site {
        _ if is_link => query.to_owned(),
        Site::YouTube => format!("ytsearch15:{query}"),
        Site::SoundCloud => format!("scsearch15:{query}"),
    };
    let most = MOST.to_string();
    let output = run(
        tool,
        &["--flat-playlist", "--playlist-end", &most, "-J"],
        &target,
        Duration::from_secs(120),
        stop,
        |_| {},
    )?;
    let info: Info = serde_json::from_str(&output).context("yt-dlp gave a strange answer")?;
    let mut found = listed(info, query);
    if !is_link {
        found.name = None;
    }
    Ok(found)
}

fn is_link(text: &str) -> bool {
    let lower = text.to_lowercase();
    let address = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    address.is_some_and(|a| !a.is_empty()) && !text.contains(char::is_whitespace)
}

fn listed(info: Info, link: &str) -> Found {
    fn collect(list: Info, items: &mut Vec<Item>) {
        let page = list.webpage_url;
        for (i, entry) in list.entries.into_iter().flatten().enumerate() {
            let Some(entry) = entry else { continue };
            // Some sites have one page for all tracks of an album.
            let index = (page.is_some() && entry.webpage_url == page).then_some(i + 1);
            if entry.entries.is_some() {
                collect(entry, items);
            } else if items.len() < MOST {
                items.extend(item(entry, index));
            }
        }
    }
    let mut found = Found::default();
    if info.entries.is_some() {
        found.name = info.title.clone().filter(|name| !name.trim().is_empty());
        collect(info, &mut found.items);
    } else {
        // Its own `url` is the address of the sound, which expires.
        let url = info.webpage_url.clone().or_else(|| Some(link.to_owned()));
        found.items.extend(item(Info { url, ..info }, None));
    }
    found
}

fn item(info: Info, index: Option<usize>) -> Option<Item> {
    let url = info.webpage_url.clone().or_else(|| info.url.clone())?;
    if !is_link(&url) {
        return None;
    }
    let tags = tags(&info);
    let title = match tags.title.is_empty() {
        // Some lists have only links.
        true => name_in(&url),
        false => tags.title,
    };
    Some(Item {
        url,
        index,
        title,
        artist: tags.artist,
        seconds: info.duration,
    })
}

/// `https://site/artist/some-song?x=1` is probably "some song".
fn name_in(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let last = path.trim_end_matches('/').rsplit('/').next();
    last.unwrap_or_default().replace(['-', '_'], " ")
}

/// Downloads a track into `dir`. Some links turn out to have several.
pub fn fetch(
    tool: &Tool,
    item: &Item,
    dir: &Path,
    stop: &AtomicBool,
    progress: impl Fn(f32) + Send + Sync + 'static,
) -> Result<Vec<Fetched>> {
    ensure!(is_link(&item.url), "this is not a link");
    let folder = dir.to_str().context("the data folder has a strange name")?;
    let fields = "title,track,artist,artists,creators,album,genre,genres,uploader,channel,extractor_key,filepath";
    let index = item.index.map_or(":".to_owned(), |i| i.to_string());
    let output = run(
        tool,
        &[
            "--progress",
            "--newline",
            "--progress-delta",
            "0.2",
            "--progress-template",
            PROGRESS,
            "--playlist-items",
            &index,
            "--no-mtime",
            "--write-thumbnail",
            "--windows-filenames",
            "--match-filters",
            "!is_live",
            "--max-filesize",
            MAX_SIZE,
            "--format",
            FORMATS,
            "--paths",
            folder,
            "--output",
            "%(id).80s.%(ext)s",
            "--print",
            &format!("after_move:%(.{{{fields}}})j"),
        ],
        &item.url,
        Duration::from_secs(15 * 60),
        stop,
        progress,
    )?;
    let mut fetched = Vec::new();
    for line in output.lines().filter(|l| l.starts_with('{')) {
        let info: Info = serde_json::from_str(line).context("yt-dlp gave a strange answer")?;
        let Some(path) = &info.filepath else { continue };
        ensure!(path.starts_with(dir), "yt-dlp put the file somewhere else");
        let mut tags = tags(&info);
        tags.cover = cover_beside(path);
        fetched.push(Fetched {
            path: path.clone(),
            tags,
        });
    }
    ensure!(
        !fetched.is_empty(),
        "there is no sound the player can play, or the file is too large"
    );
    Ok(fetched)
}

/// Runs yt-dlp and returns what it prints. Of free proxies, several are tried.
fn run(
    tool: &Tool,
    args: &[&str],
    target: &str,
    limit: Duration,
    stop: &AtomicBool,
    progress: impl Fn(f32) + Send + Sync + 'static,
) -> Result<String> {
    const TRIES: u32 = 4;
    let progress = Arc::new(progress);
    let is_free = tool.through == Through::Free;
    let target = match target.split_once("://") {
        // Strangers could read and change what is not encrypted.
        Some((kind, rest)) if is_free && kind.eq_ignore_ascii_case("http") => {
            &format!("https://{rest}")
        }
        _ => target,
    };
    let mut args = args.to_vec();
    if is_free {
        // What came through another one may be the start of another file.
        args.push("--no-continue");
    }
    let run = |proxy: Option<&str>| {
        let proxies = proxy.map(|proxy| (proxy, if is_free { NOWHERE } else { proxy }));
        run_through(&tool.program, proxies, &args, target, limit, stop, {
            let progress = progress.clone();
            move |done| progress(done)
        })
    };
    match &tool.through {
        Through::Nothing => return run(None),
        Through::Own(proxy) => return run(Some(proxy)),
        Through::Free => {}
    }
    let mut tried = 1;
    loop {
        let address = FREE.get(stop)?;
        let result = run(Some(&format!("http://{address}")));
        let Err(error) = &result else { return result };
        if tried == TRIES || stop.load(Ordering::Relaxed) || is_hopeless(&error.to_string()) {
            return result;
        }
        FREE.give_up(&address);
        tried += 1;
    }
}

/// Whether another way to the site would not change this error.
fn is_hopeless(error: &str) -> bool {
    let error = error.to_lowercase();
    let signs = [
        "video unavailable",
        "private video",
        "been removed",
        "unsupported url",
    ];
    // These depend on where the proxy is, or on what others did with it.
    let elsewhere = ["country", "try again later"];
    signs.iter().any(|sign| error.contains(sign))
        && !elsewhere.iter().any(|sign| error.contains(sign))
}

/// Nobody answers there, so that what goes there fails.
const NOWHERE: &str = "http://127.0.0.1:9";

/// `proxy` is the one for encrypted connections and that for others.
fn run_through(
    program: &Path,
    proxy: Option<(&str, &str)>,
    args: &[&str],
    target: &str,
    limit: Duration,
    stop: &AtomicBool,
    progress: impl Fn(f32) + Send + 'static,
) -> Result<String> {
    let mut command = Command::new(program);
    if let Some((proxy, others)) = proxy {
        // Other users could read a password among the arguments.
        command
            .env("https_proxy", proxy)
            .env("http_proxy", others)
            .env("all_proxy", others);
        command.env_remove("no_proxy").env_remove("NO_PROXY");
    }
    let engine = program.with_file_name(ENGINE);
    if engine.is_file() {
        let mut runtime = std::ffi::OsString::from("quickjs:");
        runtime.push(engine);
        command.arg("--js-runtimes").arg(runtime);
    }
    command
        // Settings made for other uses would get in the way.
        .args(["--ignore-config", "--no-warnings", "--no-playlist"])
        .args(["--encoding", "utf-8", "--socket-timeout", "20"])
        .args(args)
        // Whatever comes after this cannot be an option.
        .arg("--")
        .arg(OsStr::new(target))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide(&mut command);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().context("cannot start yt-dlp")?;
    let (output, errors) = (child.stdout.take(), child.stderr.take());
    let output = std::thread::spawn(move || {
        let mut text = String::new();
        let mut lines = output.map(BufReader::new);
        let mut line = Vec::new();
        while let Some(lines) = &mut lines
            && lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0)
        {
            let read = String::from_utf8_lossy(&line);
            match read.strip_prefix('@') {
                Some(numbers) => share(numbers).into_iter().for_each(&progress),
                None => text.push_str(&read),
            }
            line.clear();
        }
        text
    });
    let errors = std::thread::spawn(move || {
        let mut data = Vec::new();
        if let Some(mut errors) = errors {
            let _ = errors.read_to_end(&mut data);
        }
        String::from_utf8_lossy(&data).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let stopped = stop.load(Ordering::Relaxed);
        if stopped || started.elapsed() > limit {
            end(&mut child);
            bail!(if stopped {
                "stopped"
            } else {
                "it takes too long"
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let output = output.join().unwrap_or_default();
    // A list with a few unavailable tracks is still of use.
    if !status.success() && matches!(output.trim(), "" | "null") {
        bail!(problem(&errors.join().unwrap_or_default()));
    }
    Ok(output)
}

/// How much of a file is there, out of `downloaded total`.
fn share(numbers: &str) -> Option<f32> {
    let (done, total) = numbers.trim().split_once(' ')?;
    let (done, total): (f64, f64) = (done.parse().ok()?, total.parse().ok()?);
    (total > 0.0).then(|| (done / total).clamp(0.0, 1.0) as f32)
}

/// Ends yt-dlp. Its releases unpack themselves and go on in a second process,
/// which has to end too.
fn end(child: &mut Child) {
    let id = child.id();
    let mut command;
    if cfg!(windows) {
        command = Command::new("taskkill");
        command.args(["/F", "/T", "/PID", &id.to_string()]);
    } else {
        command = Command::new("kill");
        command.args(["-KILL", "--", &format!("-{id}")]);
    }
    hide(&mut command);
    let _ = command.stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

/// Keeps a console from flashing up on Windows.
fn hide(_command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        _command.creation_flags(CREATE_NO_WINDOW);
    }
}

/// The first error, without advice meant for the command line.
fn problem(errors: &str) -> String {
    let line = errors.lines().find_map(|l| l.strip_prefix("ERROR:"));
    let line = line.unwrap_or("yt-dlp did not work").trim();
    if line.starts_with("[DRM]") {
        return "This site protects its music. Search for the title instead".into();
    }
    if line.contains("Requested format is not available") {
        return "the site gives only a preview, or nothing the player can play".into();
    }
    let line = match line.strip_prefix('[') {
        // `[youtube] id: what is wrong`
        Some(rest) => rest.split_once(": ").map_or(line, |(_, what)| what),
        None => line,
    };
    let end = line.find("; please report").unwrap_or(line.len());
    line[..end].chars().take(200).collect()
}

/// Names as they should be in the library.
fn tags(info: &Info) -> NewTags {
    let text = |value: &Option<String>| value.as_deref().unwrap_or_default().trim().to_owned();
    let site = info.extractor_key.as_ref().or(info.ie_key.as_ref());
    let listed = info
        .artists
        .as_ref()
        .or(info.creators.as_ref())
        .map(|a| a.join(", "));
    let mut artist = listed.unwrap_or_else(|| text(&info.artist));
    let mut title = text(&info.track);
    // There, both are only a copy of the usual title and the uploader.
    let copies = site.is_some_and(|s| s.to_lowercase().starts_with("soundcloud"));
    if title.is_empty() || artist.is_empty() || copies {
        let from = [&info.uploader, &info.channel].map(text);
        // An address is nobody's name.
        let is_name = |n: &String| !n.is_empty() && !(n.contains('@') && !n.contains(' '));
        let from = from.into_iter().find(is_name).unwrap_or_default();
        let (first, second) = imported::names(&text(&info.title), &from);
        // Who is named in the title comes before a mere copy.
        artist = match artist.is_empty() || first != imported::uploader(&from) {
            true => first,
            false => artist,
        };
        title = second;
    }
    NewTags {
        title,
        artist,
        album: text(&info.album),
        genre: match &info.genres {
            Some(genres) => genres.join("; "),
            None => text(&info.genre),
        },
        cover: None,
    }
}

/// The picture that has come with a file, as a square.
fn cover_beside(path: &Path) -> Option<Vec<u8>> {
    let picture = ["webp", "jpg", "jpeg", "png"]
        .iter()
        .map(|extension| path.with_extension(extension))
        .find(|path| path.is_file())?;
    let data = std::fs::read(picture).ok()?;
    // The ending is not always true.
    let picture = image::load_from_memory(&data).ok()?;
    let side = picture.width().min(picture.height());
    let (x, y) = ((picture.width() - side) / 2, (picture.height() - side) / 2);
    let mut picture = picture.crop_imm(x, y, side, side);
    if side > MAX_COVER {
        picture = picture.thumbnail(MAX_COVER, MAX_COVER);
    }
    let mut cover = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cover, 90);
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(cover)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(json: &str) -> (String, String) {
        let tags = tags(&serde_json::from_str(json).unwrap());
        (tags.artist, tags.title)
    }

    #[test]
    fn names_are_taken_from_what_a_site_gives() {
        let is = |json, artist: &str, title: &str| {
            assert_eq!(named(json), (artist.to_owned(), title.to_owned()));
        };
        is(
            r#"{"title":"Band - Song (Official Video) [4K]","channel":"BandVEVO"}"#,
            "Band",
            "Song",
        );
        is(
            r#"{"title":"x","track":"Song - Remastered","artists":["A","B"]}"#,
            "A, B",
            "Song - Remastered",
        );
        is(
            r#"{"title":"Song (Slowed) (Lyrics)","uploader":"Somebody - Topic"}"#,
            "Somebody",
            "Song (Slowed)",
        );
        is(
            r#"{"title":"DJ – Night","track":"DJ – Night","artists":["Label"],"ie_key":"Soundcloud"}"#,
            "DJ",
            "Night",
        );
        is(r#"{"title":"(Official Audio)"}"#, "", "(Official Audio)");
        is(
            r#"{"title":"Live (at home","uploader":"Me"}"#,
            "Me",
            "Live (at home",
        );
    }

    #[test]
    fn lists_inside_lists_become_one() {
        let info = r#"{"title":"Mix","entries":[
            {"url":"https://a/1","title":"One","duration":61.5}, null,
            {"title":"Inner","entries":[{"url":"https://a/some-song?x=1"},{"url":"file:///etc/x"}]}]}"#;
        let found = listed(serde_json::from_str(info).unwrap(), "https://a");
        assert_eq!(found.name.as_deref(), Some("Mix"));
        let names: Vec<_> = found.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(names, ["One", "some song"]);
        let one = r#"{"title":"One","url":"https://cdn/x","webpage_url":"https://a/1"}"#;
        let found = listed(serde_json::from_str(one).unwrap(), "https://a/short");
        assert_eq!(
            (found.name, found.items[0].url.as_str()),
            (None, "https://a/1")
        );
    }

    #[test]
    fn tracks_on_one_page_are_told_apart() {
        let info = r#"{"title":"Album","webpage_url":"https://a/album","entries":[
            {"webpage_url":"https://a/album","url":"https://cdn/1","title":"One"}, null,
            {"webpage_url":"https://a/album","url":"https://cdn/3","title":"Three"},
            {"webpage_url":"https://a/four","title":"Four","uploader":"me@a.net"}]}"#;
        let found = listed(serde_json::from_str(info).unwrap(), "https://a/album");
        let places: Vec<_> = found.items.iter().map(|i| i.index).collect();
        assert_eq!(places, [Some(1), Some(3), None]);
        assert!(found.items.iter().all(|i| i.artist.is_empty()));
        assert_eq!(found.items[1].url, "https://a/album");
    }

    #[test]
    fn only_web_addresses_are_links() {
        for link in ["https://youtu.be/x", "HTTP://a.b"] {
            assert!(is_link(link));
        }
        for other in [
            "--exec calc",
            "file:///c:/x",
            "some song",
            "https://",
            "https://a b",
        ] {
            assert!(!is_link(other), "{other}");
        }
    }

    /// With the yt-dlp of this computer: `cargo test -p catbox-desktop -- --ignored`
    #[test]
    #[ignore = "needs the internet and yt-dlp"]
    fn a_track_comes_through_a_free_proxy() {
        let dir = std::env::temp_dir().join("catbox-player-proxy-test");
        std::fs::create_dir_all(&dir).unwrap();
        let program = program(&dir).unwrap();
        let tool = Tool {
            program,
            through: Through::Free,
        };
        let link = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
        let stop = AtomicBool::new(false);
        let found = find(&tool, link, Site::YouTube, &stop).unwrap();
        let files = fetch(&tool, &found.items[0], &dir, &stop, |_| {}).unwrap();
        assert!(files[0].path.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn proxies_are_understood() {
        let good = |text: &str| proxy(text).unwrap().unwrap();
        assert!(proxy("  ").unwrap().is_none());
        assert_eq!(good(" 10.0.0.1:8080 "), "http://10.0.0.1:8080");
        assert_eq!(good("SOCKS5://a:b@host:1080/"), "socks5://a:b@host:1080");
        for bad in ["host", "ftp://a:1", "http://:80", "a:0", "a b:1", "a:1/x"] {
            assert!(proxy(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn progress_is_a_share_of_the_whole() {
        assert_eq!(share("512 1024\r\n"), Some(0.5));
        assert_eq!(share("20 10"), Some(1.0));
        for unknown in ["512 NA", "NA NA", "5 0", ""] {
            assert_eq!(share(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn errors_are_short() {
        let text = "WARNING: x\nERROR: [youtube] abc: Video unavailable; please report this\n";
        assert_eq!(problem(text), "Video unavailable");
        assert_eq!(problem(""), "yt-dlp did not work");
        assert!(is_hopeless(&problem(text)));
        assert!(!is_hopeless("Video unavailable. Blocked in your country"));

        assert!(!is_hopeless(
            "Tunnel connection failed: 503 Service Unavailable"
        ));
        assert!(problem("ERROR: [DRM] The requested site").contains("Search"));
    }
}
