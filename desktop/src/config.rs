//! この端末だけの設定（同期しない）。

use papermagi_core::{chat, paths, storage::drive::DriveFolder};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_HISTORY: usize = 30;

/// 論文についての質問に使うAI。APIキーはここに書かず、OSの保管庫に入れる。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// アプリが起動する `llama-server` を使う。前の版の設定には項目がなく、そのときは接続先を使う。
    #[serde(default)]
    pub local: bool,
    /// `local` のときに使うモデル。`None` は、保存先にあるものを使う。
    #[serde(default)]
    pub local_model: Option<PathBuf>,
    pub url: String,
    /// 空なら、使えるものを自動で選ぶ。
    pub model: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            local: true,
            local_model: None,
            url: chat::DEFAULT_URL.into(),
            model: String::new(),
        }
    }
}

/// 本文の翻訳。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateConfig {
    /// モデルの保存先。質問用のモデルにも使う。
    pub models_dir: Option<PathBuf>,
    /// 使うモデル。`None` は、保存先にあるものを使う。
    pub model: Option<PathBuf>,
    /// `llama-server` の場所。質問用にも使う。`None` は、OSに登録された場所から探す。
    pub program: Option<PathBuf>,
    /// 追加した論文を自動で翻訳する。
    pub auto: bool,
    /// PLaMoの利用条件に同意した。ほかのモデルでは要らない。
    pub license: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    System,
    None,
    Manual,
}

/// 通信に使うプロキシ。パスワードは、OSの保管庫に入れる。
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    pub address: String,
    pub user: String,
    /// プロキシを通さない相手。
    pub bypass: String,
}

/// Google Driveのフォルダ。秘密の値は、OSの保管庫に入れる。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveLibrary {
    pub client_id: String,
    pub folder: DriveFolder,
}

/// Google Driveに接続する手順の途中。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DriveDraft {
    pub step: usize,
    pub client_id: String,
    /// 終わった項目。
    pub done: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 最後に開いた同期フォルダ。
    pub library: Option<PathBuf>,
    /// 最後に開いたGoogle Driveのフォルダ。
    pub drive: Option<DriveLibrary>,
    /// 最後に開いたのがGoogle Driveか。
    pub last_drive: bool,
    pub drive_draft: Option<DriveDraft>,
    /// 表示する言語（`ja` など）。`None` はOSに合わせる。
    pub language: Option<String>,
    /// 引用の書式。
    pub citation_style: Option<String>,
    /// Wordの文書で、連番を `1–3` のようにまとめない。
    pub word_apart: bool,
    /// PDFを見開きで表示する。
    pub spread: bool,
    pub proxy: ProxyConfig,
    pub ai: AiConfig,
    pub translate: TranslateConfig,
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
