//! PaperMagi のコアロジック。UIに依存しない。
//!
//! 層の関係（上から下へだけ依存する）:
//!
//! ```text
//! library     : UIから呼ぶ操作の窓口
//!   ├ cache   : 端末ローカルのSQLite。壊れても作り直せる
//!   ├ sync    : 変更検知と競合の統合（SyncCoordinator）
//!   └ repository : 同期フォルダ内のJSONの読み書き
//!        └ storage : ファイルI/O（StorageBackend）
//! ```
//!
//! `std::fs` を使ってよいのは `storage::local_fs` と、同期対象外の端末ローカル領域を
//! 扱う `paths` と `download`、ほかのソフトのデータを読む `mendeley` だけ。理由は `storage` モジュールの説明を参照。

pub mod agents_md;
pub mod annotations;
pub mod chat;
pub mod citation;
pub mod cited;
#[cfg(feature = "native")]
pub mod download;
pub mod drive;
pub mod error;
pub mod filename;
pub mod form;
pub mod identifiers;
#[cfg(feature = "native")]
pub mod mendeley;
pub mod metadata;
pub mod model;
#[cfg(feature = "native")]
pub mod net;
pub mod pdf;
pub mod references;
pub mod repository;
pub mod storage;
pub mod sync;
pub mod text_index;
pub mod translate;

#[cfg(feature = "library")]
pub mod cache;
#[cfg(feature = "library")]
pub mod library;
#[cfg(feature = "native")]
pub mod paths;

pub use error::{Error, Result};

// 文言は、どのクレートも同じ `locales/` を使う。
rust_i18n::i18n!("../locales", fallback = "en");

/// 表示する言語を選ぶ（`ja` など、`locales/` のファイル名）。`papermagi-pdf` と画面にも効く。
pub fn set_locale(locale: &str) {
    rust_i18n::set_locale(locale);
}

/// 使える言語。`locales/` にファイルを足すと増える。
pub fn locales() -> Vec<String> {
    let mut out: Vec<String> = rust_i18n::available_locales!()
        .into_iter()
        .map(|l| l.to_string())
        .collect();
    out.sort();
    out
}
