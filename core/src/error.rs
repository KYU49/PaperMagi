use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ファイルが見つかりません: {0}")]
    NotFound(String),
    #[error("同期フォルダ内のパスとして使えません: {0}")]
    InvalidPath(String),
    #[error("入出力エラー ({path}): {message}")]
    Io { path: String, message: String },
    #[error("JSONを読めません ({path}): {message}")]
    Json { path: String, message: String },
    #[error("{path} は新しい版のPaperMagiで作られています (形式 {found}、対応は {supported} まで)")]
    UnsupportedSchema {
        path: String,
        found: u32,
        supported: u32,
    },
    #[error("PDFを処理できません: {0}")]
    Pdf(String),
    #[error("通信エラー: {0}")]
    Http(String),
    #[error("書誌情報が見つかりません: {0}")]
    MetadataNotFound(String),
    #[error("書誌情報を解釈できません: {0}")]
    MetadataParse(String),
    #[error("キャッシュDBのエラー: {0}")]
    Cache(String),
    #[error("{0}")]
    Invalid(String),
}

#[cfg(feature = "native")]
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Cache(e.to_string())
    }
}
