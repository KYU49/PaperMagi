//! # ストレージ抽象化層
//!
//! ## ⚠️ この抽象化は冗長に見えても削除・統合しないこと
//!
//! デスクトップ版の実装は [`local_fs::LocalFsBackend`] だけなので、「`std::fs` を直接呼べば済む
//! 不要なラッパー」に見える。しかし次の展開のために**意図的に分離している**。
//!
//! - **Web版**: File System Access API（ブラウザのファイルAPI。すべて非同期）
//! - **Android版**: SAF、またはクラウドAPI経由の取得と、直近N件だけを端末に置くLRUキャッシュ
//!
//! 守ること:
//!
//! 1. この抽象化層を削除しない。`LocalFsBackend` に直接依存する形へ書き換えない。
//! 2. 業務ロジック（`repository` / `sync` / `library` など）から `std::fs` を呼ばない。
//! 3. メソッドを同期関数に「単純化」しない。Web版のAPIが非同期なので、同期型にすると
//!    Web版で全面的な書き直しになる。
//! 4. [`FileMeta::revision`] の中身を解釈しない。ローカルでは更新日時とサイズだが、
//!    クラウドAPIではETagなどになる。比較してよいのは「同じか、違うか」だけ。
//!
//! 背景は `docs/decisions/0002-storage-abstraction.md` を参照。

pub mod drive;
#[cfg(feature = "native")]
pub mod local_fs;
pub mod memory;

use crate::{Error, Result, model::now, repository::layout};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use std::fmt;

/// ネイティブでは `Send + Sync` を要求し、シングルスレッドのwasmでは要求しない。
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSendSync: Send + Sync {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + Sync + ?Sized> MaybeSendSync for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSendSync {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSendSync for T {}

/// 同期フォルダのルートからの相対パス。区切りは常に `/`。
///
/// 同期フォルダの外を指すパスは作れない。JSONに書かれたパスは他の端末や他のアプリが
/// 書き換えうるので、必ずこの型を通す。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct RelPath(String);

impl RelPath {
    pub fn new(path: impl Into<String>) -> Result<Self> {
        let path = path.into();
        let ok = path.is_empty()
            || path.split('/').all(|part| {
                !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
            });
        if ok {
            Ok(Self(path))
        } else {
            Err(Error::InvalidPath(path))
        }
    }

    /// 同期フォルダのルート。
    pub fn root() -> Self {
        Self(String::new())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    pub fn parent(&self) -> RelPath {
        RelPath(
            self.0
                .rsplit_once('/')
                .map(|(p, _)| p.to_owned())
                .unwrap_or_default(),
        )
    }

    pub fn join(&self, child: &str) -> Result<RelPath> {
        if self.0.is_empty() {
            RelPath::new(child)
        } else {
            RelPath::new(format!("{}/{child}", self.0))
        }
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub path: RelPath,
    pub size: u64,
    /// 内容が変わると変わる不透明な値。同じか違うかの比較にだけ使う。
    pub revision: String,
}

/// 同期フォルダへのファイルI/O。
///
/// ⚠️ **実装が少なくても削除・統合しないこと。** 将来のWeb版（File System Access API）と
/// Android版（クラウドAPI / SAF / LRUキャッシュ）のために意図的に分離している。
/// 業務ロジックから `std::fs` を直接呼び出してはならない。詳しくはモジュールの説明を参照。
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait StorageBackend: MaybeSendSync {
    /// ファイル全体を読む。なければ [`Error::NotFound`]。
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>>;
    /// 途中まで書かれた状態が他から見えないように書く。親フォルダは自動で作る。
    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta>;
    /// 直下のファイル一覧（サブフォルダは含まない）。フォルダがなければ空。
    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>>;
    /// 直下のフォルダ一覧。フォルダがなければ空。
    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>>;
    /// なければ `None`。
    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>>;
    /// 内容を転送し直さずに名前を変える。`to` がすでにあればエラーにし、上書きしない。
    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()>;
    /// すでになくても成功とする。
    async fn remove(&self, path: &RelPath) -> Result<()>;
    /// 利用者が後から戻せるように、OSやクラウドのゴミ箱に入れる。すでになくても成功とする。
    ///
    /// ゴミ箱のない環境では、同期フォルダの [`layout::TRASH`] に移す。古いものは
    /// [`empty_old_trash`] が消す。
    async fn trash(&self, path: &RelPath) -> Result<()> {
        if self.metadata(path).await?.is_none() {
            return Ok(());
        }
        let (stem, extension) = match path.file_name().rsplit_once('.') {
            Some((s, e)) => (s, format!(".{e}")),
            None => (path.file_name(), String::new()),
        };
        // ファイルの更新日時は、移しても変わらない環境がある。捨てた日は名前に残す
        let date = now().format("%Y-%m-%d");
        let dir = layout::dir(layout::TRASH);
        let mut to = dir.join(&format!("{date}_{stem}{extension}"))?;
        let mut n = 2;
        while self.metadata(&to).await?.is_some() {
            to = dir.join(&format!("{date}_{stem} ({n}){extension}"))?;
            n += 1;
        }
        self.rename(path, &to).await
    }
}

/// 同期フォルダのゴミ箱に残しておく日数。画面（`web/app/src/dialogs.tsx`）にも書いてある。
const TRASH_DAYS: i64 = 7;

/// 同期フォルダのゴミ箱から、捨てて [`TRASH_DAYS`] 日たったファイルを消す。
///
/// 名前が日付で始まらないファイルは、利用者が置いたものかもしれないので消さない。
pub async fn empty_old_trash(storage: &dyn StorageBackend, now: DateTime<Utc>) -> Result<()> {
    for file in storage.list_files(&layout::dir(layout::TRASH)).await? {
        let date = file.path.file_name().split_once('_').map(|(d, _)| d);
        let date = date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        if date.is_some_and(|d| (now.date_naive() - d).num_days() >= TRASH_DAYS) {
            storage.remove(&file.path).await?;
        }
    }
    Ok(())
}
