//! 設定画面で選んだプロキシ。パスワードは、設定ファイルではなくOSの保管庫に入れる。

use crate::{
    config::{ProxyConfig, ProxyMode},
    secrets,
};
use papermagi_core::{Error, Result, net::Proxy};
use rust_i18n::t;

/// 相手とユーザー名ごとに分ける。設定を変えたときに、前のパスワードを別の相手に送らないため。
fn password_name(config: &ProxyConfig) -> String {
    format!("proxy:{}@{}", config.user, config.address)
}

pub async fn has_password(config: ProxyConfig) -> bool {
    matches!(secrets::get(password_name(&config)).await, Ok(Some(_)))
}

pub async fn store_password(config: &ProxyConfig, password: Option<String>) -> Result<()> {
    secrets::set(password_name(config), password).await
}

/// 通信に使える形にする。`typed` は、まだ保存していないパスワード。
pub async fn resolve(config: &ProxyConfig, typed: Option<String>) -> Result<Proxy> {
    match config.mode {
        ProxyMode::System => return Ok(Proxy::System),
        ProxyMode::None => return Ok(Proxy::None),
        ProxyMode::Manual => {}
    }
    let password = match typed {
        _ if config.user.is_empty() => None,
        Some(p) => Some(p),
        None => secrets::get(password_name(config)).await?,
    };
    let password = password.unwrap_or_default();
    let login = Some((&*config.user, &*password)).filter(|(user, _)| !user.is_empty());
    Proxy::manual(&config.address, &config.bypass, login).ok_or_else(|| {
        Error::Invalid(t!("error.proxy_address", address = config.address).into_owned())
    })
}
