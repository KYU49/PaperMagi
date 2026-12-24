//! 開いている同期フォルダと、裏で処理を動かす仕組み。

use crate::config;
use papermagi_core::{
    cache::Cache,
    library::Library,
    metadata::ReqwestClient,
    model::PaperFile,
    paths,
    repository::Repository,
    storage::{StorageBackend, local_fs::LocalFsBackend},
    sync::FolderSyncCoordinator,
};
use papermagi_pdf::PdfEngine;
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{runtime::Handle, task::JoinHandle};
use uuid::Uuid;

pub struct Session {
    folder: PathBuf,
    /// 同期フォルダのID。
    pub id: Uuid,
    pub library: Library,
    /// pdfiumがなくても、一覧や書誌の整理はできるようにする。
    pub pdf: Option<PdfEngine>,
    pub http: Option<ReqwestClient>,
    runtime: Handle,
}

impl Session {
    pub async fn open(
        folder: &Path,
        pdf: Option<PdfEngine>,
        runtime: Handle,
    ) -> papermagi_core::Result<Self> {
        let storage: Arc<dyn StorageBackend> = Arc::new(LocalFsBackend::new(folder)?);
        let info = Repository::new(storage.clone()).open_library().await?;
        let data = config::data_dir();
        let cache = Cache::open(&paths::cache_path(&data, info.library_id))?;
        let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
        let (mut library, _) =
            Library::open(storage, sync, cache, paths::device_id(&data)?).await?;
        if let Some(engine) = &pdf {
            library = library.with_text_extractor(Arc::new(engine.clone()));
        }
        Ok(Self {
            folder: std::path::absolute(folder).unwrap_or_else(|_| folder.into()),
            id: info.library_id,
            library,
            pdf,
            http: ReqwestClient::new(None).ok(),
            runtime,
        })
    }

    /// PDFの場所。他のアプリに渡すためのもので、読み書きには `library` を使う。
    pub async fn pdf_path(&self, file: &PaperFile) -> papermagi_core::Result<PathBuf> {
        let path = self.library.locate_pdf(file).await?;
        let path = path.ok_or_else(|| papermagi_core::Error::NotFound(file.path.clone()))?;
        let mut out = self.folder.clone();
        out.extend(path.as_str().split('/'));
        Ok(out)
    }

    /// UIを止めないように、別のスレッドで動かす。
    pub fn spawn<T: Send + 'static>(
        &self,
        f: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        self.runtime.spawn(f)
    }
    /// 終わるまで待つ。画面が止まるので、アプリの終了時だけに使う。
    pub fn block_on(&self, f: impl Future<Output = ()>) {
        self.runtime.block_on(f);
    }
}
