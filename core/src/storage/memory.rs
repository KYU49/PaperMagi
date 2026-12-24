//! メモリ上の実装。テストと、ファイルシステムのない環境での動作確認に使う。
//!
//! 業務ロジックが [`StorageBackend`] だけに依存していることを確かめる役割もあるので、
//! 「テスト専用だから不要」と判断して消さないこと。

use super::{FileMeta, RelPath, StorageBackend};
use crate::{Error, Result};
use async_trait::async_trait;
use rust_i18n::t;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

type Files = BTreeMap<String, (Vec<u8>, u64)>;

#[derive(Default)]
pub struct MemoryBackend {
    /// 書き込みの通し番号と、ファイルの中身。
    inner: Mutex<(u64, Files)>,
}

fn child<'a>(dir: &RelPath, path: &'a str) -> Option<&'a str> {
    if dir.as_str().is_empty() {
        Some(path)
    } else {
        path.strip_prefix(dir.as_str())?.strip_prefix('/')
    }
}

fn meta(path: RelPath, (data, rev): &(Vec<u8>, u64)) -> FileMeta {
    FileMeta {
        path,
        size: data.len() as u64,
        revision: rev.to_string(),
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl StorageBackend for MemoryBackend {
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>> {
        let g = self.inner.lock().unwrap();
        g.1.get(path.as_str())
            .map(|v| v.0.clone())
            .ok_or_else(|| Error::NotFound(path.to_string()))
    }

    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta> {
        let mut g = self.inner.lock().unwrap();
        g.0 += 1;
        let entry = (data.to_vec(), g.0);
        let m = meta(path.clone(), &entry);
        g.1.insert(path.as_str().to_owned(), entry);
        Ok(m)
    }

    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>> {
        let g = self.inner.lock().unwrap();
        g.1.iter()
            .filter(|(p, _)| child(dir, p).is_some_and(|c| !c.contains('/')))
            .map(|(p, v)| Ok(meta(RelPath::new(p.clone())?, v)))
            .collect()
    }

    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>> {
        let g = self.inner.lock().unwrap();
        let names: BTreeSet<&str> =
            g.1.keys()
                .filter_map(|p| Some(child(dir, p)?.split_once('/')?.0))
                .collect();
        names.into_iter().map(|n| dir.join(n)).collect()
    }

    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>> {
        let g = self.inner.lock().unwrap();
        Ok(g.1.get(path.as_str()).map(|v| meta(path.clone(), v)))
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        if g.1.contains_key(to.as_str()) {
            return Err(Error::Io {
                path: to.to_string(),
                message: t!("error.file_exists").into_owned(),
            });
        }
        let v =
            g.1.remove(from.as_str())
                .ok_or_else(|| Error::NotFound(from.to_string()))?;
        g.1.insert(to.as_str().to_owned(), v);
        Ok(())
    }

    async fn remove(&self, path: &RelPath) -> Result<()> {
        self.inner.lock().unwrap().1.remove(path.as_str());
        Ok(())
    }
}
