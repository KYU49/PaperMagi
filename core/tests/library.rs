use papermagi_core::{
    Error,
    cache::{Cache, DuplicateReason, ListQuery, Scope},
    library::{ImportAction, Library, PdfChange},
    model::*,
    repository::layout,
    storage::{RelPath, StorageBackend, local_fs::LocalFsBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use std::sync::Arc;
use uuid::Uuid;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// 同じ同期フォルダを、別の端末として開く。
async fn device(storage: &Arc<dyn StorageBackend>) -> Library {
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let (lib, report) = Library::open(
        storage.clone(),
        sync,
        Cache::in_memory().unwrap(),
        Uuid::new_v4(),
    )
    .await
    .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    lib
}

fn memory() -> Arc<dyn StorageBackend> {
    Arc::new(MemoryBackend::default())
}

async fn import(lib: &Library, name: &str) -> Paper {
    let c = lib.prepare_import(fixture(name), name, None).await.unwrap();
    lib.commit_import(c, ImportAction::CreateNew).await.unwrap()
}

fn search(lib: &Library, scope: Scope, text: &str) -> Vec<Uuid> {
    let q = ListQuery {
        scope,
        search: text.into(),
        ..Default::default()
    };
    lib.list(&q).unwrap().into_iter().map(|r| r.id).collect()
}

#[tokio::test]
async fn import_search_and_rebuild() {
    let s = memory();
    let a = device(&s).await;
    let p = import(&a, "paper.pdf").await;
    assert_eq!(p.biblio.doi.as_deref(), Some("10.1234/papermagi.2026.001"));
    // 本文検索。単語単位なので「RNA」では「Journal」「internal」に当たらない
    assert_eq!(search(&a, Scope::All, "siRNA hepato"), [p.id]);
    assert!(search(&a, Scope::All, "RNA").is_empty());
    // 別の端末では、同期フォルダだけからキャッシュを作る
    let b = device(&s).await;
    assert_eq!(search(&b, Scope::All, "siRNA"), [p.id]);
    assert_eq!(b.sync().await.unwrap().updated, 0);
}

#[tokio::test]
async fn japanese_notes_are_searchable() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let mut set = AnnotationSet::new(p.id);
    let t = now();
    set.annotations.push(Annotation {
        id: "x".into(),
        file_id: p.files[0].id,
        page: 1,
        kind: AnnotationKind::Pin { x: 1.0, y: 2.0 },
        color: "#ffee00".into(),
        note: "肝臓への送達効率が重要".into(),
        storage: AnnotationStorage::Pdf,
        created_at: t,
        updated_at: t,
        deleted_at: None,
        extra: Default::default(),
    });
    lib.repository()
        .write_json(&layout::annotations(p.id), &set)
        .await
        .unwrap();
    lib.sync().await.unwrap();
    for q in ["送達効率", "肝", "siRNA 肝臓"] {
        assert_eq!(search(&lib, Scope::All, q), [p.id], "{q}");
    }
    assert!(search(&lib, Scope::All, "臓送").is_empty());
}

#[tokio::test]
async fn annotated_copy_is_detected_as_duplicate() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "scan_red.pdf").await;
    assert!(
        lib.prepare_import(fixture("scan_blue.pdf"), "b.pdf", None)
            .await
            .unwrap()
            .duplicates
            .is_empty()
    );
    let c = lib
        .prepare_import(fixture("scan_red.pdf"), "again.pdf", None)
        .await
        .unwrap();
    assert_eq!(
        c.duplicates[0].reasons,
        [DuplicateReason::SameFile, DuplicateReason::SameContent]
    );

    let q = import(&lib, "paper.pdf").await;
    let c = lib
        .prepare_import(fixture("annotated_mupdf.pdf"), "a.pdf", None)
        .await
        .unwrap();
    assert_eq!(c.duplicates[0].paper_id, q.id);
    assert_eq!(
        c.duplicates[0].reasons,
        [DuplicateReason::Doi, DuplicateReason::SameContent]
    );
    // 同じPDFを統合しても、ファイルは増えない
    let q = lib
        .commit_import(c, ImportAction::MergeInto { paper_id: q.id })
        .await
        .unwrap();
    assert_eq!(q.files.len(), 1);
    assert_ne!(p.id, q.id);
}

#[tokio::test]
async fn annotation_written_by_other_app_keeps_identity() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let path = RelPath::new(p.files[0].path.clone()).unwrap();
    assert_eq!(
        lib.read_pdf(&p.files[0]).await.unwrap().1,
        PdfChange::Unmodified
    );
    for (file, expected) in [
        ("annotated_pypdf.pdf", PdfChange::AnnotationsOnly),
        ("annotated_mupdf.pdf", PdfChange::AnnotationsOnly),
        ("scan_red.pdf", PdfChange::ContentChanged),
    ] {
        s.write_atomic(&path, &fixture(file)).await.unwrap();
        assert_eq!(
            lib.read_pdf(&p.files[0]).await.unwrap().1,
            expected,
            "{file}"
        );
    }
}

#[tokio::test]
async fn conflict_copies_are_merged_without_losing_files() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    // 別の端末で、後からお気に入りにし、PDFも追加した状態
    let mut other = p.clone();
    other.is_favorite = true;
    other.updated_at = touch(p.updated_at);
    other.files.push(PaperFile {
        id: Uuid::now_v7(),
        role: FileRole::Supporting,
        ..p.files[0].clone()
    });
    other.extra.insert("future_field".into(), 1.into());
    let copy = RelPath::new(format!("papers/{} (1).json", p.id)).unwrap();
    lib.repository().write_json(&copy, &other).await.unwrap();

    let r = lib.sync().await.unwrap();
    assert_eq!((r.conflicts_resolved, r.errors.len()), (1, 0));
    assert!(s.metadata(&copy).await.unwrap().is_none());
    assert_eq!(
        s.list_files(&layout::dir(layout::CONFLICTS))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(search(&lib, Scope::Favorites, ""), [p.id]);
    // 知らない項目は、その後の保存でも残る
    let m = lib.set_read_later(p.id, true).await.unwrap();
    assert_eq!((m.files.len(), &m.extra["future_field"]), (2, &1.into()));
}

#[tokio::test]
async fn broken_json_is_reported_and_retried() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let path = layout::paper(p.id);
    let good = s.read(&path).await.unwrap();
    s.write_atomic(&path, &good[..20]).await.unwrap();
    assert_eq!(lib.sync().await.unwrap().errors.len(), 1);
    // 壊れたファイルを上書きしない
    assert!(matches!(
        lib.set_favorite(p.id, true).await,
        Err(Error::Json { .. })
    ));
    assert_eq!(s.read(&path).await.unwrap(), good[..20]);
    s.write_atomic(&path, &good).await.unwrap();
    assert!(lib.sync().await.unwrap().errors.is_empty());

    // 新しい版の形式は、読まずに知らせる
    let newer = String::from_utf8(good)
        .unwrap()
        .replace("\"schema_version\": 1", "\"schema_version\": 99");
    s.write_atomic(&path, newer.as_bytes()).await.unwrap();
    assert!(matches!(
        lib.sync().await.unwrap().errors[0],
        Error::UnsupportedSchema { .. }
    ));
}

#[tokio::test]
async fn files_may_arrive_in_any_order() {
    let s = memory();
    let a = device(&s).await;
    let p = import(&a, "paper.pdf").await;
    // 本文が、書誌より先に同期で届いた
    let path = layout::paper(p.id);
    let json = s.read(&path).await.unwrap();
    s.remove(&path).await.unwrap();
    let b = device(&s).await;
    a.sync().await.unwrap();
    assert!(search(&a, Scope::All, "").is_empty());
    s.write_atomic(&path, &json).await.unwrap();
    for lib in [&a, &b] {
        lib.sync().await.unwrap();
        assert_eq!(search(lib, Scope::All, "siRNA"), [p.id]);
    }
}

#[tokio::test]
async fn labels_scopes_and_trash() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    assert_eq!(search(&lib, Scope::Unsorted, ""), [p.id]);
    let label = lib.add_label(p.id, "RNA/siRNA/GalNAc").await.unwrap();
    assert_eq!(
        lib.add_label(p.id, "RNA / siRNA/GalNAc").await.unwrap(),
        label
    );
    let set = lib.repository().labels().await.unwrap();
    assert_eq!(
        (set.labels.len(), set.path(label).unwrap().as_str()),
        (3, "RNA/siRNA/GalNAc")
    );
    assert_eq!(search(&lib, Scope::Label(set.labels[0].id), ""), [p.id]);
    assert!(search(&lib, Scope::Unsorted, "").is_empty());
    assert!(search(&lib, Scope::MetadataOnly, "").is_empty());

    assert!(lib.purge(p.id).await.is_err());
    lib.trash(p.id).await.unwrap();
    assert!(search(&lib, Scope::All, "").is_empty());
    assert_eq!(search(&lib, Scope::Trash, "siRNA"), [p.id]);
    lib.restore(p.id).await.unwrap();
    lib.trash(p.id).await.unwrap();
    lib.purge(p.id).await.unwrap();
    assert!(search(&lib, Scope::Trash, "").is_empty());
    for d in [layout::PAPERS, layout::PDFS, layout::TEXTS] {
        assert!(
            s.list_files(&layout::dir(d)).await.unwrap().is_empty(),
            "{d}"
        );
    }
}

#[tokio::test]
async fn merging_keeps_pdf_after_purge() {
    let s = memory();
    let lib = device(&s).await;
    let a = import(&lib, "paper.pdf").await;
    let b = import(&lib, "scan_red.pdf").await;
    let m = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(m.files.len(), 2);
    assert_eq!(search(&lib, Scope::All, ""), [a.id]);
    // 統合元を完全に削除しても、統合先と共有しているPDFは残る
    lib.purge(b.id).await.unwrap();
    for f in &m.files {
        lib.read_pdf(f).await.unwrap();
    }
}

#[tokio::test]
async fn newest_reading_position_wins_across_devices() {
    let s = memory();
    let a = device(&s).await;
    let p = import(&a, "paper.pdf").await;
    let b = device(&s).await;
    let before = s.read(&layout::paper(p.id)).await.unwrap();
    a.save_position(p.id, p.files[0].id, 1, 10.0, 1.0)
        .await
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    b.save_position(p.id, p.files[0].id, 2, 20.0, 1.5)
        .await
        .unwrap();
    let state = a.repository().reading_state(p.id).await.unwrap().unwrap();
    assert_eq!((state.positions.len(), state.positions[0].page), (1, 2));
    assert_eq!(search(&a, Scope::RecentlyRead, ""), [p.id]);
    // 読むだけでは書誌のJSONを書き換えない
    assert_eq!(s.read(&layout::paper(p.id)).await.unwrap(), before);
}

#[tokio::test]
async fn works_on_local_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s: Arc<dyn StorageBackend> = Arc::new(LocalFsBackend::new(dir.path()).unwrap());
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let names = |d: &str| std::fs::read_dir(dir.path().join(d)).unwrap().count();
    assert_eq!((names("papers"), names("pdfs"), names("texts")), (1, 1, 1));
    assert!(
        std::fs::read_to_string(dir.path().join("AGENTS.md"))
            .unwrap()
            .contains("CREATE VIRTUAL TABLE")
    );
    assert_eq!(lib.sync().await.unwrap().updated, 0);
    assert_eq!(search(&lib, Scope::All, "siRNA"), [p.id]);
}

#[test]
fn paths_cannot_escape_the_folder() {
    for bad in [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "C:/x",
        "a\\b",
        "a//b",
        ".",
    ] {
        assert!(RelPath::new(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn corrupted_cache_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    std::fs::write(
        &path,
        b"this is not a database, just some text padding padding",
    )
    .unwrap();
    assert!(
        Cache::open(&path)
            .unwrap()
            .known_files()
            .unwrap()
            .is_empty()
    );
}
