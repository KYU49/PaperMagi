//! この端末だけの設定（同期しない）。

use papermagi_core::paths;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_HISTORY: usize = 30;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 最後に開いた同期フォルダ。
    pub library: Option<PathBuf>,
    /// 表示する言語（`ja` など）。`None` はOSに合わせる。
    pub language: Option<String>,
    /// 引用の書式。
    pub citation_style: Option<String>,
    /// PDFを見開きで表示する。
    pub spread: bool,
    /// PDF内検索の履歴。新しい順。
    pub search_history: Vec<String>,
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("PAPERMAGI_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| paths::default_data_dir().ok())
        .unwrap_or_else(|| PathBuf::from(".papermagi"))
}

impl Config {
    pub fn load() -> Self {
        std::fs::read(data_dir().join("desktop.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// 保存できなくても、使い続けるのに支障はない。
    pub fn save(&self) {
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(dir.join("desktop.json"), b);
        }
    }

    pub fn remember_search(&mut self, query: &str) {
        self.search_history.retain(|q| q != query);
        self.search_history.insert(0, query.to_owned());
        self.search_history.truncate(MAX_HISTORY);
        self.save();
    }
}
