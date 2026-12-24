//! ブラウザからGoogle Drive APIを使う [`DriveClient`]。
//!
//! 通信とトークンの取り直しは `web/app/src/worker/drive.ts` にある。

use crate::{fs::message, js_error};
use async_trait::async_trait;
use js_sys::{Array, Uint8Array};
use papermagi_core::{
    Error, Result,
    drive::{self, DriveSettings, oauth_error},
    storage::drive::{DriveClient, Request, Response, default_folder, find_libraries},
};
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
pub fn check_worker_url(text: &str) -> std::result::Result<String, JsValue> {
    drive::check_worker_url(text).map_err(js_error)
}

#[wasm_bindgen]
pub fn check_client_id(text: &str) -> std::result::Result<String, JsValue> {
    drive::check_client_id(text).map_err(js_error)
}

/// 書き出した設定を読む。結果はJSON。
#[wasm_bindgen]
pub fn import_drive_settings(data: &[u8]) -> std::result::Result<String, JsValue> {
    let settings = DriveSettings::import(data).map_err(js_error)?;
    if settings.worker_url.is_empty() && settings.client_id.is_empty() {
        return Err(js_error(DriveSettings::missing()));
    }
    serde_json::to_string(&settings).map_err(js_error)
}

/// ログインのエラーの説明。
#[wasm_bindgen]
pub fn describe_login_error(code: &str) -> String {
    oauth_error(code, "").to_string()
}
