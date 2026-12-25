//! ブラウザからGoogle Drive APIを使う [`DriveClient`]。
//!
//! 通信とトークンの取り直しは `web/app/src/worker/drive.ts` にある。

use crate::{fs::message, js_error};
use async_trait::async_trait;
use js_sys::{Array, Uint8Array};
use papermagi_core::{
    Error, Result,
    drive::{self, DriveSettings, Login, Tokens, oauth_error},
    storage::drive::{DriveClient, Request, Response, default_folder, find_libraries},
};
use serde_json::json;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// `drive.ts` の `Drive`。
    pub type Drive;

    /// 失敗したら、エラーの種類（`invalid_grant` など）を文字列で投げる。
    #[wasm_bindgen(method, catch)]
    async fn token(this: &Drive, renew: bool) -> std::result::Result<JsValue, JsValue>;
    /// `[状態コード, Location, 本文]`。
    #[wasm_bindgen(method, catch)]
    async fn send(
        this: &Drive,
        token: &str,
        method: &str,
        url: &str,
        content_type: Option<String>,
        body: Option<Uint8Array>,
    ) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn sleep(this: &Drive, millis: f64) -> std::result::Result<JsValue, JsValue>;
}

pub struct FetchDrive(pub Drive);

#[async_trait(?Send)]
impl DriveClient for FetchDrive {
    async fn token(&self, renew: bool) -> Result<String> {
        let token = self.0.token(renew).await;
        let token = token.map_err(|e| oauth_error(&message(&e), ""))?;
        Ok(token.as_string().unwrap_or_default())
    }

    async fn send(&self, token: &str, r: &Request) -> Result<Response> {
        let body = r.body.as_deref().map(Uint8Array::from);
        let sent = self
            .0
            .send(token, r.method, &r.url, r.content_type.clone(), body);
        let values = Array::from(&sent.await.map_err(|e| Error::Http(message(&e)))?);
        Ok(Response {
            status: values.get(0).as_f64().unwrap_or_default() as u16,
            location: values.get(1).as_string(),
            body: Uint8Array::new(&values.get(2)).to_vec(),
        })
    }

    async fn sleep(&self, millis: u64) {
        let _ = self.0.sleep(millis as f64).await;
    }
}

/// Driveにあるライブラリのフォルダ。結果はJSON。`create` なら、`PaperLibrary` を探すか作る。
#[wasm_bindgen]
pub async fn drive_folders(drive: Drive, create: bool) -> std::result::Result<String, JsValue> {
    let client = Arc::new(FetchDrive(drive));
    let list = if create {
        vec![default_folder(client).await.map_err(js_error)?]
    } else {
        find_libraries(client).await.map_err(js_error)?
    };
    serde_json::to_string(&list).map_err(js_error)
}

#[wasm_bindgen]
pub fn check_client_id(text: &str) -> std::result::Result<String, JsValue> {
    drive::check_client_id(text).map_err(js_error)
}

/// 書き出した設定を読む。結果はJSON。
#[wasm_bindgen]
pub fn import_drive_settings(data: &[u8]) -> std::result::Result<String, JsValue> {
    let settings = DriveSettings::import(data).map_err(js_error)?;
    if settings.client_id.is_empty() {
        return Err(js_error(DriveSettings::missing()));
    }
    serde_json::to_string(&settings).map_err(js_error)
}

/// 進めているログイン。合言葉（PKCEと `state`）は、ここから出さない。
#[wasm_bindgen]
pub struct WebLogin(Login);

#[wasm_bindgen]
impl WebLogin {
    /// `redirect` は、Googleの画面から戻ってくるアドレス。
    #[wasm_bindgen(constructor)]
    pub fn new(client_id: &str, redirect: &str) -> Self {
        Self(Login::new(client_id, redirect))
    }

    pub fn url(&self) -> String {
        self.0.url.clone()
    }

    /// 戻ってきたアドレスの `?` より後ろから、トークンをもらうために送る内容を作る。
    pub fn exchange(&self, query: &str, secret: &str) -> std::result::Result<String, JsValue> {
        let code = self.0.code(query);
        let code = code.unwrap_or_else(|| Err(oauth_error("state", "")));
        Ok(self.0.exchange(&code.map_err(js_error)?, secret))
    }
}

/// アクセストークンを取り直すために送る内容。
#[wasm_bindgen]
pub fn refresh_form(client_id: &str, secret: &str, refresh_token: &str) -> String {
    drive::refresh(client_id, secret, refresh_token)
}

/// ログインした直後のトークンの応答を確かめる。結果はJSON。
#[wasm_bindgen]
pub fn read_tokens(body: &[u8]) -> std::result::Result<String, JsValue> {
    let t = Tokens::parse(body).map_err(js_error)?;
    Ok(json!({
        "token": t.access_token,
        "seconds": t.expires_in,
        "refresh": t.refresh_token,
    })
    .to_string())
}

/// ログインのエラーの説明。
#[wasm_bindgen]
pub fn describe_login_error(code: &str) -> String {
    oauth_error(code, "").to_string()
}
