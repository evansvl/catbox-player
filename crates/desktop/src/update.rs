//! New versions, from the releases on GitHub.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use catbox_core::releases;
pub use catbox_core::releases::PAGE;
use sha2::{Digest, Sha256};

const INSTALLER: &str = "catbox-player-setup.exe";
const MAX_SIZE: u64 = 300 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    installer: Option<Installer>,
}

#[derive(Clone, Debug, PartialEq)]
struct Installer {
    url: String,
    sha256: String,
}

/// The latest release if it is newer than this program.
pub fn check() -> Result<Option<Release>> {
    let latest = releases::latest()?;
    Ok(latest.and_then(|latest| newer(latest, env!("CARGO_PKG_VERSION"))))
}

fn newer(latest: releases::Release, current: &str) -> Option<Release> {
    if !latest.is_newer_than(current) {
        return None;
    }
    let version = latest.version().to_owned();
    let installer = latest.assets.into_iter().find(|a| a.name == INSTALLER);
    let installer = installer.and_then(|asset| {
        // One that cannot be checked is not run.
        let sha256 = asset.sha256()?;
        Some(Installer {
            url: asset.url,
            sha256,
        })
    });
    Some(Release { version, installer })
}

impl Release {
    /// Whether [`download`](Self::download) and [`install`] will do. If not,
    /// there is still the page of the release.
    pub fn can_install(&self) -> bool {
        cfg!(windows) && self.installer.is_some() && was_installed()
    }

    pub fn download(&self, dir: &Path) -> Result<PathBuf> {
        let installer = self.installer.as_ref().context("there is no installer")?;
        let data = download(&installer.url, &installer.sha256)?;
        let path = dir.join(INSTALLER);
        std::fs::write(&path, data)?;
        Ok(path)
    }
}

/// A file from the latest release of another program.
pub fn asset(latest: &str, name: &str) -> Result<Vec<u8>> {
    let release = releases::latest_of(latest)?.context("nothing is released yet")?;
    let asset = release.assets.into_iter().find(|a| a.name == name);
    let asset = asset.with_context(|| format!("{name} is not in the latest release"))?;
    // One that cannot be checked is not run.
    let sha256 = asset.sha256().context("the file has no checksum")?;
    download(&asset.url, &sha256)
}

fn download(url: &str, sha256: &str) -> Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("catbox-player/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30 * 60))
        .build()?;
    let response = client.get(url).send()?.error_for_status()?;
    let mut data = Vec::new();
    response.take(MAX_SIZE).read_to_end(&mut data)?;
    let hash: String = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    ensure!(hash == sha256, "the download arrived damaged");
    Ok(data)
}

/// The installer leaves its uninstaller beside the program.
fn was_installed() -> bool {
    let program = std::env::current_exe().ok();
    program.is_some_and(|p| p.with_file_name("unins000.exe").exists())
}

/// Runs the installer, which starts the player again. Quit right after.
pub fn install(installer: &Path) -> Result<()> {
    std::process::Command::new(installer)
        .args(["/SILENT", "/NORESTART", "/UPDATE"])
        .spawn()?;
    Ok(())
}

/// Opens the page of the latest release in the browser.
pub fn open_page() {
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    // Without a browser there is nothing else to do.
    let _ = std::process::Command::new(program).arg(PAGE).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_count() {
        let release = |tag: &str| {
            let json = format!(
                r#"{{"tag_name":"{tag}","assets":[{{"name":"{INSTALLER}",
                "browser_download_url":"https://x","digest":"sha256:AB"}}]}}"#
            );
            newer(serde_json::from_str(&json).unwrap(), "0.9.1")
        };
        for old in ["v0.9.1", "0.9.0", "v0.8.12", "nightly"] {
            assert_eq!(release(old), None, "{old}");
        }
        let found = release("v0.10.0").unwrap();
        assert_eq!(found.version, "0.10.0");
        assert_eq!(found.installer.unwrap().sha256, "ab");
    }

    #[test]
    fn an_installer_without_a_checksum_is_not_used() {
        let json = r#"{"tag_name":"v1.0.0","assets":[{"name":"catbox-player-setup.exe",
            "browser_download_url":"https://x","digest":null}]}"#;
        let found = newer(serde_json::from_str(json).unwrap(), "0.1.0").unwrap();
        assert!(!found.can_install());
    }
}
