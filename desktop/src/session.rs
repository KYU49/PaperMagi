//! 開いている同期フォルダと、裏で処理を動かす仕組み。

use crate::config::{self, DriveLibrary};
use papermagi_app::drive::NativeDrive;
use papermagi_core::{
    cache::Cache,
    library::Library,
    metadata::ReqwestClient,
    model::{Attachment, PaperFile},
    paths,
    repository::Repository,
    storage::{
        RelPath, StorageBackend,
        drive::DriveBackend,
        local_fs::{self, LocalFsBackend},
    },
    sync::FolderSyncCoordinator,
};
use papermagi_pdf::PdfEngine;
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{runtime::Handle, sync::mpsc, task::JoinHandle};
use uuid::Uuid;

pub struct Session {
    /// 同期フォルダの場所。Google Driveなら `None`。
    folder: Option<PathBuf>,
    pub drive: Option<Arc<NativeDrive>>,
    /// 同期フォルダのID。
    pub id: Uuid,
    pub library: Library,
    /// pdfiumがなくても、一覧や書誌の整理はできるようにする。
    pub pdf: Option<PdfEngine>,
    pub http: Option<ReqwestClient>,
    runtime: Handle,
    watcher: Option<local_fs::Watcher>,
}

impl Session {
    pub async fn open(
        folder: &Path,
        pdf: Option<PdfEngine>,
        runtime: Handle,
    ) -> papermagi_core::Result<Self> {
        let storage = Arc::new(LocalFsBackend::new(folder)?);
        let mut session = Self::start(storage, pdf, runtime).await?;
        session.folder = Some(std::path::absolute(folder).unwrap_or_else(|_| folder.into()));
        Ok(session)
    }

    pub async fn open_drive(
        library: &DriveLibrary,
        client: Arc<NativeDrive>,
        pdf: Option<PdfEngine>,
        runtime: Handle,
    ) -> papermagi_core::Result<Self> {
        let storage = DriveBackend::new(client.clone(), library.folder.id.clone());
        let mut session = Self::start(Arc::new(storage), pdf, runtime).await?;
        session.drive = Some(client);
        Ok(session)
    }

    async fn start(
        storage: Arc<dyn StorageBackend>,
        pdf: Option<PdfEngine>,
        runtime: Handle,
    ) -> papermagi_core::Result<Self> {
        let info = Repository::new(storage.clone()).open_library().await?;
        let data = config::data_dir();
        let cache = Cache::open(&paths::cache_path(&data, info.library_id))?;
        let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
        // 同期フォルダは、開いた後に裏で調べる
        let mut library = Library::attach(storage, sync, cache, paths::device_id(&data)?);
        if let Some(engine) = &pdf {
            library = library.with_text_extractor(Arc::new(engine.clone()));
        }
        Ok(Self {
            folder: None,
            drive: None,
            id: info.library_id,
            library,
            pdf,
            http: ReqwestClient::new(None).ok(),
            runtime,
            watcher: None,
        })
    }

    /// 同期フォルダの変更の知らせ。フォルダを閉じると終わる。Google Driveにはない。
    pub fn watch(&mut self) -> Option<mpsc::UnboundedReceiver<Option<RelPath>>> {
        let (tx, rx) = mpsc::unbounded_channel();
        let changed = move |path| {
            let _ = tx.send(path);
        };
        self.watcher = local_fs::watch(self.folder.as_ref()?, changed);
        self.watcher.is_some().then_some(rx)
    }

    /// PDFの場所。他のアプリに渡すためのもので、読み書きには `library` を使う。
    pub async fn pdf_path(&self, file: &PaperFile) -> papermagi_core::Result<PathBuf> {
        let path = self.library.locate_pdf(file).await?;
        let path = path.ok_or_else(|| papermagi_core::Error::NotFound(file.path.clone()))?;
        let missing = || papermagi_core::Error::NotFound(file.path.clone());
        let mut out = self.folder.clone().ok_or_else(missing)?;
        out.extend(path.as_str().split('/'));
        Ok(out)
    }

    /// PDF以外のファイルを、他のアプリで開くための場所。
    ///
    /// Google Driveのファイルは、この端末に写したもの。変更しても戻らないので、読み取り専用にする。
    pub async fn attachment_path(&self, file: &Attachment) -> papermagi_core::Result<PathBuf> {
        if let Some(folder) = &self.folder {
            let path = self.library.locate_attachment(file).await?;
            let mut out = folder.clone();
            out.extend(path.as_str().split('/'));
            return Ok(out);
        }
        let data = self.library.read_attachment(file).await?;
        let name = file.path.rsplit('/').next().unwrap_or_default();
        let folder = config::data_dir().join("opened").join(file.id.to_string());
        let path = folder.join(name);
        if std::fs::read(&path).is_ok_and(|old| old == data) {
            return Ok(path);
        }
        write_read_only(&path, &data).map_err(|e| papermagi_core::Error::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        Ok(path)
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

fn write_read_only(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        // 前に写したものは読み取り専用なので、上書きできない
        if folder.exists() {
            std::fs::remove_dir_all(folder)?;
        }
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, data)?;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions)
}
