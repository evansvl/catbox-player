//! Starting along with the computer, without a window.

use std::io;

/// Tells the player to start in the tray.
pub const FLAG: &str = "--hidden";

#[cfg(windows)]
mod system {
    use std::io;

    use windows_registry::CURRENT_USER;

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Catbox Player";

    pub fn is_on() -> bool {
        let key = CURRENT_USER.open(KEY);
        key.is_ok_and(|key| key.get_string(NAME).is_ok())
    }

    pub fn set(on: bool) -> io::Result<()> {
        let key = CURRENT_USER.create(KEY).map_err(io::Error::from)?;
        if on {
            let program = std::env::current_exe()?;
            let command = format!("\"{}\" {}", program.display(), super::FLAG);
            key.set_string(NAME, command).map_err(io::Error::from)
        } else {
            key.remove_value(NAME).map_err(io::Error::from)
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::io;
    use std::path::PathBuf;

    fn file() -> io::Result<PathBuf> {
        let dir = dirs::config_dir().ok_or(io::ErrorKind::NotFound)?;
        Ok(dir.join("autostart/catbox-player.desktop"))
    }

    pub fn is_on() -> bool {
        file().is_ok_and(|file| file.exists())
    }

    pub fn set(on: bool) -> io::Result<()> {
        let file = file()?;
        if !on {
            return std::fs::remove_file(file);
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // An AppImage runs from a folder that is another one each time.
        let program = match std::env::var_os("APPIMAGE") {
            Some(image) => PathBuf::from(image),
            None => std::env::current_exe()?,
        };
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Catbox Player\nExec=\"{}\" {}\n",
            program.display(),
            super::FLAG
        );
        std::fs::write(file, text)
    }
}

pub fn is_on() -> bool {
    system::is_on()
}

pub fn set(on: bool) -> io::Result<()> {
    if on == is_on() {
        return Ok(());
    }
    system::set(on)
}
