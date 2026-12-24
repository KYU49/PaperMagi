//! 端末ローカルの（同期しない）データの置き場所。
//!
//! 同期フォルダではないので `std::fs` を使ってよい。

use crate::{Error, Result};
use rust_i18n::t;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// OSごとのアプリ用データフォルダ。
pub fn default_data_dir() -> Result<PathBuf> {
    dirs::data_local_dir()
        .map(|d| d.join("PaperMagi"))
        .ok_or_else(|| Error::Invalid(t!("error.no_data_dir").into_owned()))
}

/// 同期フォルダごとに分けたキャッシュDBの場所。
pub fn cache_path(data_dir: &Path, library_id: Uuid) -> PathBuf {
    data_dir.join(library_id.to_string()).join("cache.sqlite")
}

/// 論文についてのAIとの会話の保存先。
pub fn chat_path(data_dir: &Path, library_id: Uuid, paper_id: Uuid) -> PathBuf {
    let dir = data_dir.join(library_id.to_string()).join("chats");
    dir.join(format!("{paper_id}.json"))
}

/// この端末のID。初回に作って保存する。
pub fn device_id(data_dir: &Path) -> Result<Uuid> {
    let file = data_dir.join("device-id");
    let err = |e: std::io::Error| Error::Io {
        path: file.display().to_string(),
        message: e.to_string(),
    };
    if let Ok(s) = std::fs::read_to_string(&file)
        && let Ok(id) = Uuid::parse_str(s.trim())
    {
        return Ok(id);
    }
    let id = Uuid::new_v4();
    std::fs::create_dir_all(data_dir).map_err(err)?;
    std::fs::write(&file, id.to_string()).map_err(err)?;
    Ok(id)
}
