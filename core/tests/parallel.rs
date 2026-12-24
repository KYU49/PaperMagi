//! 1件ごとに待ち時間のある保存先（ブラウザやクラウド）で、続けて操作しても変更が失われないか確かめる。

use async_trait::async_trait;
use papermagi_core::{
    Result,
    cache::Cache,
    library::Library,
    model::{Biblio, Paper},
    repository::layout,
    storage::{FileMeta, RelPath, StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Default)]
struct Slow(MemoryBackend);

async fn wait() {
    tokio::time::sleep(Duration::from_millis(2)).await;
}

#[async_trait]
impl StorageBackend for Slow {
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>> {
        wait().await;
        self.0.read(path).await
    }
    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta> {
        wait().await;
        self.0.write_atomic(path, data).await
    }
    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>> {
        wait().await;
        self.0.list_files(dir).await
    }
    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>> {
        self.0.list_dirs(dir).await
    }
    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>> {
        wait().await;
        self.0.metadata(path).await
    }
    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()> {
        self.0.rename(from, to).await
    }
    async fn remove(&self, path: &RelPath) -> Result<()> {
        self.0.remove(path).await
    }
}

async fn library() -> Library {
    let storage = Arc::new(Slow::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let lib = Library::open(storage, sync, cache, Uuid::new_v4()).await;
    lib.unwrap().0
}

async fn add(lib: &Library, title: &str) -> Uuid {
    let paper = Paper::new(Biblio {
        title: title.into(),
        ..Default::default()
    });
    let repo = lib.repository();
    repo.write_json(&layout::paper(paper.id), &paper)
        .await
        .unwrap();
    paper.id
}

#[tokio::test]
async fn changes_at_the_same_time_are_all_kept() {
    let lib = library().await;
    let id = add(&lib, "a").await;
    lib.sync().await.unwrap();
    let marks = lib.repository().marks().await.unwrap();
    let marks: Vec<Uuid> = marks.active().iter().map(|m| m.id).take(3).collect();
    let (a, b, c, d) = tokio::join!(
        lib.set_mark(id, marks[0], true),
        lib.set_mark(id, marks[1], true),
        lib.set_read_later(id, true),
        lib.add_label(id, "RNA"),
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    d.unwrap();
    let p = lib.repository().paper(id).await.unwrap();
    assert_eq!(p.mark_ids.len(), 2);
    assert_eq!(p.label_ids.len(), 1);
    assert!(p.is_read_later);
}

#[tokio::test]
async fn labels_made_at_the_same_time_are_all_kept() {
    let lib = library().await;
    let (a, b, c) = tokio::join!(
        lib.create_label(None, "RNA"),
        lib.create_label(None, "DNA"),
        lib.create_label(None, "RNA/siRNA"),
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    let labels = lib.repository().labels().await.unwrap();
    assert_eq!(labels.children(None).len(), 2);
    assert_eq!(labels.labels.len(), 3);
}

#[tokio::test]
async fn references_imported_twice_at_once_are_not_doubled() {
    let lib = library().await;
    let bib = b"@article{a, title={One paper}, author={Yamada, T.}, year={2020}, doi={10.1/a}}";
    let (a, b) = tokio::join!(
        lib.import_references(bib, None),
        lib.import_references(bib, None)
    );
    assert_eq!(a.unwrap().added + b.unwrap().added, 1);
}
