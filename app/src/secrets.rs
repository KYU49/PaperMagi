//! 端末の保管庫（Windowsの資格情報マネージャー、AndroidのKeystoreなど）。
//! 設定ファイルに書けないものを置く。

use papermagi_core::Result;
use std::sync::OnceLock;

/// 保管庫の応答を待つことがあるので、待ってよいスレッドから呼ぶ。
pub trait Vault: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>>;
    /// `None` は消す。
    fn set(&self, name: &str, value: Option<&str>) -> Result<()>;
}

static VAULT: OnceLock<Box<dyn Vault>> = OnceLock::new();

/// 起動したときに1回だけ呼ぶ。
pub fn use_vault(vault: impl Vault + 'static) {
    let _ = VAULT.set(Box::new(vault));
}

async fn ask<T: Send + 'static>(
    f: impl FnOnce(&dyn Vault) -> Result<T> + Send + 'static,
) -> Result<T> {
    let found = tokio::task::spawn_blocking(move || f(&**VAULT.get().expect("保管庫がない")));
    found
        .await
        .map_err(|e| papermagi_core::Error::Invalid(e.to_string()))?
}

pub async fn get(name: String) -> Result<Option<String>> {
    ask(move |v| v.get(&name)).await
}

/// 保存する。`None` は消す。
pub async fn set(name: String, value: Option<String>) -> Result<()> {
    ask(move |v| v.set(&name, value.as_deref())).await
}
