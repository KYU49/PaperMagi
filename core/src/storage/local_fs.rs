//! ローカルの同期フォルダ（Google Drive / OneDrive / Dropbox等の管理下）を直接読み書きする実装。
//!
//! ⚠️ 現在デスクトップ版の実装はこれだけだが、**[`StorageBackend`] を省いてこの型を直接使う形に
//! 書き換えないこと。** 将来のWeb版とAndroid版（クラウドAPI / SAF / LRUキャッシュ）で差し替える
//! ために分離している。同期フォルダに対して `std::fs` を使ってよいのは、このファイルだけ。

use super::{FileMeta, RelPath, StorageBackend};
use crate::{Error, Result};
use async_trait::async_trait;
use rust_i18n::t;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// 中身はブロッキングI/O。UIからはバックグラウンドのexecutorで呼ぶこと。
pub struct LocalFsBackend {
    root: PathBuf,
}

impl LocalFsBackend {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if !root.is_dir() {
            return Err(Error::NotFound(root.display().to_string()));
        }
        Ok(Self { root })
    }

    fn abs(&self, path: &RelPath) -> PathBuf {
        let mut p = self.root.clone();
        p.extend(path.as_str().split('/').filter(|s| !s.is_empty()));
        p
    }

    fn meta(path: RelPath, m: &fs::Metadata) -> FileMeta {
        let ns = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        FileMeta {
            path,
            size: m.len(),
            revision: format!("{ns}-{}", m.len()),
        }
    }

    fn entries(&self, dir: &RelPath) -> Result<Vec<(String, fs::Metadata)>> {
        let read = match fs::read_dir(self.abs(dir)) {
            Ok(r) => r,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(io(dir, e)),
        };
        let mut out = vec![];
        for entry in read {
            let entry = entry.map_err(|e| io(dir, e))?;
            // 同期クライアントやOSの一時ファイル、UTF-8でない名前は対象外
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            match entry.metadata() {
                Ok(m) => out.push((name, m)),
                // 一覧の取得中に同期クライアントが消した場合
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(io(dir, e)),
            }
        }
        Ok(out)
    }
}

/// 変更の監視。捨てると止まる。
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

/// フォルダの中が変わるたびに、変わったファイルを `changed` に渡す。自分の書き込みでも呼ばれる。
/// どれが変わったか分からないときは `None` を渡す。
///
/// ネットワーク上のフォルダなどでは監視できず、知らせが届かないこともある。定期的な確認も続けること。
pub fn watch(folder: &Path, changed: impl Fn(Option<RelPath>) + Send + 'static) -> Option<Watcher> {
    use notify::Watcher as _;
    let root = folder.to_path_buf();
    let rel = move |p: &Path| {
        let inside = p.strip_prefix(&root).ok()?.to_str()?;
        RelPath::new(inside.replace('\\', "/")).ok()
    };
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // 読んだだけの知らせは除く。同期のたびに自分で読むので、繰り返しになってしまう。
        // 知らせが多すぎて届かなかったときは、エラーになる
        match e {
            Ok(e) if e.kind.is_access() => {}
            Ok(e) if !e.paths.is_empty() && !e.need_rescan() => {
                e.paths.iter().for_each(|p| changed(rel(p)));
            }
            _ => changed(None),
        }
    })
    .ok()?;
    watcher
        .watch(folder, notify::RecursiveMode::Recursive)
        .ok()?;
    Some(Watcher { _inner: watcher })
}

fn io(path: &RelPath, e: std::io::Error) -> Error {
    if e.kind() == ErrorKind::NotFound {
        Error::NotFound(path.to_string())
    } else {
        Error::Io {
            path: path.to_string(),
            message: e.to_string(),
        }
    }
}

#[async_trait]
impl StorageBackend for LocalFsBackend {
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>> {
        fs::read(self.abs(path)).map_err(|e| io(path, e))
    }

    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta> {
        let target = self.abs(path);
        let parent = target
            .parent()
            .ok_or_else(|| Error::InvalidPath(path.to_string()))?;
        fs::create_dir_all(parent).map_err(|e| io(path, e))?;
        let tmp = parent.join(format!(".papermagi-{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            fs::rename(&tmp, &target)?;
            fs::metadata(&target)
        })();
        match result {
            Ok(m) => Ok(Self::meta(path.clone(), &m)),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(io(path, e))
            }
        }
    }

    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>> {
        Ok(self
            .entries(dir)?
            .into_iter()
            .filter(|(_, m)| m.is_file())
            .filter_map(|(name, m)| Some(Self::meta(dir.join(&name).ok()?, &m)))
            .collect())
    }

    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>> {
        Ok(self
            .entries(dir)?
            .into_iter()
            .filter(|(_, m)| m.is_dir())
            .filter_map(|(name, _)| dir.join(&name).ok())
            .collect())
    }

    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>> {
        match fs::metadata(self.abs(path)) {
            Ok(m) => Ok(Some(Self::meta(path.clone(), &m))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(path, e)),
        }
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()> {
        // WindowsとmacOSは大文字と小文字を区別しないので、その違いだけの変更では「すでにある」と
        // 判定されてしまう。同じファイルなので許す
        let case_only = from.as_str().to_lowercase() == to.as_str().to_lowercase();
        if !case_only && self.abs(to).exists() {
            return Err(Error::Io {
                path: to.to_string(),
                message: t!("error.file_exists").into_owned(),
            });
        }
        fs::rename(self.abs(from), self.abs(to)).map_err(|e| io(from, e))
    }

    async fn remove(&self, path: &RelPath) -> Result<()> {
        match fs::remove_file(self.abs(path)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(io(path, e)),
            _ => Ok(()),
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    async fn trash(&self, path: &RelPath) -> Result<()> {
        let target = self.abs(path);
        if !target.exists() {
            return Ok(());
        }
        trash::delete(target).map_err(|e| Error::Io {
            path: path.to_string(),
            message: e.to_string(),
        })
    }
}
