//! Web版で、画面（`web/app`、TypeScript）から `papermagi-core` を使うための窓口。
//!
//! Web Workerの中で動かす。ファイルの読み書き、通信、pdfiumはブラウザのAPIなので、
//! TypeScript側の部品を受け取り、coreのTraitにつなぐ（[`fs`]、[`http`]、[`pdf`]）。
//! 画面からの操作は、すべて `papermagi_app::ops` を通す。
#![cfg(target_arch = "wasm32")]
// coreの `Arc` は、スレッドを使うデスクトップ版と型をそろえるため
#![allow(clippy::arc_with_non_send_sync)]

mod drive;
mod fs;
mod http;
mod pdf;

use drive::{Drive, FetchDrive};
use fs::{Folder, WasmFsBackend};
use http::{FetchClient, Http};
use papermagi_core::{
    cache::Cache,
    library::Library,
    repository::Repository,
    storage::{StorageBackend, drive::DriveBackend},
    sync::FolderSyncCoordinator,
};
use pdf::{Extractor, Pdfium, Reader};
use sqlite_wasm_vfs::sahpool::{OpfsSAHPoolCfg, install};
use std::sync::Arc;
use uuid::Uuid;
use wasm_bindgen::prelude::*;

// 文言は、どのクレートも同じ `locales/` を使う。
rust_i18n::i18n!("../locales", fallback = "en");

/// 始めに1回だけ呼ぶ。wasmではpanicから復帰できないので、`on_panic` でTypeScript側に知らせ、
/// Workerごと作り直してもらう。
#[wasm_bindgen]
pub fn start(on_panic: js_sys::Function) {
    let on_panic = std::panic::AssertUnwindSafe(on_panic);
    // ブラウザのWorkerは1スレッドなので、別のスレッドから呼ばれることはない
    struct Single<T>(T);
    unsafe impl<T> Send for Single<T> {}
    unsafe impl<T> Sync for Single<T> {}
    let hook = Single(on_panic);
    std::panic::set_hook(Box::new(move |info| {
        let hook = &hook;
        let _ = hook.0.call1(&JsValue::NULL, &info.to_string().into());
    }));
}

/// 表示する言語（`ja` など）。エラーの説明に使う。
#[wasm_bindgen]
pub fn set_language(locale: &str) {
    papermagi_core::set_locale(locale);
}

fn js_error(e: impl ToString) -> JsValue {
    e.to_string().into()
}

/// 開いている同期フォルダ。
#[wasm_bindgen]
pub struct App(papermagi_app::App);

/// 検索用のデータベースを、ブラウザの保存領域に開く。
///
/// 別のタブが使っているなどで開けなければ、メモリに作る。同期フォルダから作り直すので、
/// 開くのが遅くなるだけで、使える機能は変わらない。
async fn open_cache(library: Uuid) -> papermagi_core::Result<Cache> {
    let pool = install::<sqlite_wasm_rs::WasmOsCallback>(&OpfsSAHPoolCfg::default(), true).await;
    if let Ok(pool) = pool {
        // フォルダごとに、本体と一時ファイルの分がいる
        let _ = pool.ensure_capacity(12).await;
        if let Ok(cache) = Cache::open_in_browser(&format!("{library}.sqlite")) {
            return Ok(cache);
        }
    }
    Cache::in_memory()
}

#[wasm_bindgen]
impl App {
    /// `device` は、このブラウザに付けた番号（UUID）。
    pub async fn open(
        folder: Folder,
        http: Http,
        pdfium: Pdfium,
        device: String,
    ) -> Result<App, JsValue> {
        Self::start(Arc::new(WasmFsBackend::new(folder)), http, pdfium, device).await
    }

    /// Google Driveのフォルダを開く。`root` はフォルダのID。
    pub async fn open_drive(
        drive: Drive,
        root: String,
        http: Http,
        pdfium: Pdfium,
        device: String,
    ) -> Result<App, JsValue> {
        let storage = DriveBackend::new(Arc::new(FetchDrive(drive)), root);
        Self::start(Arc::new(storage), http, pdfium, device).await
    }

    async fn start(
        storage: Arc<dyn StorageBackend>,
        http: Http,
        pdfium: Pdfium,
        device: String,
    ) -> Result<App, JsValue> {
        let info = Repository::new(storage.clone())
            .open_library()
            .await
            .map_err(js_error)?;
        let cache = open_cache(info.library_id).await.map_err(js_error)?;
        let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
        let device = Uuid::parse_str(&device).map_err(js_error)?;
        // 同期フォルダは、開いた後の最初の `sync` で調べる
        let library = Library::attach(storage, sync, cache, device);
        let library = library.with_text_extractor(Arc::new(Extractor(pdfium.clone())));
        Ok(App(papermagi_app::App::new(
            library,
            Arc::new(FetchClient(http)),
            Arc::new(Reader(pdfium)),
        )))
    }

    /// 途中の同期をやめる。動いている処理が終わってから `free` を呼ぶ。
    pub fn stop(&self) {
        self.0.stop();
    }

    /// 画面からの操作。引数も結果もJSON。形は `papermagi_app::ops::Op` を参照。
    pub async fn run(&self, op: String) -> Result<String, JsValue> {
        self.0.run(&op).await.map_err(js_error)
    }

    /// PDFか文献ファイルを1つ取り込む。結果はJSON。
    pub async fn import(&self, name: String, data: Vec<u8>) -> Result<String, JsValue> {
        self.0.import(&name, data).await.map_err(js_error)
    }

    /// 論文にファイルを追加する。同じものがすでにあれば `false`。
    pub async fn add_file(
        &self,
        paper: String,
        name: String,
        data: Vec<u8>,
    ) -> Result<bool, JsValue> {
        let paper = Uuid::parse_str(&paper).map_err(js_error)?;
        let added = self.0.add_file(paper, &name, data).await;
        added.map_err(js_error)
    }

    /// PDF以外のファイルの中身。
    pub async fn attachment(&self, paper: String, file: String) -> Result<Vec<u8>, JsValue> {
        let id = |s: &str| Uuid::parse_str(s).map_err(js_error);
        let data = self.0.attachment(id(&paper)?, id(&file)?).await;
        data.map_err(js_error)
    }

    /// 引用の書式（`.csl`）を追加する。結果はJSON。
    pub async fn add_style(&self, csl: Vec<u8>) -> Result<String, JsValue> {
        self.0.add_style(&csl).await.map_err(js_error)
    }
}
