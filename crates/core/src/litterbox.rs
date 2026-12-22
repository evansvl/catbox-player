//! Client for <https://litterbox.catbox.moe>, which keeps files for a few days.
//! It has no accounts, so the userhash never goes there.

use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::blocking::multipart::{Form, Part};

use crate::{Endpoints, Error, Result};

/// How long files are kept, the longest there is.
pub const KEPT: Duration = Duration::from_secs(72 * 60 * 60);

/// Uploads a file for everyone who has the address that is returned.
pub fn upload(endpoints: &Endpoints, bytes: Vec<u8>, name: &str) -> Result<String> {
    let http = Client::builder()
        .user_agent(concat!("catbox-player/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .build()?;
    let form = Form::new()
        .text("reqtype", "fileupload")
        .text("time", "72h")
        .part(
            "fileToUpload",
            Part::bytes(bytes).file_name(name.to_owned()),
        );
    let url = format!("{}/resources/internals/api.php", endpoints.litterbox);
    let response = http.post(url).multipart(form).send()?;
    let status = response.status();
    let answer = response.text()?;
    let answer = answer.trim();
    let excerpt = || answer.chars().take(200).collect::<String>();
    if !status.is_success() {
        return Err(Error::Rejected {
            status: status.as_u16(),
            message: excerpt(),
        });
    }
    match answer.strip_prefix(&endpoints.litter) {
        Some(name) if name.len() > 1 && !name.contains(char::is_whitespace) => {
            Ok(answer.to_owned())
        }
        _ => Err(Error::UnexpectedResponse(excerpt())),
    }
}
