//! 同期フォルダに置く、外部AIエージェント向けの説明書。

use std::sync::LazyLock;

/// 全端末で同じ内容になるようにする。端末ごとに違う値（キャッシュの場所など）を埋め込むと、
/// 起動するたびに書き換え合って同期の競合が起きる。
pub static CONTENT: LazyLock<String> =
    LazyLock::new(|| include_str!("agents_template.md").replace("{{SCHEMA}}", SCHEMA.trim()));

#[cfg(feature = "native")]
use crate::cache::SCHEMA;
#[cfg(not(feature = "native"))]
const SCHEMA: &str = "-- cache.sqliteはデスクトップ版にだけあります";
