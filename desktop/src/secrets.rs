//! OSの保管庫（Windowsの資格情報マネージャーなど）。APIキーなど、設定ファイルに書けないものを置く。
//!
//! 保管庫の応答を待つことがあるので、画面を止めない場所で動かす。

use papermagi_core::{Error, Result};
use rust_i18n::t;

fn entry(name: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("PaperMagi", name)
}

pub async fn get(name: String) -> Result<Option<String>> {
    blocking(move || match entry(&name).and_then(|e| e.get_password()) {
        Ok(value) => Ok(Some(value)),
        // 保管庫のない環境でも、キーの要らないAIなどは使えるようにする
        Err(keyring::Error::NoEntry | keyring::Error::NoDefaultStore) => Ok(None),
        Err(e) => Err(e),
    })
    .await
}

/// 保存する。`None` は消す。
pub async fn set(name: String, value: Option<String>) -> Result<()> {
    blocking(move || {
        let result = entry(&name).and_then(|e| match &value {
            Some(v) => e.set_password(v),
            None => e.delete_credential(),
        });
        match result {
            Err(keyring::Error::NoEntry) if value.is_none() => Ok(()),
            r => r,
        }
    })
    .await
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> keyring::Result<T> + Send + 'static,
) -> Result<T> {
    let result = tokio::task::spawn_blocking(f).await;
    let result = result.map_err(|e| Error::Invalid(e.to_string()))?;
    result.map_err(|e| Error::Invalid(t!("error.key_store", detail = e).into_owned()))
}
