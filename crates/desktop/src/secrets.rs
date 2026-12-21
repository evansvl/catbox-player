//! Where the account is kept: the system keyring, or, where there is none, a
//! private file, which is also what the command line tool uses.

use std::path::{Path, PathBuf};

use catbox_core::{Account, Result};

pub struct Secrets {
    file: PathBuf,
    /// Tells apart libraries in different folders.
    user: String,
}

impl Secrets {
    pub fn new(dir: &Path) -> Self {
        Self {
            file: dir.join("account"),
            user: dir.display().to_string(),
        }
    }

    pub fn load(&self) -> Result<Option<Account>> {
        // Any keyring trouble counts as "not there": the file is next, and
        // after that the user can enter the code again.
        match self.entry().and_then(|e| e.get_password()) {
            Ok(code) => code.parse().map(Some),
            Err(_) => Account::load(&self.file),
        }
    }

    pub fn save(&self, account: &Account) -> Result<()> {
        match self
            .entry()
            .and_then(|e| e.set_password(&account.pair_code()))
        {
            Ok(()) => Ok(()),
            Err(_) => account.save(&self.file),
        }
    }

    fn entry(&self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("catbox-player", &self.user)
    }
}
