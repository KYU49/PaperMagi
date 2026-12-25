//! ブラウザの `fetch` による [`HttpClient`]。

use crate::fs::message;
use async_trait::async_trait;
use js_sys::Array;
use papermagi_core::{Error, Result, metadata::HttpClient};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// `web/app/src/worker/index.ts` の `http`。
    pub type Http;

    /// `[状態コード, 本文]`。
    #[wasm_bindgen(method, catch)]
    async fn get(this: &Http, url: &str) -> std::result::Result<JsValue, JsValue>;

    /// `[状態コード, 本文]`。本文は `Uint8Array`。
    #[wasm_bindgen(method, catch)]
    async fn file(this: &Http, url: &str) -> std::result::Result<JsValue, JsValue>;
}

pub struct FetchClient(pub Http);

#[async_trait(?Send)]
impl HttpClient for FetchClient {
    async fn get(&self, url: &str) -> Result<String> {
        let body = checked(url, self.0.get(url).await)?;
        Ok(body.as_string().unwrap_or_default())
    }

    async fn get_file(&self, url: &str) -> Result<Vec<u8>> {
        let body = checked(url, self.0.file(url).await)?;
        Ok(js_sys::Uint8Array::new(&body).to_vec())
    }
}

fn checked(url: &str, result: std::result::Result<JsValue, JsValue>) -> Result<JsValue> {
    let result = Array::from(&result.map_err(|e| Error::Http(message(&e)))?);
    match result.get(0).as_f64().unwrap_or_default() as u16 {
        200..300 => Ok(result.get(1)),
        404 => Err(Error::MetadataNotFound(url.to_owned())),
        status => Err(Error::Http(format!("HTTP {status}"))),
    }
}
