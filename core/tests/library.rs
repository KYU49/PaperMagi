use papermagi_core::{
    Error,
    cache::{Cache, DuplicateReason, LabelSort, ListQuery, Scope, SortKey},
    library::{ImportAction, Library, PdfChange},
    model::*,
    repository::layout,
    storage::{RelPath, StorageBackend, local_fs::LocalFsBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
    translate::Field,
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
async fn memos_and_keywords_are_searchable() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    lib.set_memo(p.id, "実験の手順を確認する").await.unwrap();
    let keywords = |p: &mut Paper| p.biblio.keywords = vec!["Lipofection".into()];
    lib.update_paper(p.id, keywords).await.unwrap();
    for q in ["手順", "lipofection 確認"] {
        assert_eq!(search(&lib, Scope::All, q), [p.id], "{q}");
    }
    lib.set_memo(p.id, "").await.unwrap();
    assert!(search(&lib, Scope::All, "手順").is_empty());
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
        waiting_for: None,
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
    other.mark_ids = vec![important()];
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
    assert_eq!(search(&lib, Scope::Mark(important()), ""), [p.id]);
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
        lib.set_mark(p.id, important(), true).await,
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
async fn recently_added_leaves_out_old_papers() {
    let s = memory();
    let a = device(&s).await;
    let p = import(&a, "paper.pdf").await;
    assert_eq!(search(&a, Scope::RecentlyAdded, ""), [p.id]);
    assert_eq!(a.counts().unwrap().recently_added, 1);

    let path = layout::paper(p.id);
    let mut json: serde_json::Value =
        serde_json::from_slice(&s.read(&path).await.unwrap()).unwrap();
    json["added_at"] = "2020-01-02T03:04:05Z".into();
    s.write_atomic(&path, json.to_string().as_bytes())
        .await
        .unwrap();
    let b = device(&s).await;
    assert_eq!(search(&b, Scope::All, ""), [p.id]);
    assert!(search(&b, Scope::RecentlyAdded, "").is_empty());
    assert_eq!(b.counts().unwrap().recently_added, 0);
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

fn pdf_names(s: &[papermagi_core::storage::FileMeta]) -> Vec<String> {
    let mut v: Vec<String> = s.iter().map(|m| m.path.file_name().to_owned()).collect();
    v.sort();
    v
}

async fn names(s: &Arc<dyn StorageBackend>) -> Vec<String> {
    pdf_names(&s.list_files(&layout::dir(layout::PDFS)).await.unwrap())
}

async fn set_biblio(lib: &Library, id: Uuid, title: &str, year: i32) -> Paper {
    lib.update_paper(id, |p| {
        p.biblio.title = title.into();
        p.biblio.container_title = Some("Nature".into());
        p.biblio.issued = Some(IssuedDate {
            year,
            month: None,
            day: None,
        });
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn pdf_name_follows_biblio_and_template() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    assert_eq!(names(&s).await, ["paper.pdf"]);
    // 書誌情報を直すと、名前も変わる
    let p = set_biblio(&lib, p.id, "Delivery: a review", 2024).await;
    assert_eq!(names(&s).await, ["2024_Nature_Delivery- a review.pdf"]);
    assert_eq!(
        lib.read_pdf(&p.files[0]).await.unwrap().1,
        PdfChange::Unmodified
    );

    // 書式を変えても、適用するまで既存の名前は変わらない
    assert!(lib.set_filename_template("{nothing}").await.is_err());
    lib.set_filename_template("title-year-journal")
        .await
        .unwrap();
    assert_eq!(lib.rename_all_pdfs(true).await.unwrap().0.len(), 1);
    assert_eq!(names(&s).await, ["2024_Nature_Delivery- a review.pdf"]);
    lib.rename_all_pdfs(false).await.unwrap();
    assert_eq!(names(&s).await, ["Delivery- a review_2024_Nature.pdf"]);
    assert!(lib.rename_all_pdfs(false).await.unwrap().0.is_empty());
    // 別の端末でも、同じ書式を使い、同じPDFを開ける
    let b = device(&s).await;
    assert!(b.rename_all_pdfs(true).await.unwrap().0.is_empty());
    let q = b.repository().paper(p.id).await.unwrap();
    b.read_pdf(&q.files[0]).await.unwrap();
}

#[tokio::test]
async fn same_names_do_not_overwrite() {
    let s = memory();
    let lib = device(&s).await;
    let a = import(&lib, "scan_red.pdf").await;
    let b = import(&lib, "scan_blue.pdf").await;
    let a = set_biblio(&lib, a.id, "Same", 2024).await;
    let b = set_biblio(&lib, b.id, "SAME", 2024).await;
    assert_eq!(names(&s).await.len(), 2);
    for p in [&a, &b] {
        assert_eq!(
            lib.read_pdf(&p.files[0]).await.unwrap().1,
            PdfChange::Unmodified
        );
    }
    // 保存を繰り返しても、名前を付け替え合わない
    let before = names(&s).await;
    for p in [&a, &b, &a] {
        lib.set_mark(p.id, important(), true).await.unwrap();
        lib.set_mark(p.id, important(), false).await.unwrap();
    }
    assert_eq!(names(&s).await, before);
    // 1つの論文にある複数のSupportingも重ならない
    let c = lib
        .prepare_import(fixture("paper.pdf"), "x.pdf", None)
        .await
        .unwrap();
    let d = lib
        .prepare_import(fixture("japanese.pdf"), "y.pdf", None)
        .await
        .unwrap();
    for x in [c, d] {
        let to = ImportAction::AttachTo {
            paper_id: a.id,
            role: FileRole::Supporting,
        };
        lib.commit_import(x, to).await.unwrap();
    }
    assert_eq!(names(&s).await.len(), 4);
    lib.set_filename_template("{year}").await.unwrap();
    assert!(lib.rename_all_pdfs(false).await.unwrap().1.is_empty());
    assert_eq!(names(&s).await.len(), 4);
    let a = lib.repository().paper(a.id).await.unwrap();
    for f in &a.files {
        assert_eq!(lib.read_pdf(f).await.unwrap().1, PdfChange::Unmodified);
    }
}

#[tokio::test]
async fn finds_pdf_renamed_outside_the_app() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    import(&lib, "scan_red.pdf").await;
    // 利用者がフォルダ上で名前を変え、さらに他のアプリで注釈も付けた
    let moved = RelPath::new("pdfs/my favorite.pdf").unwrap();
    s.remove(&RelPath::new(p.files[0].path.clone()).unwrap())
        .await
        .unwrap();
    s.write_atomic(&moved, &fixture("annotated_mupdf.pdf"))
        .await
        .unwrap();
    assert_eq!(
        lib.read_pdf(&p.files[0]).await.unwrap().1,
        PdfChange::AnnotationsOnly
    );
    lib.rename_all_pdfs(false).await.unwrap();
    assert_eq!(names(&s).await, ["paper.pdf", "scan_red.pdf"]);
}

#[tokio::test]
async fn merged_papers_share_renamed_pdf() {
    let s = memory();
    let lib = device(&s).await;
    let a = import(&lib, "paper.pdf").await;
    let b = import(&lib, "scan_red.pdf").await;
    lib.merge_papers(a.id, b.id).await.unwrap();
    set_biblio(&lib, a.id, "Renamed", 2024).await;
    // 統合元を戻しても、名前が変わったPDFを開ける
    let b = lib.restore(b.id).await.unwrap();
    assert_eq!(
        lib.read_pdf(&b.files[0]).await.unwrap().1,
        PdfChange::Unmodified
    );
    lib.trash(b.id).await.unwrap();
    lib.purge(b.id).await.unwrap();
    assert_eq!(names(&s).await.len(), 2);
}

#[tokio::test]
async fn local_rename_does_not_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let s = LocalFsBackend::new(dir.path()).unwrap();
    let p = |n: &str| RelPath::new(n).unwrap();
    s.write_atomic(&p("a"), b"1").await.unwrap();
    s.write_atomic(&p("b"), b"2").await.unwrap();
    assert!(s.rename(&p("a"), &p("b")).await.is_err());
    s.rename(&p("a"), &p("A")).await.unwrap();
    assert_eq!(s.read(&p("A")).await.unwrap(), b"1");
    assert_eq!(s.read(&p("b")).await.unwrap(), b"2");
}

/// 最初から入っている「重要」。
fn important() -> Uuid {
    MarkSet::default().marks[0].id
}

#[tokio::test]
async fn papers_can_have_several_marks() {
    let s = memory();
    let a = device(&s).await;
    let p = import(&a, "paper.pdf").await;
    let q = import(&a, "scan_red.pdf").await;
    let defaults = a.repository().marks().await.unwrap();
    let ids: Vec<Uuid> = defaults.active().iter().map(|m| m.id).collect();
    // 変更するまでは、ファイルを作らない
    assert!(s.read(&layout::marks()).await.is_err());

    a.set_mark(p.id, ids[0], true).await.unwrap();
    a.set_mark(p.id, ids[2], true).await.unwrap();
    a.set_mark(q.id, ids[2], true).await.unwrap();
    let rows = a
        .list(&ListQuery {
            scope: Scope::Mark(ids[0]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mark_ids.len(), 2);
    let c = a.counts().unwrap();
    assert_eq!((c.all, c.marks[&ids[0]], c.marks[&ids[2]]), (2, 1, 2));

    // 別々の端末で、違うマークを変更する。どちらの変更も残る
    let b = device(&s).await;
    let mut theirs = b.repository().marks().await.unwrap();
    theirs.edit(ids[1], |m| m.name = Some("Cite".into()));
    let mut new = Uuid::nil();
    a.update_marks(|m| {
        m.edit(ids[3], |m| m.deleted_at = Some(now()));
        new = m.add("図", "square", "#7A4FC0");
    })
    .await
    .unwrap();
    s.write_atomic(
        &RelPath::new("marks (1).json").unwrap(),
        &serde_json::to_vec(&theirs).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(b.sync().await.unwrap().conflicts_resolved, 1);
    let set = b.repository().marks().await.unwrap();
    let active: Vec<Uuid> = set.active().iter().map(|m| m.id).collect();
    assert_eq!(active, [ids[0], ids[1], ids[2], new]);
    assert_eq!(set.active()[1].name.as_deref(), Some("Cite"));

    // ゴミ箱の論文は数えない
    a.trash(q.id).await.unwrap();
    let c = a.counts().unwrap();
    assert_eq!((c.all, c.trash, c.marks[&ids[2]]), (1, 1, 1));
}

#[tokio::test]
async fn label_counts_include_descendants() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let q = import(&lib, "scan_red.pdf").await;
    let child = lib.add_label(p.id, "RNA/siRNA").await.unwrap();
    let parent = lib.add_label(q.id, "RNA").await.unwrap();
    lib.add_label(p.id, "RNA").await.unwrap();
    let c = lib.counts().unwrap();
    assert_eq!((c.labels[&parent], c.labels[&child]), (2, 1));
    assert_eq!(c.unsorted, 0);
}

#[tokio::test]
async fn sorts_labels_and_takes_papers_out() {
    let s = memory();
    let lib = device(&s).await;
    let mut ids = vec![];
    for (file, label) in [
        ("paper.pdf", "beta"),
        ("scan_red.pdf", "Alpha/child"),
        ("scan_blue.pdf", "Alpha"),
    ] {
        // 日時はミリ秒までしか比べない
        std::thread::sleep(std::time::Duration::from_millis(5));
        let p = import(&lib, file).await;
        lib.add_label(p.id, label).await.unwrap();
        ids.push(p.id);
        if ids.len() == 1 {
            let file = p.files[0].id;
            lib.save_position(p.id, file, 1, 0.0, 1.0).await.unwrap();
        }
    }
    lib.create_label(None, "empty").await.unwrap();
    let set = lib.repository().labels().await.unwrap();
    let names = |sort| {
        let mut labels = set.children(None);
        lib.counts().unwrap().sort_labels(&mut labels, sort);
        let names: Vec<_> = labels.iter().map(|l| l.name.clone()).collect();
        names.join(" ")
    };
    assert_eq!(names(LabelSort::Manual), "beta Alpha empty");
    assert_eq!(names(LabelSort::Name), "Alpha beta empty");
    assert_eq!(names(LabelSort::LastRead), "beta Alpha empty");
    // 下位のラベルの論文も数える
    assert_eq!(names(LabelSort::LastAdded), "Alpha beta empty");
    assert_eq!(names(LabelSort::LastEdited), "Alpha beta empty");

    let alpha = set.children(None)[1].id;
    for id in &ids[1..] {
        lib.leave_label(*id, alpha).await.unwrap();
        assert!(lib.paper(*id).await.unwrap().label_ids.is_empty());
    }
    lib.leave_label(ids[0], alpha).await.unwrap();
    assert_eq!(lib.paper(ids[0]).await.unwrap().label_ids.len(), 1);
}

#[tokio::test]
async fn creates_and_deletes_nested_labels() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let rna = lib.create_label(None, "RNA").await.unwrap();
    let sirna = lib.create_label(Some(rna), "siRNA").await.unwrap();
    // 同じ名前なら、増やさない
    assert_eq!(lib.create_label(Some(rna), " siRNA ").await.unwrap(), sirna);
    assert!(lib.create_label(Some(rna), " / ").await.is_err());
    assert_eq!(lib.add_label(p.id, "RNA/siRNA/GalNAc").await.unwrap(), {
        let set = lib.repository().labels().await.unwrap();
        assert_eq!(set.descendants(rna).len(), 2);
        set.descendants(sirna)[0]
    });
    let dna = lib.create_label(None, "DNA").await.unwrap();

    lib.delete_label(rna).await.unwrap();
    let set = lib.repository().labels().await.unwrap();
    assert!(set.get(rna).is_none() && set.get(sirna).is_none());
    assert!(set.get(dna).is_some());
    // 論文は残り、ラベルなしに戻る
    let c = lib.counts().unwrap();
    assert_eq!((c.all, c.unsorted), (1, 1));
    // 同じ名前で作り直しても、前の論文は付いてこない
    let again = lib.create_label(None, "RNA").await.unwrap();
    assert_ne!(again, rna);
    assert!(search(&lib, Scope::Label(again), "").is_empty());
}

/// ラベルの名前を、`RNA(siRNA)` のように並び順で書き出す。
fn tree(set: &LabelSet, parent: Option<Uuid>) -> String {
    let children = set.children(parent).into_iter();
    let names = children.map(|l| match tree(set, Some(l.id)) {
        t if t.is_empty() => l.name.clone(),
        t => format!("{}({t})", l.name),
    });
    names.collect::<Vec<_>>().join(" ")
}

#[tokio::test]
async fn renames_and_moves_labels() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let mut ids = vec![];
    for name in ["A", "B", "C", "C/D"] {
        ids.push(lib.create_label(None, name).await.unwrap());
    }
    let [a, b, c, d] = ids[..] else { panic!() };
    lib.add_label(p.id, "C/D").await.unwrap();
    let shown = async || tree(&lib.repository().labels().await.unwrap(), None);

    lib.move_label(c, None, Some(a)).await.unwrap();
    assert_eq!(shown().await, "C(D) A B");
    lib.move_label(b, None, Some(a)).await.unwrap();
    assert_eq!(shown().await, "C(D) B A");
    lib.move_label(c, Some(a), None).await.unwrap();
    assert_eq!(shown().await, "B A(C(D))");
    // 件数も、移した先に付いてくる
    assert_eq!(lib.counts().unwrap().labels[&a], 1);
    // 自分の下には移せない
    lib.move_label(a, Some(d), None).await.unwrap();
    lib.move_label(a, Some(a), None).await.unwrap();
    assert_eq!(shown().await, "B A(C(D))");

    lib.rename_label(d, " E ").await.unwrap();
    assert_eq!(shown().await, "B A(C(E))");
    for bad in ["", "A", "x/y"] {
        assert!(lib.rename_label(b, bad).await.is_err(), "{bad}");
    }
    let other = lib.create_label(None, "E").await.unwrap();
    assert!(lib.move_label(other, Some(c), None).await.is_err());
    assert_eq!(shown().await, "B A(C(E)) E");
}

/// 別々の端末での編集が統合されて、順番が重なったり循環したりしても、全てのラベルが見える。
#[test]
fn labels_survive_conflicting_moves() {
    let mut set = LabelSet::default();
    let ids = ["A", "B", "C", "D"].map(|n| set.ensure_path(n).unwrap());
    let [a, b, c, d] = ids;
    set.labels.iter_mut().for_each(|l| l.order = 1.0);
    assert!(set.move_to(d, None, Some(b)));
    assert_eq!(tree(&set, None), "A D B C");

    let parents = [Some(b), Some(a), Some(Uuid::now_v7()), None];
    for (l, p) in set.labels.iter_mut().zip(parents) {
        l.parent_id = p;
    }
    set.repair();
    assert_eq!(
        (set.get(a).unwrap().parent_id, set.get(b).unwrap().parent_id),
        (None, Some(a))
    );
    assert_eq!(set.get(c).unwrap().parent_id, None);
}

/// 登録済みの論文に追加するPDFは、本文がなければ本文、あれば補足資料になる。
#[tokio::test]
async fn attached_pdf_becomes_main_only_once() {
    let s = memory();
    let lib = device(&s).await;
    let ris = "TY  - JOUR\nTI  - PDFのない論文\nDO  - 10.1234/papermagi.2026.001\nER  - \n";
    assert_eq!(
        lib.import_references(ris.as_bytes(), None)
            .await
            .unwrap()
            .added,
        1
    );

    let c = lib
        .prepare_import(fixture("paper.pdf"), "paper.pdf", None)
        .await
        .unwrap();
    let d = c.duplicates[0].clone();
    assert!(!d.has_main);
    let to = ImportAction::MergeInto {
        paper_id: d.paper_id,
    };
    let p = lib.commit_import(c, to).await.unwrap();
    assert_eq!(p.files[0].role, FileRole::Main);
    assert_eq!(p.biblio.title, "PDFのない論文");

    let c = lib
        .prepare_import(fixture("paper.pdf"), "paper.pdf", None)
        .await
        .unwrap();
    assert!(c.duplicates[0].has_main);
    let other = lib
        .prepare_import(fixture("japanese.pdf"), "si.pdf", None)
        .await
        .unwrap();
    let p = lib.commit_import(other, to).await.unwrap();
    let roles: Vec<_> = p.files.iter().map(|f| f.role).collect();
    assert_eq!(roles, [FileRole::Main, FileRole::Supporting]);
}

#[tokio::test]
async fn trashes_one_pdf_and_keeps_the_paper() {
    let s = memory();
    let lib = device(&s).await;
    let p = import(&lib, "paper.pdf").await;
    let c = lib
        .prepare_import(fixture("japanese.pdf"), "si.pdf", None)
        .await
        .unwrap();
    let to = ImportAction::MergeInto { paper_id: p.id };
    let p = lib.commit_import(c, to).await.unwrap();
    let (main, si) = (p.files[0].clone(), p.files[1].clone());
    assert_eq!(names(&s).await.len(), 2);
    assert_eq!(search(&lib, Scope::All, "siRNA hepato"), [p.id]);

    lib.trash_file(p.id, main.id).await.unwrap();
    assert_eq!(names(&s).await.len(), 1);
    let left = lib.repository().paper(p.id).await.unwrap();
    assert!(left.deleted_at.is_none());
    assert_eq!(
        left.active_files().map(|f| f.id).collect::<Vec<_>>(),
        [si.id]
    );
    // 本文検索にも出なくなる
    assert!(search(&lib, Scope::All, "hepato").is_empty());
    // 2回目は何もしない
    lib.trash_file(p.id, main.id).await.unwrap();

    // 空いた名前を別の論文が使っていても、完全に削除したときに巻き込まない
    let q = import(&lib, "paper.pdf").await;
    assert_eq!(q.files[0].path, main.path);
    lib.trash(p.id).await.unwrap();
    lib.purge(p.id).await.unwrap();
    assert!(lib.read_pdf(&q.files[0]).await.is_ok());
}

#[tokio::test]
async fn trash_folder_keeps_files_for_seven_days() {
    let s = memory();
    let put = async |p: &str| {
        let path = RelPath::new(p).unwrap();
        s.write_atomic(&path, p.as_bytes()).await.unwrap();
        path
    };
    let list = async || {
        let dir = layout::dir(layout::TRASH);
        let files = s.list_files(&dir).await.unwrap();
        let mut names: Vec<_> = files
            .iter()
            .map(|f| f.path.file_name().to_owned())
            .collect();
        names.sort();
        names
    };
    let today = now().format("%Y-%m-%d").to_string();
    // 同じ名前のPDFを同じ日に捨てても、上書きしない
    for _ in 0..2 {
        s.trash(&put("pdfs/a.b.pdf").await).await.unwrap();
    }
    s.trash(&RelPath::new("pdfs/none.pdf").unwrap())
        .await
        .unwrap();
    let kept = [format!("{today}_a.b (2).pdf"), format!("{today}_a.b.pdf")];
    assert_eq!(list().await, kept);

    let day = |n| (now() - chrono::Duration::days(n)).format("%Y-%m-%d");
    put(&format!("trash/{}_old.pdf", day(7))).await;
    put(&format!("trash/{}_new.pdf", day(6))).await;
    put("trash/mine.pdf").await;
    put("trash/2020_mine.pdf").await;
    device(&s).await;
    let mut expected = vec!["2020_mine.pdf".to_owned(), format!("{}_new.pdf", day(6))];
    expected.extend(kept);
    expected.push("mine.pdf".into());
    assert_eq!(list().await, expected);
}

#[tokio::test]
async fn relevance_prefers_titles() {
    let s = memory();
    let lib = device(&s).await;
    let body = import(&lib, "paper.pdf").await;
    let title = import(&lib, "japanese.pdf").await;
    let rename = |t: &'static str| move |p: &mut Paper| p.biblio.title = t.into();
    lib.update_paper(title.id, rename("siRNA")).await.unwrap();
    lib.update_paper(body.id, rename("Other")).await.unwrap();
    let list = |search: &str| {
        let q = ListQuery {
            search: search.into(),
            sort: SortKey::Relevance,
            ..Default::default()
        };
        let rows = lib.list(&q).unwrap().into_iter();
        rows.map(|r| r.id).collect::<Vec<_>>()
    };
    assert_eq!(list("siRNA"), [title.id, body.id]);
    // 検索語がなければ、追加した順
    assert_eq!(list(""), [title.id, body.id]);
}

/// 列で並べていても、題名に検索語がある論文を先に出す。
#[tokio::test]
async fn searching_puts_titles_first() {
    let s = memory();
    let lib = device(&s).await;
    let mut ids = vec![];
    // 後に追加したものほど、題名に合わないようにする
    let titles = [
        "Cationic polymer: a new base",
        "Polymer in cationic lipids",
        "Polymer",
        "Others",
    ];
    for (title, year) in titles.into_iter().zip([2001, 2002, 2003, 2004]) {
        let biblio = Biblio {
            title: title.into(),
            abstract_text: Some("cationic polymer".into()),
            issued: Some(IssuedDate {
                year,
                month: None,
                day: None,
            }),
            ..Default::default()
        };
        let p = Paper::new(biblio);
        let path = layout::paper(p.id);
        lib.repository().write_json(&path, &p).await.unwrap();
        ids.push(p.id);
    }
    lib.sync().await.unwrap();
    let list = |search: &str, sort, ascending| {
        let q = ListQuery {
            search: search.into(),
            sort,
            ascending,
            ..Default::default()
        };
        let rows = lib.list(&q).unwrap().into_iter();
        rows.map(|r| ids.iter().position(|id| *id == r.id).unwrap())
            .collect::<Vec<_>>()
    };
    for sort in [SortKey::AddedAt, SortKey::Year, SortKey::Relevance] {
        assert_eq!(list("cationic polymer", sort, false), [0, 1, 2, 3]);
    }
    // 題名への合い方が同じものは、選んだ列の順
    assert_eq!(list("poly", SortKey::Year, false), [2, 1, 0, 3]);
    assert_eq!(list("poly", SortKey::Year, true), [0, 1, 2, 3]);
    // 検索していなければ、選んだ列の順のまま
    assert_eq!(list("", SortKey::Year, false), [3, 2, 1, 0]);
}

/// MCPサーバーは、アプリと同じキャッシュを同時に使い、同期フォルダには何も書かない。
#[tokio::test]
async fn read_only_library_shares_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let s = memory();
    let sync = || Arc::new(FolderSyncCoordinator::new(s.clone()));
    let open = || Cache::open(&path).unwrap();
    let (app, _) = Library::open(s.clone(), sync(), open(), Uuid::new_v4())
        .await
        .unwrap();
    let p = import(&app, "paper.pdf").await;
    let conflict = RelPath::new("labels (1).json").unwrap();
    s.write_atomic(&conflict, b"{}").await.unwrap();
    let agents = RelPath::new("AGENTS.md").unwrap();
    s.write_atomic(&agents, b"old").await.unwrap();

    let shared = Cache::open_shared(&path).unwrap();
    let mcp = Library::open_read_only(s.clone(), sync(), shared)
        .await
        .unwrap();
    assert_eq!(search(&mcp, Scope::All, "siRNA"), [p.id]);
    assert!(s.metadata(&conflict).await.unwrap().is_some());
    assert_eq!(s.read(&agents).await.unwrap(), b"old");

    let q = import(&app, "japanese.pdf").await;
    mcp.sync().await.unwrap();
    assert_eq!(mcp.counts().unwrap().all, 2);
    assert!(search(&mcp, Scope::All, "").contains(&q.id));
}

/// 版が違うキャッシュは、他のプロセスが開いていても、アプリが作り直せる。
#[test]
fn rebuilds_an_old_cache_while_it_is_shared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    drop(Cache::open(&path).unwrap());
    let other = rusqlite::Connection::open(&path).unwrap();
    other.pragma_update(None, "user_version", 1).unwrap();
    assert!(Cache::open_shared(&path).is_err());
    let cache = Cache::open(&path).unwrap();
    assert!(cache.known_files().unwrap().is_empty());
    assert!(Cache::open_shared(&path).is_ok());
}

/// 新しい版で項目が増えても、読み直すまでの間、前の内容を使える。
#[tokio::test]
async fn keeps_an_old_cache_until_the_files_are_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let s = memory();
    let sync = || Arc::new(FolderSyncCoordinator::new(s.clone()));
    let open = || Cache::open(&path).unwrap();
    let (lib, _) = Library::open(s.clone(), sync(), open(), Uuid::new_v4())
        .await
        .unwrap();
    let kept = import(&lib, "paper.pdf").await;
    let gone = import(&lib, "japanese.pdf").await;
    drop(lib);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP INDEX papers_title_key; ALTER TABLE papers DROP COLUMN title_key;
         ALTER TABLE papers DROP COLUMN title_ja; ALTER TABLE papers ADD COLUMN unused TEXT;
         DROP TABLE titles_ja; DROP TABLE meta_fts; CREATE TABLE unused (id TEXT);
         CREATE VIRTUAL TABLE meta_fts USING fts5(title, content='', contentless_delete=1);",
    )
    .unwrap();
    db.pragma_update(None, "user_version", 1001).unwrap();
    drop(db);
    s.remove(&layout::paper(gone.id)).await.unwrap();

    let lib = Library::attach(s.clone(), sync(), open(), Uuid::new_v4());
    assert_eq!(lib.counts().unwrap().all, 2);
    // 本文は、読み直さなくても検索できる
    assert_eq!(search(&lib, Scope::All, "siRNA"), [kept.id]);
    lib.sync().await.unwrap();
    // 引き継いだ論文も、なくなっていれば消える
    assert_eq!(search(&lib, Scope::All, ""), [kept.id]);
    assert_eq!(search(&lib, Scope::All, &kept.biblio.title), [kept.id]);
    drop(lib);

    // 作り直したものと、同じ定義になる
    let definitions = |path: &std::path::Path| {
        let db = rusqlite::Connection::open(path).unwrap();
        let mut s = db
            .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .unwrap();
        let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        rows.unwrap().map(Result::unwrap).collect::<Vec<_>>()
    };
    let new = dir.path().join("new.sqlite");
    drop(Cache::open(&new).unwrap());
    assert_eq!(definitions(&path), definitions(&new));
}

/// 同期フォルダを調べ終わる前でも一覧を出し、間違えると困る操作だけを待たせる。
#[tokio::test]
async fn opens_from_the_cache_before_reading_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let s = memory();
    let attach = |cache| {
        let sync = Arc::new(FolderSyncCoordinator::new(s.clone()));
        Library::attach(s.clone(), sync, cache, Uuid::new_v4())
    };
    let other = device(&s).await;
    let first = import(&other, "japanese.pdf").await;
    let lib = attach(Cache::open(&path).unwrap());
    assert_eq!(lib.counts().unwrap().all, 0);
    assert_eq!(lib.loading(), None);
    lib.sync().await.unwrap();
    assert_eq!(lib.loading(), None);
    drop(lib);

    let second = import(&other, "paper.pdf").await;
    let lib = attach(Cache::open(&path).unwrap());
    assert_eq!(search(&lib, Scope::All, ""), [first.id]);
    // 重複を調べる前に、ほかの端末で追加された論文を読む
    let data = fixture("paper.pdf");
    let c = lib.prepare_import(data, "again.pdf", None).await.unwrap();
    assert_eq!(c.duplicates[0].paper_id, second.id);
    // 本文は、まだ読んでいない。続けて同期すると読む
    assert!(search(&lib, Scope::All, "siRNA").is_empty());
    lib.sync().await.unwrap();
    assert_eq!(search(&lib, Scope::All, "siRNA"), [second.id]);

    // 統合した論文はPDFを共有する。ほかの論文がそろう前に消すと、共有しているPDFまで消える
    let twin = import(&other, "annotated_mupdf.pdf").await;
    other.merge_papers(first.id, twin.id).await.unwrap();
    let lib = attach(Cache::in_memory().unwrap());
    lib.purge(twin.id).await.unwrap();
    let keep = other.repository().paper(first.id).await.unwrap();
    let shared = |f: &&PaperFile| f.id == twin.files[0].id;
    let file = keep.active_files().find(shared).unwrap();
    assert!(lib.locate_pdf(file).await.unwrap().is_some());
}

#[tokio::test]
async fn attachments_follow_the_paper() {
    let storage = memory();
    let lib = device(&storage).await;
    let p = import(&lib, "annotated_mupdf.pdf").await;
    let q = Paper::new(Biblio::default());
    let path = layout::paper(q.id);
    lib.repository().write_json(&path, &q).await.unwrap();
    lib.sync().await.unwrap();

    let names = |p: &Paper| -> Vec<String> {
        let paths = p.active_attachments().map(|a| a.path.clone());
        paths
            .map(|p| p.rsplit('/').next().unwrap().to_owned())
            .collect()
    };
    let add =
        async |id, name: &str, data: &[u8]| lib.add_file(id, name, data.to_vec()).await.unwrap();
    assert!(add(p.id, "測定.xlsx", b"1").await);
    assert!(!add(p.id, "写し.xlsx", b"1").await, "同じ中身は増やさない");
    assert!(add(p.id, "測定.xlsx", b"2").await);
    let now = lib.repository().paper(p.id).await.unwrap();
    let list = names(&now);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], "測定.xlsx");
    assert!(list[1].ends_with(".xlsx") && list[1] != list[0], "{list:?}");
    assert_eq!(now.files.len(), 1, "PDFとしては数えない");

    // 統合した後に、元の論文を完全に削除しても残る
    let kept = lib.merge_papers(q.id, p.id).await.unwrap();
    assert_eq!(names(&kept).len(), 2);
    lib.trash(p.id).await.unwrap();
    lib.purge(p.id).await.unwrap();
    for a in kept.active_attachments() {
        assert!(a.path.contains(&q.id.to_string()));
        lib.read_attachment(a).await.unwrap();
    }
    let left = storage
        .list_files(&RelPath::new(format!("attachments/{}", p.id)).unwrap())
        .await;
    assert!(
        left.unwrap_or_default().is_empty(),
        "完全に削除したら残さない"
    );
}

/// 本文と補足を取り違えて追加したとき。
#[tokio::test]
async fn supporting_pdf_becomes_the_main_one() {
    let storage = memory();
    let lib = device(&storage).await;
    let mut p = Paper::new(Biblio {
        title: "Swapped".into(),
        ..Default::default()
    });
    let mut file = |role, name: &str| {
        let id = Uuid::now_v7();
        p.files.push(PaperFile {
            id,
            role,
            path: format!("pdfs/{name}.pdf"),
            original_name: name.into(),
            original_sha256: name.into(),
            content_fingerprint: None,
            page_count: Some(1),
            protection: Protection::None,
            added_at: now(),
            deleted_at: None,
            extra: Default::default(),
        });
        id
    };
    let (a, b) = (file(FileRole::Main, "a"), file(FileRole::Supporting, "b"));
    let put = async |path: &RelPath, text: &str| {
        storage.write_atomic(path, text.as_bytes()).await.unwrap();
    };
    put(&RelPath::new("pdfs/a.pdf").unwrap(), "PDF a").await;
    put(&RelPath::new("pdfs/b.pdf").unwrap(), "PDF b").await;
    put(&layout::text(p.id), "supplement words").await;
    put(&layout::supporting_text(p.id, b), "article words").await;
    let repo = lib.repository();
    repo.write_json(&layout::paper(p.id), &p).await.unwrap();
    lib.sync().await.unwrap();
    lib.rename_all_pdfs(false).await.unwrap();
    let before = repo.paper(p.id).await.unwrap();

    let after = lib.make_main(p.id, b).await.unwrap();
    assert_eq!(repo.paper(p.id).await.unwrap(), after);
    let role = |id| after.files.iter().find(|f| f.id == id).unwrap().role;
    assert_eq!((role(a), role(b)), (FileRole::Supporting, FileRole::Main));
    // 本文が先頭になり、名前も入れ替わる
    assert_eq!(after.files[0].id, b);
    for i in 0..2 {
        assert_eq!(after.files[i].path, before.files[i].path);
    }
    let data = lib.read_pdf(&after.files[0]).await.unwrap().0;
    assert_eq!(data, b"PDF b");
    let text = async |path| repo.text(&path).await.unwrap();
    assert_eq!(text(layout::text(p.id)).await.unwrap(), "article words");
    let side = text(layout::supporting_text(p.id, a)).await;
    assert_eq!(side.unwrap(), "supplement words");
    assert_eq!(text(layout::supporting_text(p.id, b)).await, None);
    for word in ["supplement", "article"] {
        let query = ListQuery {
            search: word.into(),
            ..Default::default()
        };
        assert_eq!(lib.list(&query).unwrap().len(), 1, "{word}");
    }
    let report = lib.sync().await.unwrap();
    assert_eq!((report.updated, report.removed), (0, 0));
}

#[tokio::test]
async fn translated_titles_and_abstracts() {
    let storage = memory();
    let lib = device(&storage).await;
    let p = Paper::new(Biblio {
        title: "Lipid nanoparticles".into(),
        abstract_text: Some("They carry RNA.".into()),
        ..Default::default()
    });
    let path = layout::paper(p.id);
    lib.repository().write_json(&path, &p).await.unwrap();
    lib.sync().await.unwrap();
    let put = async |field, source: &str, text: &str| {
        let saved = lib.set_translated(p.id, field, source, text, "m").await;
        saved.unwrap()
    };
    assert!(put(Field::Title, "Lipid nanoparticles", "脂質ナノ粒子").await);
    assert!(put(Field::Abstract, "They carry RNA.", "核酸を運ぶ。").await);
    assert!(!put(Field::Title, "Old title", "古い題名").await);

    let find = |search: &str| {
        let search = search.to_owned();
        let query = ListQuery {
            search,
            ..Default::default()
        };
        lib.list(&query).unwrap()
    };
    // 原文でも訳文でも見つかる
    for word in ["lipid", "脂質", "核酸", "carry"] {
        assert_eq!(find(word).len(), 1, "{word}");
    }
    assert_eq!(find("脂質")[0].title_ja.as_deref(), Some("脂質ナノ粒子"));
    let now = lib.repository().paper(p.id).await.unwrap();
    assert_eq!(
        now.updated_at, p.updated_at,
        "ほかの端末での変更を負かさない"
    );
    assert_eq!(now.translated_abstract(), Some("核酸を運ぶ。"));
    assert_eq!(now.title_ja, None, "題名の訳は、論文のJSONに書かない");
    let filled = lib.paper(p.id).await.unwrap();
    assert_eq!(filled.translated_title(), Some("脂質ナノ粒子"));

    // 自分が書いたものは、取り込み済みになっている
    let titles = RelPath::new("titles.ja.json").unwrap();
    for own in [&path, &titles] {
        assert!(!lib.is_news(own).await, "{own}");
    }
    assert!(!lib.is_news(&RelPath::new("papers/.a.tmp").unwrap()).await);
    // ほかの端末が訳した題名
    let mut set = lib.repository().titles().await.unwrap();
    let new = Translated::new("Lipid nanoparticles", "脂質のナノ粒子", "m");
    set.titles.insert(p.id, new);
    lib.repository().write_json(&titles, &set).await.unwrap();
    assert!(lib.is_news(&titles).await);
    lib.sync().await.unwrap();
    assert_eq!(find("脂質")[0].title_ja.as_deref(), Some("脂質のナノ粒子"));

    // 題名が変わったら、前の訳文は出さない
    let edit = |p: &mut Paper| p.biblio.title = "Another title".into();
    lib.update_paper(p.id, edit).await.unwrap();
    assert_eq!(find("another")[0].title_ja, None);
    assert!(find("脂質").is_empty());
}
