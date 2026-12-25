//! 同期フォルダ内のJSONとテキストの読み書き。
//!
//! ファイルI/Oは必ず [`StorageBackend`] を通す。`std::fs` を使わないこと（理由は `storage` を参照）。

use crate::{
    Error, Result,
    model::*,
    storage::{FileMeta, RelPath, StorageBackend},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::sync::Arc;
use uuid::Uuid;

/// 同期フォルダ内のファイル配置。
pub mod layout {
    use super::*;

    pub const PAPERS: &str = "papers";
    pub const ANNOTATIONS: &str = "annotations";
    pub const TEXTS: &str = "texts";
    pub const TRANSLATIONS: &str = "translations";
    pub const PDFS: &str = "pdfs";
    /// PDF以外のファイル。
    pub const ATTACHMENTS: &str = "attachments";
    pub const STYLES: &str = "styles";
    pub const STATE: &str = "state";
    pub const CONFLICTS: &str = "conflicts";
    /// OSのゴミ箱を使えない環境で捨てたPDF。
    pub const TRASH: &str = "trash";

    fn path(s: String) -> RelPath {
        RelPath::new(s).expect("固定の文字列とUUIDだけで組み立てたパスは常に有効")
    }
    pub fn library() -> RelPath {
        path("library.json".into())
    }
    pub fn labels() -> RelPath {
        path("labels.json".into())
    }
    pub fn marks() -> RelPath {
        path("marks.json".into())
    }
    pub fn titles() -> RelPath {
        path("titles.ja.json".into())
    }
    pub fn settings() -> RelPath {
        path("settings.json".into())
    }
    pub fn agents() -> RelPath {
        path("AGENTS.md".into())
    }
    pub fn dir(name: &str) -> RelPath {
        path(name.into())
    }
    pub fn paper(id: Uuid) -> RelPath {
        path(format!("{PAPERS}/{id}.json"))
    }
    pub fn annotations(id: Uuid) -> RelPath {
        path(format!("{ANNOTATIONS}/{id}.json"))
    }
    pub fn text(id: Uuid) -> RelPath {
        path(format!("{TEXTS}/{id}.txt"))
    }
    /// Supporting InformationなどのMain以外のテキスト。
    pub fn supporting_text(id: Uuid, file: Uuid) -> RelPath {
        path(format!("{TEXTS}/{id}.{file}.txt"))
    }
    pub fn translation(id: Uuid) -> RelPath {
        path(format!("{TRANSLATIONS}/{id}.ja.txt"))
    }
    /// 訳文と、PDFでの位置。
    pub fn translation_map(id: Uuid) -> RelPath {
        path(format!("{TRANSLATIONS}/{id}.ja.json"))
    }
    pub fn pdf(stem: &str) -> crate::Result<RelPath> {
        RelPath::new(format!("{PDFS}/{stem}.pdf"))
    }
    /// 同じ名前のファイルはよくある（`table1.xlsx` など）ので、論文ごとにフォルダを分ける。
    pub fn attachment(paper: Uuid, name: &str) -> crate::Result<RelPath> {
        RelPath::new(format!("{ATTACHMENTS}/{paper}/{name}"))
    }
    /// 利用者が追加した引用の書式。`id` は `citation::StyleHeader::id`。
    pub fn style(id: &str) -> crate::Result<RelPath> {
        RelPath::new(format!("{STYLES}/{id}.csl"))
    }
    pub fn state(device: Uuid, paper: Uuid) -> RelPath {
        path(format!("{STATE}/{device}/{paper}.json"))
    }
}

#[derive(Clone)]
pub struct Repository {
    storage: Arc<dyn StorageBackend>,
}

impl Repository {
    pub fn new(storage: Arc<dyn StorageBackend>) -> Self {
        Self { storage }
    }

    pub fn storage(&self) -> &dyn StorageBackend {
        &*self.storage
    }

    pub async fn read_json<T: DeserializeOwned>(&self, path: &RelPath) -> Result<T> {
        let bytes = self.storage.read(path).await?;
        let err = |e: serde_json::Error| Error::Json {
            path: path.to_string(),
            message: e.to_string(),
        };
        let value: Value = serde_json::from_slice(&bytes).map_err(err)?;
        let found = value
            .get("schema_version")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        if found > SCHEMA_VERSION {
            return Err(Error::UnsupportedSchema {
                path: path.to_string(),
                found,
                supported: SCHEMA_VERSION,
            });
        }
        serde_json::from_value(value).map_err(err)
    }

    /// なければ `None`。壊れている場合はエラーにする（空とみなして上書きしないため）。
    pub async fn read_json_opt<T: DeserializeOwned>(&self, path: &RelPath) -> Result<Option<T>> {
        match self.read_json(path).await {
            Ok(v) => Ok(Some(v)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn write_json<T: Serialize>(&self, path: &RelPath, value: &T) -> Result<FileMeta> {
        let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| Error::Json {
            path: path.to_string(),
            message: e.to_string(),
        })?;
        bytes.push(b'\n');
        self.storage.write_atomic(path, &bytes).await
    }

    /// `library.json` を読む。新しい同期フォルダなら作る。
    pub async fn open_library(&self) -> Result<LibraryInfo> {
        if let Some(info) = self.read_json_opt(&layout::library()).await? {
            return Ok(info);
        }
        let info = LibraryInfo {
            schema_version: SCHEMA_VERSION,
            library_id: Uuid::new_v4(),
            created_at: now(),
            extra: Map::new(),
        };
        self.write_json(&layout::library(), &info).await?;
        Ok(info)
    }

    pub async fn paper(&self, id: Uuid) -> Result<Paper> {
        self.read_json(&layout::paper(id)).await
    }

    pub async fn labels(&self) -> Result<LabelSet> {
        let mut set: LabelSet = self
            .read_json_opt(&layout::labels())
            .await?
            .unwrap_or_default();
        set.repair();
        Ok(set)
    }

    /// 一度も変更していなければファイルはなく、最初から入っているマークになる。
    pub async fn marks(&self) -> Result<MarkSet> {
        Ok(self
            .read_json_opt(&layout::marks())
            .await?
            .unwrap_or_default())
    }

    pub async fn titles(&self) -> Result<TranslatedTitles> {
        Ok(self
            .read_json_opt(&layout::titles())
            .await?
            .unwrap_or_default())
    }

    pub async fn settings(&self) -> Result<SharedSettings> {
        Ok(self
            .read_json_opt(&layout::settings())
            .await?
            .unwrap_or_else(|| SharedSettings {
                schema_version: SCHEMA_VERSION,
                pdf_filename_template: crate::filename::DEFAULT_TEMPLATE.to_owned(),
                updated_at: Timestamp::UNIX_EPOCH,
                extra: Map::new(),
            }))
    }

    pub async fn annotations(&self, id: Uuid) -> Result<AnnotationSet> {
        Ok(self
            .read_json_opt(&layout::annotations(id))
            .await?
            .unwrap_or_else(|| AnnotationSet::new(id)))
    }

    /// 端末ごとの閲覧状態のうち、いちばん新しいもの。
    ///
    /// 位置はファイルごとに選ぶ（Mainは端末A、Supportingは端末Bのものが最新、がありうる）。
    pub async fn reading_state(&self, paper_id: Uuid) -> Result<Option<ReadingState>> {
        let mut latest: Option<ReadingState> = None;
        for dir in self.storage.list_dirs(&layout::dir(layout::STATE)).await? {
            let path = dir.join(&format!("{paper_id}.json"))?;
            let Some(state) = self.read_json_opt::<ReadingState>(&path).await? else {
                continue;
            };
            latest = Some(match latest {
                None => state,
                Some(mut l) => {
                    l.last_read_at = l.last_read_at.max(state.last_read_at);
                    for p in state.positions {
                        match l.positions.iter_mut().find(|x| x.file_id == p.file_id) {
                            Some(x) if x.updated_at < p.updated_at => *x = p,
                            Some(_) => {}
                            None => l.positions.push(p),
                        }
                    }
                    l
                }
            });
        }
        Ok(latest)
    }

    pub async fn text(&self, path: &RelPath) -> Result<Option<String>> {
        match self.storage.read(path).await {
            Ok(b) => Ok(Some(String::from_utf8_lossy(&b).into_owned())),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
