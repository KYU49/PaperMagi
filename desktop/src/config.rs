//! この端末だけの設定（同期しない）。

use crate::assets::HIGHLIGHTS;
use papermagi_core::{
    cache::{LabelSort, Scope},
    chat, paths,
    storage::drive::DriveFolder,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::HashSet, path::PathBuf};
use uuid::Uuid;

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
    /// 質問用のモデルの保存先。
    pub models_dir: Option<PathBuf>,
    pub url: String,
    /// 空なら、使えるものを自動で選ぶ。
    pub model: String,
    /// AIが付けるハイライトの色。
    pub color: String,
}

impl AiConfig {
    /// `color` を、選べる色の1つにする。
    pub fn highlight(&self) -> &'static str {
        let known = HIGHLIGHTS.iter().find(|c| **c == self.color);
        known.copied().unwrap_or(HIGHLIGHTS[1])
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            local: true,
            local_model: None,
            models_dir: None,
            url: chat::DEFAULT_URL.into(),
            model: String::new(),
            // 自分で付けるときの最初の色（黄）と見分けられるようにする
            color: HIGHLIGHTS[1].into(),
        }
    }
}

/// 本文の翻訳。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateConfig {
    /// 翻訳用のモデルの保存先。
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

/// 画面の配色。
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// 論文リストの列（著者、年、雑誌名、追加日、最終閲覧）の幅。題名は、残りの幅を使う。
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Columns(pub [f32; 5]);

impl Default for Columns {
    fn default() -> Self {
        Self([180., 54., 140., 74., 74.])
    }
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

/// 終わるときに開いていたもの。次に開いたときに戻す。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct LastView {
    /// 同期フォルダのID。
    pub library: Uuid,
    pub scope: Scope,
    /// 開いていた論文と、表示していたPDF。
    pub tabs: Vec<(Uuid, Option<Uuid>)>,
    pub active: Option<usize>,
}

/// 読めない形なら、ほかの設定まで失わないように、なかったことにする。
fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Option<LastView>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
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
    #[serde(deserialize_with = "lenient")]
    pub last_view: Option<LastView>,
    pub drive_draft: Option<DriveDraft>,
    /// 表示する言語（`ja` など）。`None` はOSに合わせる。
    pub language: Option<String>,
    pub appearance: Appearance,
    pub columns: Columns,
    /// 左右の欄の幅。
    pub sidebar_width: Option<f32>,
    pub detail_width: Option<f32>,
    /// 左の欄の「すべて」の下、「マーク」「ラベル」を畳んでいるか。
    pub scopes_closed: bool,
    pub marks_closed: bool,
    pub labels_closed: bool,
    pub label_sort: LabelSort,
    /// 左の欄で畳んでいるラベル。
    pub collapsed: HashSet<Uuid>,
    /// 論文リストの題名を、訳文で表示する。
    pub titles_translated: bool,
    /// 訳文のある抄録も、原文で表示する。
    pub abstract_original: bool,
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
            .and_then(|b| Self::parse(&b))
            .unwrap_or_default()
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let raw: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        // 前の版では、質問用と翻訳用のモデルを同じ保存先に置いていた
        let shared = raw["ai"].get("models_dir").is_none();
        let mut config: Self = serde_json::from_value(raw).ok()?;
        if shared {
            config.ai.models_dir = config.translate.models_dir.clone();
        }
        Some(config)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_folders_are_separate() {
        // 前の版の設定では、翻訳用の保存先を引き継ぐ
        let old = br#"{"ai":{"local":true},"translate":{"models_dir":"a"}}"#;
        let mut config = Config::parse(old).unwrap();
        assert_eq!(config.ai.models_dir, Some("a".into()));

        // その後は、片方を変えてももう片方は変わらない
        config.ai.models_dir = Some("b".into());
        let config = Config::parse(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(config.translate.models_dir, Some("a".into()));
        assert_eq!(config.ai.models_dir, Some("b".into()));

        let mut new = Config::default();
        new.translate.models_dir = Some("a".into());
        let new = Config::parse(&serde_json::to_vec(&new).unwrap()).unwrap();
        assert_eq!(new.ai.models_dir, None);
    }
}
