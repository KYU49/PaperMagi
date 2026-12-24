//! # 同期の調整層
//!
//! ## ⚠️ この抽象化は冗長に見えても削除・統合しないこと
//!
//! いまは「同期クライアントが管理するフォルダを見て、変わったファイルを探す」だけなので、
//! [`SyncCoordinator`] はフォルダ走査の薄いラッパーに見える。しかし次のために
//! **意図的に分離している**。
//!
//! - **Android版**: クラウドAPIから変更分だけを取得し、直近N件のPDFだけを端末に置く
//!   （[`CachePolicy::Lru`]）。ファイルが手元にあるとは限らなくなる。
//! - **Web版**: フォルダへのアクセス許可の取り直しなど、変更検知の前後の処理が変わる。
//!
//! 守ること:
//!
//! 1. この層を削除して、`library` や `cache` にフォルダ走査を直接書かない。
//! 2. PDFを開く前に必ず [`SyncCoordinator::ensure_local`] を呼ぶ。今は何もしないが、
//!    Android版ではここでダウンロードする。「何もしない関数」として消さないこと。
//! 3. `std::fs` を使わない。ファイルI/Oは `StorageBackend` を通す。
//!
//! 背景は `docs/decisions/0002-storage-abstraction.md` を参照。

pub mod conflict;

use crate::{
    Result,
    repository::layout,
    storage::{FileMeta, MaybeSendSync, RelPath, StorageBackend},
};
use async_trait::async_trait;
use std::{collections::HashMap, sync::Arc};

/// 前回までに取り込んだファイルと、そのときの `revision`。
pub type KnownFiles = HashMap<RelPath, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CachePolicy {
    /// すべてのファイルが手元にある（デスクトップ版）。
    Full,
    /// 直近に使ったPDFだけを手元に置く（将来のAndroid版）。
    Lru { max_files: usize },
}

#[derive(Debug, Default)]
pub struct ChangeSet {
    pub changed: Vec<FileMeta>,
    pub removed: Vec<RelPath>,
    /// 同期サービスが作った競合コピー。
    pub conflicts: Vec<ConflictCopy>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictCopy {
    pub copy: RelPath,
    pub original: RelPath,
}

/// 同期先と手元の差分を調べ、必要なファイルを手元に用意する。
///
/// ⚠️ **実装が1つしかなくても削除・統合しないこと。** 将来のAndroid版（クラウドAPI / SAF /
/// LRUキャッシュ）とWeb版で差し替えるために意図的に分離している。詳しくはモジュールの説明を参照。
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait SyncCoordinator: MaybeSendSync {
    fn policy(&self) -> CachePolicy;
    /// `known` から変わったファイルを調べる。PDF本体は対象にしない。
    async fn detect_changes(&self, known: &KnownFiles) -> Result<ChangeSet>;
    /// ファイルを読める状態にする。手元になければ取得する。
    async fn ensure_local(&self, path: &RelPath) -> Result<()>;
}

/// 同期クライアント（Google Drive等）が管理するフォルダをそのまま使う実装。
///
/// ⚠️ 現在の実装はこれだけだが、[`SyncCoordinator`] を省いて直接使う形に書き換えないこと。
pub struct FolderSyncCoordinator {
    storage: Arc<dyn StorageBackend>,
}

impl FolderSyncCoordinator {
    pub fn new(storage: Arc<dyn StorageBackend>) -> Self {
        Self { storage }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SyncCoordinator for FolderSyncCoordinator {
    fn policy(&self) -> CachePolicy {
        CachePolicy::Full
    }

    async fn detect_changes(&self, known: &KnownFiles) -> Result<ChangeSet> {
        let mut files = self.storage.list_files(&RelPath::root()).await?;
        for dir in [layout::PAPERS, layout::ANNOTATIONS, layout::TEXTS] {
            files.extend(self.storage.list_files(&layout::dir(dir)).await?);
        }
        for device in self.storage.list_dirs(&layout::dir(layout::STATE)).await? {
            files.extend(self.storage.list_files(&device).await?);
        }

        let mut set = ChangeSet::default();
        let mut present = std::collections::HashSet::new();
        for file in files {
            match conflict::classify(&file.path) {
                conflict::PathKind::Data => {
                    present.insert(file.path.clone());
                    if known.get(&file.path) != Some(&file.revision) {
                        set.changed.push(file);
                    }
                }
                conflict::PathKind::ConflictCopy { original } => {
                    set.conflicts.push(ConflictCopy {
                        copy: file.path,
                        original,
                    });
                }
                conflict::PathKind::Other => {}
            }
        }
        set.removed = known
            .keys()
            .filter(|p| !present.contains(*p))
            .cloned()
            .collect();
        Ok(set)
    }

    async fn ensure_local(&self, _path: &RelPath) -> Result<()> {
        // 同期クライアントのオンデマンド機能で未取得のファイルも、読み込み時にOSが取得する
        Ok(())
    }
}
