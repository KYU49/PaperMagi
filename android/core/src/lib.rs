//! Android版の画面（Kotlin）から `papermagi-core` を使うための窓口。
//!
//! 画面からの操作は、Web版と同じ `papermagi_app::ops` を通す。引数も結果もJSON。

use papermagi_app::{
    App, EngineReader,
    drive::{self, NativeDrive},
    pdf_store::DiskStore,
    secrets,
};
use papermagi_core::{
    Error,
    cache::Cache,
    drive::DriveSettings,
    library::Library,
    metadata::ReqwestClient,
    paths,
    repository::Repository,
    storage::{
        StorageBackend,
        drive::{DriveBackend, default_folder, find_libraries},
        local_fs::LocalFsBackend,
    },
    sync::FolderSyncCoordinator,
};
use papermagi_pdf::PdfEngine;
use serde_json::json;
use std::{path::Path, sync::Arc};
use tokio::sync::oneshot;
use uuid::Uuid;

uniffi::setup_scaffolding!("papermagi");

/// 端末に残しておくPDFの合計（バイト）。
const PDF_CACHE: u64 = 1024 * 1024 * 1024;

/// 説明は、画面にそのまま出せる文。
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum Failure {
    Failed(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Failed(text) = self;
        f.write_str(text)
    }
}

impl std::error::Error for Failure {}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Failed(e.to_string())
    }
}

type Result<T> = std::result::Result<T, Failure>;

fn uuid(s: &str) -> Result<Uuid> {
    Uuid::parse_str(s).map_err(|e| Error::Invalid(e.to_string()).into())
}

/// Kotlin側で用意する、端末の保管庫（Keystore）。
#[uniffi::export(with_foreign)]
pub trait Vault: Send + Sync {
    fn get(&self, name: String) -> Option<String>;
    /// `None` は消す。
    fn set(&self, name: String, value: Option<String>);
}

struct Kept(Arc<dyn Vault>);

impl secrets::Vault for Kept {
    fn get(&self, name: &str) -> papermagi_core::Result<Option<String>> {
        Ok(self.0.get(name.into()))
    }

    fn set(&self, name: &str, value: Option<&str>) -> papermagi_core::Result<()> {
        self.0.set(name.into(), value.map(Into::into));
        Ok(())
    }
}

/// ログインの画面を開く。
#[uniffi::export(with_foreign)]
pub trait Browser: Send + Sync {
    fn open(&self, url: String);
}

/// 描画したページ。1画素は赤・緑・青・不透明度の順の4バイト。
#[derive(uniffi::Record)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(uniffi::Record)]
pub struct Folder {
    pub id: String,
    pub name: String,
}

/// 起動したときに1回だけ呼ぶ。
#[uniffi::export]
pub fn prepare(vault: Arc<dyn Vault>) {
    secrets::use_vault(Kept(vault));
}

/// 環境変数を設定する。ほかの関数より先に呼ぶ。
///
/// Kotlinの `Os.setenv` は使えない。arm64のライブラリを変換して動かす端末（x86のChromebookや
/// 仮想の端末）では、Rustの部分が別のlibcを使うので、届かない。
#[uniffi::export]
pub fn set_environment(name: &str, value: &str) {
    // SAFETY: アプリの起動の最初に、ほかのスレッドがRustの部分を使い始める前に呼ぶ
    unsafe { std::env::set_var(name, value) };
}

/// 表示する言語（`ja` など）。エラーの説明に使う。
#[uniffi::export]
pub fn set_language(locale: &str) {
    papermagi_core::set_locale(locale);
}

/// 開いているライブラリ。
#[derive(uniffi::Object)]
pub struct Core {
    app: App,
    reader: Arc<EngineReader>,
    drive: Option<Arc<NativeDrive>>,
}

impl Core {
    async fn start(
        storage: Arc<dyn StorageBackend>,
        drive: Option<Arc<NativeDrive>>,
        data: &Path,
    ) -> Result<Arc<Self>> {
        let info = Repository::new(storage.clone()).open_library().await?;
        let cache = Cache::open(&paths::cache_path(data, info.library_id))?;
        let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
        let device = paths::device_id(data)?;
        // 同期フォルダは、開いた後の最初の `sync` で調べる
        let mut library = Library::attach(storage, sync, cache, device);
        let engine = PdfEngine::start().ok();
        if let Some(engine) = &engine {
            library = library.with_text_extractor(Arc::new(engine.clone()));
        }
        let reader = Arc::new(EngineReader::new(engine));
        let http = Arc::new(ReqwestClient::new(None)?);
        Ok(Arc::new(Self {
            app: App::new(library, http, reader.clone()),
            reader,
            drive,
        }))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Core {
    /// 端末の中のフォルダを開く。`data` は、検索用のデータなどを置く場所。
    #[uniffi::constructor]
    pub async fn open_folder(path: String, data: String) -> Result<Arc<Self>> {
        let storage = Arc::new(LocalFsBackend::new(&path)?);
        Self::start(storage, None, Path::new(&data)).await
    }

    /// Google Driveのフォルダを開く。
    #[uniffi::constructor]
    pub async fn open_drive(client_id: String, root: String, data: String) -> Result<Arc<Self>> {
        let client = NativeDrive::new(&client_id)?;
        let data = Path::new(&data);
        let store = DiskStore::new(data.join("pdf"), PDF_CACHE);
        let storage = DriveBackend::new(client.clone(), root).with_store(store);
        Self::start(Arc::new(storage), Some(client), data).await
    }

    /// 途中の同期をやめる。閉じる前に呼ぶ。
    pub fn stop(&self) {
        self.app.stop();
    }

    /// 画面からの操作。形は `papermagi_app::ops::Op` を参照。
    pub async fn run(&self, op: String) -> Result<String> {
        Ok(self.app.run(&op).await?)
    }

    /// PDFか文献ファイルを1つ取り込む。
    pub async fn import_file(&self, name: String, data: Vec<u8>) -> Result<String> {
        Ok(self.app.import(&name, data).await?)
    }

    /// 論文にファイルを追加する。同じものがすでにあれば `false`。
    pub async fn add_file(&self, paper: String, name: String, data: Vec<u8>) -> Result<bool> {
        Ok(self.app.add_file(uuid(&paper)?, &name, data).await?)
    }

    /// PDF以外のファイルの中身。
    pub async fn attachment(&self, paper: String, file: String) -> Result<Vec<u8>> {
        Ok(self.app.attachment(uuid(&paper)?, uuid(&file)?).await?)
    }

    pub async fn add_style(&self, csl: Vec<u8>) -> Result<String> {
        Ok(self.app.add_style(&csl).await?)
    }

    /// `handle` は、`open_pdf` の結果にある番号。
    pub async fn render(&self, handle: u32, page: u32, width: u32) -> Result<Image> {
        let b = self.reader.render(handle, page as usize, width).await?;
        let mut rgba = b.bgra;
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Ok(Image {
            width: b.width,
            height: b.height,
            rgba,
        })
    }

    /// 目次。形は `web/app/src/api.ts` の `OutlineItem`。
    pub fn outline(&self, handle: u32) -> Result<String> {
        let items = self.reader.outline(handle)?;
        let items = items
            .iter()
            .map(|i| json!({ "title": i.title, "page": i.page, "y": i.y, "depth": i.depth }));
        Ok(items.collect::<serde_json::Value>().to_string())
    }

    /// Google Driveに、ログインし直さないと使えない。
    pub fn signed_out(&self) -> bool {
        self.drive.as_ref().is_some_and(|d| d.signed_out())
    }

    pub fn signed_in(&self) {
        if let Some(d) = &self.drive {
            d.signed_in();
        }
    }
}

// ---- Google Drive ----

/// 前後の空白を除いたクライアントID。
#[uniffi::export]
pub fn check_client_id(text: &str) -> Result<String> {
    Ok(papermagi_core::drive::check_client_id(text)?)
}

/// 書き出した設定にあるクライアントID。Android版は、デスクトップ版と同じものを使う。
#[uniffi::export]
pub fn import_drive_settings(data: Vec<u8>) -> Result<String> {
    let id = DriveSettings::import(&data)?.desktop_client_id;
    if id.is_empty() {
        return Err(DriveSettings::missing().into());
    }
    Ok(id)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn drive_has_secret(client_id: String) -> bool {
    drive::has_secret(&client_id).await
}

/// ブラウザでログインし、終わるまで待つ。`secret` がなければ、保存してあるものを使う。
#[uniffi::export(async_runtime = "tokio")]
pub async fn drive_log_in(
    client_id: String,
    secret: Option<String>,
    browser: Arc<dyn Browser>,
) -> Result<()> {
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        if let Ok(url) = rx.await {
            browser.open(url);
        }
    });
    Ok(drive::log_in(client_id, secret, tx).await?)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn drive_log_out(client_id: String) -> Result<()> {
    Ok(drive::log_out(&client_id).await?)
}

/// ライブラリのあるフォルダ。`create` なら、`PaperLibrary` を探すか作る。
#[uniffi::export(async_runtime = "tokio")]
pub async fn drive_folders(client_id: String, create: bool) -> Result<Vec<Folder>> {
    let client = NativeDrive::new(&client_id)?;
    let list = if create {
        vec![default_folder(client).await?]
    } else {
        find_libraries(client).await?
    };
    let folder = |f: papermagi_core::storage::drive::DriveFolder| Folder {
        id: f.id,
        name: f.name,
    };
    Ok(list.into_iter().map(folder).collect())
}
