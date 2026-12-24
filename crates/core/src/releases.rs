//! New versions, from the releases on GitHub.

use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;

use crate::Result;

const LATEST: &str = "https://api.github.com/repos/evansvl/catbox-player/releases/latest";
pub const PAGE: &str = "https://github.com/evansvl/catbox-player/releases/latest";

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    tag_name: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    digest: Option<String>,
}

/// The latest release of the player, if there is one at all.
pub fn latest() -> Result<Option<Release>> {
    latest_of(LATEST)
}

/// The same for another program, by its address in the API of GitHub.
pub fn latest_of(url: &str) -> Result<Option<Release>> {
    let client = crate::http::builder()
        .user_agent(concat!("catbox-player/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?;
    let response = client.get(url).send()?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let text = response.error_for_status()?.text()?;
    Ok(Some(serde_json::from_str(&text)?))
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches('v')
    }

    pub fn is_newer_than(&self, current: &str) -> bool {
        match (parse(self.version()), parse(current)) {
            (Some(this), Some(current)) => this > current,
            _ => false,
        }
    }
}

impl Asset {
    pub fn sha256(&self) -> Option<String> {
        let digest = self.digest.as_deref()?.strip_prefix("sha256:")?;
        Some(digest.to_lowercase())
    }
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_count() {
        let release = |tag: &str| -> Release {
            serde_json::from_str(&format!(r#"{{"tag_name":"{tag}"}}"#)).unwrap()
        };
        for old in ["v0.9.1", "0.9.0", "v0.8.12", "nightly"] {
            assert!(!release(old).is_newer_than("0.9.1"), "{old}");
        }
        assert!(release("v0.10.0").is_newer_than("0.9.1"));
        assert_eq!(release("v0.10.0").version(), "0.10.0");
    }

    #[test]
    fn a_checksum_is_read() {
        let asset = |digest: &str| -> Asset {
            let json = format!(r#"{{"name":"a","browser_download_url":"b","digest":{digest}}}"#);
            serde_json::from_str(&json).unwrap()
        };
        assert_eq!(asset(r#""sha256:AB""#).sha256().as_deref(), Some("ab"));
        assert_eq!(asset(r#""md5:AB""#).sha256(), None);
        assert_eq!(asset("null").sha256(), None);
    }
}
