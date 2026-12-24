//! ブラウザのFile System Access APIで同期フォルダを読み書きする [`StorageBackend`]。
//!
//! APIの呼び出しは `web/app/src/worker/folder.ts` にある。

use async_trait::async_trait;
use js_sys::{Array, Reflect, Uint8Array};
use papermagi_core::{
    Error, Result,
    storage::{FileMeta, RelPath, StorageBackend},
};
use rust_i18n::t;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// `folder.ts` の `Folder`。ファイルの情報は `[サイズ, 更新日時]` で返す。
    pub type Folder;

    #[wasm_bindgen(method, catch)]
    async fn read(this: &Folder, path: &str) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn write(
        this: &Folder,
        path: &str,
        data: Uint8Array,
    ) -> std::result::Result<JsValue, JsValue>;
    /// `[名前, サイズ, 更新日時]` の並び。
    #[wasm_bindgen(method, catch)]
    async fn files(this: &Folder, dir: &str) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn dirs(this: &Folder, dir: &str) -> std::result::Result<JsValue, JsValue>;
    /// なければ `undefined`。
    #[wasm_bindgen(method, catch)]
    async fn stat(this: &Folder, path: &str) -> std::result::Result<JsValue, JsValue>;
    /// `to` がすでにあれば `false`。
    #[wasm_bindgen(method, catch)]
    async fn rename(this: &Folder, from: &str, to: &str) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn remove(this: &Folder, path: &str) -> std::result::Result<JsValue, JsValue>;
}

pub struct WasmFsBackend {
    folder: Folder,
}

impl WasmFsBackend {
    pub fn new(folder: Folder) -> Self {
        Self { folder }
    }
}

/// 例外の説明。`DOMException` などの `message` を使う。
pub fn message(e: &JsValue) -> String {
    let message = Reflect::get(e, &"message".into()).ok();
    let message = message.and_then(|m| m.as_string());
    message
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

fn io(path: &RelPath, e: JsValue) -> Error {
    let name = Reflect::get(&e, &"name".into()).ok();
    if name.and_then(|n| n.as_string()).as_deref() == Some("NotFoundError") {
        Error::NotFound(path.to_string())
    } else {
        Error::Io {
            path: path.to_string(),
            message: message(&e),
        }
    }
}

/// `values` の `at` 番目からが、サイズと更新日時（ミリ秒）。
fn meta(path: RelPath, values: &Array, at: u32) -> FileMeta {
    let number = |i| values.get(i).as_f64().unwrap_or_default() as u64;
    let (size, modified) = (number(at), number(at + 1));
    FileMeta {
        path,
        size,
        revision: format!("{modified}-{size}"),
    }
}

#[async_trait(?Send)]
impl StorageBackend for WasmFsBackend {
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>> {
        let data = self.folder.read(path.as_str()).await;
        Ok(Uint8Array::new(&data.map_err(|e| io(path, e))?).to_vec())
    }

    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta> {
        // 待つ間にwasmのメモリが伸びると元の場所を参照できなくなるので、写して渡す
        let copy = Uint8Array::from(data);
        let result = self.folder.write(path.as_str(), copy).await;
        let values = Array::from(&result.map_err(|e| io(path, e))?);
        Ok(meta(path.clone(), &values, 0))
    }

    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>> {
        let list = self.folder.files(dir.as_str()).await;
        let list = Array::from(&list.map_err(|e| io(dir, e))?);
        let file = |v: JsValue| {
            let values = Array::from(&v);
            let path = dir.join(&values.get(0).as_string()?).ok()?;
            Some(meta(path, &values, 1))
        };
        Ok(list.iter().filter_map(file).collect())
    }

    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>> {
        let list = self.folder.dirs(dir.as_str()).await;
        let list = Array::from(&list.map_err(|e| io(dir, e))?);
        let path = |v: JsValue| dir.join(&v.as_string()?).ok();
        Ok(list.iter().filter_map(path).collect())
    }

    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>> {
        let found = self.folder.stat(path.as_str()).await;
        let found = found.map_err(|e| io(path, e))?;
        Ok((!found.is_undefined()).then(|| meta(path.clone(), &Array::from(&found), 0)))
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()> {
        let done = self.folder.rename(from.as_str(), to.as_str()).await;
        if done.map_err(|e| io(from, e))?.is_falsy() {
            return Err(Error::Io {
                path: to.to_string(),
                message: t!("error.file_exists").into_owned(),
            });
        }
        Ok(())
    }

    async fn remove(&self, path: &RelPath) -> Result<()> {
        let done = self.folder.remove(path.as_str()).await;
        done.map(drop).map_err(|e| io(path, e))
    }
}
