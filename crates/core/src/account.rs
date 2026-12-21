use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::str::FromStr;

use crate::{Error, Result};

const PAIR_PREFIX: &str = "catbox1";

/// The account secret. Anyone holding it can delete the account's files, so
/// its `Debug` output is redacted and it has no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Userhash(String);

impl Userhash {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Userhash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Userhash(***)")
    }
}

impl FromStr for Userhash {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let value = value.trim();
        // The encryption key is derived from this value, so a short one would
        // be both a typo and a weak key.
        if value.len() < 16 || !value.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Invalid(
                "userhash must be at least 16 letters and digits; copy it from catbox.moe → Manage Account".into(),
            ));
        }
        Ok(Self(value.to_owned()))
    }
}

/// What a device needs to reach the shared library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub userhash: Userhash,
    /// Short id of the album that holds the snapshots.
    pub album: String,
}

impl Account {
    /// Text for the pairing QR code. Contains the userhash: treat as a password.
    pub fn pair_code(&self) -> String {
        format!("{PAIR_PREFIX}.{}.{}", self.userhash.expose(), self.album)
    }

    /// Reads an account written by [`save`](Self::save), if there is one.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        match fs::read_to_string(path) {
            Ok(text) => text.parse().map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::file(path, e)),
        }
    }

    /// Writes the account to a new file that only this user can read.
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)
            .and_then(|mut file| file.write_all(self.pair_code().as_bytes()))
            .map_err(|e| Error::file(path, e))
    }
}

impl FromStr for Account {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let mut parts = value.trim().split('.');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(PAIR_PREFIX), Some(userhash), Some(album), None) => {
                validate_album(album)?;
                Ok(Self {
                    userhash: userhash.parse()?,
                    album: album.to_owned(),
                })
            }
            _ => Err(Error::Invalid(
                "this is not a catbox-player pairing code".into(),
            )),
        }
    }
}

/// Creates the data folder, closed to other users.
pub fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|e| Error::file(dir, e))
}

pub(crate) fn validate_album(album: &str) -> Result<()> {
    if album.is_empty() || album.len() > 32 || !album.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::Invalid(format!("bad album id: {album:?}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_code_round_trips() {
        let account = Account {
            userhash: "098f6bcd4621d373cade4e832".parse().unwrap(),
            album: "pd412w".into(),
        };
        assert_eq!(account.pair_code().parse::<Account>().unwrap(), account);
    }

    #[test]
    fn rejects_bad_codes() {
        for code in [
            "",
            "catbox1.098f6bcd4621d373cade4e832",
            "catbox2.098f6bcd4621d373cade4e832.pd412w",
            "catbox1.098f6bcd4621d373cade4e832.pd/12w",
            "catbox1.short.pd412w",
        ] {
            assert!(code.parse::<Account>().is_err(), "{code}");
        }
    }

    #[test]
    fn debug_hides_the_secret() {
        let hash: Userhash = "098f6bcd4621d373cade4e832".parse().unwrap();
        assert!(!format!("{hash:?}").contains("098f"));
    }
}
