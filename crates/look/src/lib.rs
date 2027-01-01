//! Looks: themes as text, which the players on the computer and the phone share.

pub mod style;

use std::path::{Path, PathBuf};
use std::{fs, io};

use style::{MAX_LENGTH, Style};

const BUILT_IN: [(&str, &str); 14] = [
    ("Gold", include_str!("../looks/Gold.conf")),
    ("Liquid Glass", include_str!("../looks/Liquid Glass.conf")),
    ("Glass", include_str!("../looks/Glass.conf")),
    ("Aurora", include_str!("../looks/Aurora.conf")),
    ("Catppuccin", include_str!("../looks/Catppuccin.conf")),
    ("Tokyo Night", include_str!("../looks/Tokyo Night.conf")),
    ("Rose Pine", include_str!("../looks/Rose Pine.conf")),
    ("Dracula", include_str!("../looks/Dracula.conf")),
    ("Nord", include_str!("../looks/Nord.conf")),
    ("Gruvbox", include_str!("../looks/Gruvbox.conf")),
    ("Forest", include_str!("../looks/Forest.conf")),
    ("Mono", include_str!("../looks/Mono.conf")),
    ("Latte", include_str!("../looks/Latte.conf")),
    ("Paper", include_str!("../looks/Paper.conf")),
];

pub struct Looks {
    /// The look in use.
    file: PathBuf,
    /// Looks to choose from, besides those built in.
    pub dir: PathBuf,
}

pub struct Look {
    pub name: String,
    pub text: String,
    /// None for those built in.
    pub file: Option<PathBuf>,
}

/// A look that was removed and can come back.
pub enum Removed {
    BuiltIn(String),
    /// Where it was, and where it is now.
    Own(PathBuf, PathBuf),
}

impl Looks {
    pub fn new(dir: &Path) -> Self {
        Self {
            file: dir.join("look.conf"),
            dir: dir.join("looks"),
        }
    }

    /// The look in use, or the usual one.
    pub fn current(&self) -> String {
        read(&self.file).unwrap_or_else(|_| BUILT_IN[0].1.replace("\r\n", "\n"))
    }

    pub fn save_current(&self, text: &str) -> io::Result<()> {
        // In one step, as the player may be closed at any moment.
        let new = self.file.with_extension("new");
        fs::write(&new, text)?;
        fs::rename(new, &self.file)
    }

    pub fn list(&self) -> Vec<Look> {
        let built_in = BUILT_IN.iter().map(|(name, text)| Look {
            name: (*name).to_owned(),
            text: text.replace("\r\n", "\n"),
            file: None,
        });
        built_in.chain(own_looks(&self.dir)).collect()
    }

    /// Removed looks stay in a folder of their own.
    fn removed(&self) -> PathBuf {
        self.dir.join("removed")
    }

    /// Takes a look out of the list. One built in has to be hidden by the caller.
    pub fn remove(&self, look: &Look) -> io::Result<Removed> {
        let Some(file) = &look.file else {
            return Ok(Removed::BuiltIn(look.name.clone()));
        };
        fs::create_dir_all(self.removed())?;
        let target = free_name(&self.removed(), &look.name);
        fs::rename(file, &target)?;
        Ok(Removed::Own(file.clone(), target))
    }

    /// Puts a look back, beside another that has taken its name meanwhile.
    pub fn put_back(&self, was: &Path, now: &Path) -> io::Result<()> {
        let name = was.file_stem().unwrap_or_default().to_string_lossy();
        let target = match was.exists() {
            true => free_name(&self.dir, &name),
            false => was.to_owned(),
        };
        fs::rename(now, target)
    }

    /// Keeps a look that exists nowhere else before another takes its place.
    /// Changes to keys alone do not count if the keys move along.
    pub fn keep(&self, text: &str, keys_move: bool) -> io::Result<()> {
        let essence = |text: &str| {
            let mut style = Style::parse(text).0;
            if keys_move {
                style.keys.clear();
            }
            style
        };
        let same = |look: &Look| essence(&look.text) == essence(text);
        // One that was removed while in use is not wanted back.
        let removed = own_looks(&self.removed());
        if self.list().iter().chain(&removed).any(same) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        fs::write(free_name(&self.dir, "My look"), text)
    }

    /// Adds a look under a name like the given one, and returns what it got.
    pub fn add(&self, name: &str, text: &str) -> io::Result<String> {
        let plain: String = name
            .chars()
            .filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c))
            .take(60)
            .collect();
        let plain = plain.trim_matches([' ', '.']);
        let name = if plain.is_empty() { "My look" } else { plain };
        fs::create_dir_all(&self.dir)?;
        let target = free_name(&self.dir, name);
        fs::write(&target, text)?;
        Ok(target
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned())
    }

    /// Adds a look from a file, without replacing one of the same name.
    pub fn import(&self, path: &Path) -> io::Result<String> {
        let text = read(path)?;
        fs::create_dir_all(&self.dir)?;
        let target = self.dir.join(path.file_name().unwrap_or_default());
        if !target.exists() {
            fs::write(target, &text)?;
        }
        Ok(text)
    }
}

/// `name.conf`, or `name 2.conf` and so on if there is one.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.conf"));
    let mut number = 2;
    while path.exists() {
        path = dir.join(format!("{name} {number}.conf"));
        number += 1;
    }
    path
}

fn own_looks(dir: &Path) -> Vec<Look> {
    let mut own: Vec<Look> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_stem()?.to_str()?.to_owned();
            let is_look = path.extension()?.eq_ignore_ascii_case("conf");
            let text = is_look.then(|| read(&path).ok())??;
            Some(Look {
                name,
                text,
                file: Some(path),
            })
        })
        .collect();
    own.sort_by_key(|look| look.name.to_lowercase());
    own
}

fn read(path: &Path) -> io::Result<String> {
    if fs::metadata(path)?.len() > MAX_LENGTH as u64 {
        return Err(io::Error::other("this file is too large for a look"));
    }
    let text = String::from_utf8(fs::read(path)?).map_err(io::Error::other)?;
    Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_looks_have_no_mistakes() {
        for (name, text) in BUILT_IN {
            let (_, problems) = Style::parse(text);
            assert_eq!(problems, [""; 0], "{name}");
        }
        assert_eq!(Style::parse(BUILT_IN[0].1).0, Style::default());
    }

    #[test]
    fn any_name_will_do_for_a_look() {
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        for (asked, got) in [
            ("Mine", "Mine"),
            ("Mine", "Mine 2"),
            ("../../a:b", "ab"),
            (" .. ", "My look"),
        ] {
            assert_eq!(looks.add(asked, "").unwrap(), got);
        }
        assert_eq!(looks.list().len(), BUILT_IN.len() + 4);
    }

    #[test]
    fn a_changed_look_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        looks.keep(&looks.current(), false).unwrap();
        looks.keep("bind = , Q, close", true).unwrap();
        assert_eq!(looks.list().len(), BUILT_IN.len());
        for _ in 0..2 {
            looks.keep("shape {\ngap = 3\n}", true).unwrap();
        }
        looks.keep("bind = , Q, close", false).unwrap();
        let names: Vec<_> = looks.list().into_iter().map(|l| l.name).collect();
        assert_eq!(names[BUILT_IN.len()..], ["My look", "My look 2"]);
    }

    #[test]
    fn a_removed_look_comes_back_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        let text = "shape {\ngap = 3\n}";
        looks.keep(text, true).unwrap();
        let own = looks.list().pop().unwrap();
        let Removed::Own(was, now) = looks.remove(&own).unwrap() else {
            panic!("it is not built in");
        };
        // It was in use, and another is chosen.
        looks.keep(text, true).unwrap();
        assert_eq!(looks.list().len(), BUILT_IN.len());
        looks.keep("shape {\ngap = 4\n}", true).unwrap();
        looks.put_back(&was, &now).unwrap();
        let names: Vec<_> = looks.list().into_iter().map(|l| l.name).collect();
        assert_eq!(names[BUILT_IN.len()..], ["My look", "My look 2"]);
        let built_in = looks.remove(&looks.list()[0]).unwrap();
        assert!(matches!(built_in, Removed::BuiltIn(name) if name == "Gold"));
    }
}
