//! OSの保管庫（Windowsの資格情報マネージャーなど）。APIキーなど、設定ファイルに書けないものを置く。

use papermagi_app::secrets::Vault;
pub use papermagi_app::secrets::{get, set};
use papermagi_core::{Error, Result};
use rust_i18n::t;

fn entry(name: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("PaperMagi", name)
}

pub struct OsVault;

impl Vault for OsVault {
    fn get(&self, name: &str) -> Result<Option<String>> {
        match entry(name).and_then(|e| e.get_password()) {
            Ok(value) => Ok(Some(value)),
            // 保管庫のない環境でも、キーの要らないAIなどは使えるようにする
            Err(keyring::Error::NoEntry | keyring::Error::NoDefaultStore) => Ok(None),
            Err(e) => Err(failed(e)),
        }
    }

    fn set(&self, name: &str, value: Option<&str>) -> Result<()> {
        let result = entry(name).and_then(|e| match value {
            Some(v) => e.set_password(v),
            None => e.delete_credential(),
        });
        match result {
            Err(keyring::Error::NoEntry) if value.is_none() => Ok(()),
            r => r.map_err(failed),
        }
    }
}

fn failed(e: keyring::Error) -> Error {
    Error::Invalid(t!("error.key_store", detail = e).into_owned())
}
