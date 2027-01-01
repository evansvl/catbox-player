use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Network(#[source] reqwest::Error),
    #[error("connection dropped: {0}")]
    Interrupted(#[source] std::io::Error),
    #[error("not found on catbox: {0}")]
    NotFound(String),
    /// Catbox understood the request and refused it.
    #[error("catbox refused the request ({status}): {message}")]
    Rejected { status: u16, message: String },
    #[error("catbox is temporarily unavailable ({0})")]
    Unavailable(u16),
    /// Catbox said that all is well and nothing else. It may have done the work.
    #[error("catbox gave an empty answer")]
    NoAnswer,
    /// It gave an address with nothing, or not all, behind it.
    #[error("catbox did not keep the file")]
    NotKept,
    #[error("unexpected answer from catbox: {0}")]
    UnexpectedResponse(String),
    #[error("{0}")]
    Invalid(String),
    #[error("cannot decrypt: wrong userhash or damaged data")]
    Decrypt,
    #[error("the library was written by a newer version of the app; please update")]
    NewerFormat,
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: cannot read audio tags: {message}")]
    Tags { path: PathBuf, message: String },
    #[error("downloaded file {0} does not match its checksum")]
    Checksum(String),
    /// Nobody waits for it any more.
    #[error("stopped")]
    Stopped,
    #[error("no free proxy works right now, try again later")]
    NoProxy,
    #[error("lyrics search: {0}")]
    Lyrics(String),
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("data format error: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Error::Network(error.without_url())
    }
}

impl Error {
    pub(crate) fn file(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::File {
            path: path.into(),
            source,
        }
    }

    /// Whether the same request may well work a little later.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Error::Network(_)
                | Error::Interrupted(_)
                | Error::Unavailable(_)
                | Error::NoAnswer
                | Error::NotKept
        )
    }
}
