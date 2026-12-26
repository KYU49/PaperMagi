use rust_i18n::t;
use std::fmt;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

/// 表示する文は `locales/` にあり、選んでいる言語で出る。
#[derive(Debug, Error)]
pub enum Error {
    NotFound(String),
    /// 同期フォルダ内のパスとして使えない。
    InvalidPath(String),
    Io {
        path: String,
        message: String,
    },
    Json {
        path: String,
        message: String,
    },
    UnsupportedSchema {
        path: String,
        found: u32,
        supported: u32,
    },
    Pdf(String),
    Http(String),
    MetadataNotFound(String),
    MetadataParse(String),
    Cache(String),
    Invalid(String),
    /// 閉じるために、途中でやめた。
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::NotFound(path) => t!("error.not_found", path = path),
            Self::InvalidPath(path) => t!("error.invalid_path", path = path),
            Self::Io { path, message } => t!("error.io", path = path, detail = message),
            Self::Json { path, message } => t!("error.json", path = path, detail = message),
            Self::UnsupportedSchema {
                path,
                found,
                supported,
            } => t!(
                "error.unsupported_schema",
                path = path,
                found = found,
                supported = supported
            ),
            Self::Pdf(m) => t!("error.pdf", detail = m),
            Self::Http(m) => t!("error.http", detail = m),
            Self::MetadataNotFound(m) => t!("error.metadata_not_found", detail = m),
            Self::MetadataParse(m) => t!("error.metadata_parse", detail = m),
            Self::Cache(m) => t!("error.cache", detail = m),
            Self::Stopped => t!("error.stopped"),
            Self::Invalid(m) => return f.write_str(m),
        };
        f.write_str(&text)
    }
}

#[cfg(feature = "library")]
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Cache(e.to_string())
    }
}
