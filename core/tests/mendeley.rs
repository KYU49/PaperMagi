//! Mendeley Desktopからの取り込み。1.18までの、暗号化されていない形のデータベースを作って試す。
//! 復号の試験は `core/src/mendeley.rs` にある。

use lopdf::{Document, Object, Stream, dictionary};
use papermagi_core::{
    annotations,
    cache::{Cache, ListQuery, Scope},
    library::{Library, MendeleyImport},
    mendeley,
    model::*,
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use rusqlite::Connection;
use std::{path::Path, sync::Arc};
use uuid::Uuid;

const SCHEMA: &str = "
CREATE TABLE Documents (id INTEGER PRIMARY KEY, uuid, type, title, note, abstract, publication,
  publisher, institution, volume, issue, pages, doi, pmid, year INT, month INT, day INT, added INT,
  read, favourite, deletionPending, issn, isbn, edition, language, genre, series, chapter, city,
  citationKey, arxivId);
CREATE TABLE RemoteDocuments (documentId INT, groupId INT, inTrash);
CREATE TABLE DocumentContributors (id INTEGER PRIMARY KEY, documentId INT, contribution, firstNames, lastName);
CREATE TABLE DocumentKeywords (documentId INT, keyword);
CREATE TABLE DocumentTags (documentId INT, tag);
CREATE TABLE DocumentUrls (documentId INT, position INT, url);
CREATE TABLE Folders (id INTEGER PRIMARY KEY, name, parentId INT);
CREATE TABLE RemoteFolders (folderId INT, groupId INT, status);
CREATE TABLE DocumentFolders (documentId INT, folderId INT, status);
CREATE TABLE DocumentFiles (documentId INT, hash, unlinked);
CREATE TABLE Files (hash, localUrl);
CREATE TABLE FileHighlights (id INTEGER PRIMARY KEY, uuid, documentId INT, fileHash, color, createdTime);
CREATE TABLE FileHighlightRects (id INTEGER PRIMARY KEY, highlightId INT, page INT, x1, y1, x2, y2);
CREATE TABLE FileNotes (id INTEGER PRIMARY KEY, uuid, documentId INT, fileHash, page INT, x, y, note,
  color, createdTime, modifiedTime);
CREATE TABLE LastReadStates (documentId INT, hash, page INT, timestamp);
";

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(0x1000_4000_8000_0000_0000_0000 + n)
}

/// 1ページに1行だけのPDF。
fn pdf(lines: &[&str]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let kids: Vec<Object> = lines
        .iter()
        .map(|l| {
            let body = format!("BT /F1 10 Tf 72 700 Td ({l}) Tj ET");
            let content = doc.add_object(Stream::new(dictionary! {}, body.into_bytes()));
            let page = dictionary! { "Type" => "Page", "Parent" => pages, "Contents" => content };
            doc.add_object(page).into()
        })
        .collect();
    let tree = dictionary! {
        "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    };
    doc.objects.insert(pages, tree.into());
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    let mut out = vec![];
    doc.save_to(&mut out).unwrap();
    out
}

/// 1: PDFが2つ（補足資料が先）と注釈。2: PDFが見つからない。3: ゴミ箱。4: 1と同じDOI。5: グループ。
fn mendeley(folder: &Path) -> Connection {
    let main = folder.join("本文 (1).pdf");
    std::fs::write(&main, pdf(&["Lipid nanoparticles", "Results"])).unwrap();
    std::fs::write(folder.join("si.pdf"), pdf(&["Supporting Information"])).unwrap();
    let url = |name: &str| {
        let folder = folder.to_string_lossy().replace('\\', "/");
        format!("file:///{}/{name}", folder.trim_start_matches('/'))
    };
    let db = Connection::open(folder.join("a@www.mendeley.com.sqlite")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    for (id, title, trash, group) in [
        (1_i64, "Lipid <i>nanoparticles</i>", "false", 0),
        (2, "Without a file", "false", 0),
        (3, "Trashed", "true", 0),
        (4, "Lipid nanoparticles again", "false", 0),
        (5, "Shared", "false", 7),
    ] {
        db.execute(
            "INSERT INTO Documents (id, uuid, type, title, year, month, day, added, read, favourite,
             deletionPending) VALUES (?1, ?2, 'JournalArticle', ?3, 2019, 2, 30, ?4, 'false', 'false', ?5)",
            (id, format!("{{{}}}", uuid(id as u128)), title, 1_400_000_000_000_i64 + id, trash),
        )
        .unwrap();
        let remote = "INSERT INTO RemoteDocuments VALUES (?1, ?2, ?3)";
        db.execute(remote, (id, group, trash)).unwrap();
    }
    db.execute_batch(&format!(
        "UPDATE Documents SET doi = '10.1000/ABC' WHERE id IN (1, 4);
         UPDATE Documents SET read = 'true', favourite = 'true', issn = '1234-5678', pmid = 123,
           note = 'とても重要<br/>p &lt; 0.05' WHERE id = 1;
         INSERT INTO DocumentContributors (documentId, contribution, firstNames, lastName) VALUES
           (1, 'DocumentAuthor', 'Hanako', 'Yamada'), (1, 'DocumentEditor', 'E', 'Ditor'),
           (1, 'DocumentAuthor', '', 'WHO');
         INSERT INTO DocumentKeywords VALUES (1, 'RNA, Small Interfering');
         INSERT INTO DocumentTags VALUES (1, 'タグ');
         INSERT INTO DocumentUrls VALUES (1, 0, CAST('https://example.com/a' AS BLOB));
         INSERT INTO Folders VALUES (1, '子/孫', 2), (2, '親', -1), (3, '空', -1), (4, '共有', -1);
         INSERT INTO RemoteFolders VALUES (1, 0, 'ObjectUnchanged'), (2, 0, 'ObjectUnchanged'),
           (3, 0, 'ObjectUnchanged'), (4, 7, 'ObjectUnchanged');
         INSERT INTO DocumentFolders VALUES (1, 1, 'ObjectUnchanged');
         INSERT INTO Files VALUES ('si', '{}'), ('main', '{}'), ('gone', '{}');
         INSERT INTO DocumentFiles VALUES (1, 'si', 'false'), (1, 'main', 'false'), (2, 'gone', 'false');
         INSERT INTO FileHighlights VALUES
           (1, '{{AAAA0000-0000-4000-8000-000000000001}}', 1, 'main', '#fff5ad', '2014-01-02T03:04:05Z'),
           (2, '{{aaaa0000-0000-4000-8000-000000000002}}', 1, 'main', NULL, '2014-01-02T03:04:05Z'),
           (3, '{{aaaa0000-0000-4000-8000-000000000003}}', 2, 'gone', '#fff5ad', '2014-01-02T03:04:05Z');
         INSERT INTO FileHighlightRects (highlightId, page, x1, y1, x2, y2) VALUES
           (1, 1, 72, 698, 160, 710), (1, 1, 72, 686, 120, 698),
           (2, 1, 72, 600, 160, 588), (2, 2, 72, 698, 100, 710), (3, 1, 1, 1, 2, 2);
         INSERT INTO FileNotes (uuid, documentId, fileHash, page, x, y, note, color, createdTime, modifiedTime) VALUES
           ('{{bbbb0000-0000-4000-8000-000000000001}}', 1, 'main', 1, 160.2, 710, '角のコメント', '#fff5ad',
            '2014-01-02T03:04:05Z', '2015-01-02T03:04:05Z'),
           ('{{bbbb0000-0000-4000-8000-000000000002}}', 1, 'main', 2, 300.5, 400.25, '離れた' || char(10) || '< 5', '#ffb5b6',
            '2014-01-02T03:04:05Z', '2014-01-02T03:04:05Z'),
           ('{{bbbb0000-0000-4000-8000-000000000003}}', 2, 'gone', 4, 10, 10, '行き先なし', '#fff5ad',
            '2014-01-02T03:04:05Z', '2014-01-02T03:04:05Z');
         INSERT INTO LastReadStates VALUES (1, 'main', 2, '1500000000000');",
        url("si.pdf"),
        // `本文 (1).pdf`
        url("%E6%9C%AC%E6%96%87%20(1).pdf"),
        url("gone.pdf"),
    ))
    .unwrap();
    db
}

async fn library() -> Library {
    let storage: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(storage, sync, cache, Uuid::new_v4()).await;
    opened.unwrap().0
}

/// 取り込んで、増えた注釈の数も返す。
async fn import(lib: &Library, folder: &Path) -> (MendeleyImport, usize) {
    let contents = mendeley::open(folder).unwrap();
    let r = lib.import_mendeley(contents, true).await.unwrap();
    let mut notes = 0;
    for p in &r.files {
        let (n, problems) = lib.attach_mendeley(p).await.unwrap();
        assert_eq!(problems, Vec::<String>::new());
        notes += n;
    }
    (r, notes)
}

#[tokio::test]
async fn everything_comes_over() {
    let dir = tempfile::tempdir().unwrap();
    drop(mendeley(dir.path()));
    let s = mendeley::open(dir.path()).unwrap().summary();
    assert_eq!((s.papers, s.pdfs, s.highlights, s.comments), (3, 2, 4, 3));
    assert_eq!(
        (s.memos, s.folders, s.unread, s.missing_files),
        (1, 3, 2, 1)
    );

    let lib = library().await;
    let (r, notes) = import(&lib, dir.path()).await;
    assert_eq!((r.added, r.known, r.waiting, notes), (3, 0, 2, 4));
    let [lost] = &r.missing[..] else {
        panic!("{:?}", r.missing)
    };
    assert_eq!((lost.paper_id, &*lost.title), (uuid(2), "Without a file"));
    assert!(lost.path.ends_with("gone.pdf") && !lost.path.starts_with("file:"));

    let p = lib.repository().paper(uuid(1)).await.unwrap();
    let b = &p.biblio;
    assert_eq!(b.title, "Lipid nanoparticles");
    assert_eq!(b.doi.as_deref(), Some("10.1000/abc"));
    assert_eq!(b.pmid.as_deref(), Some("123"));
    // 2月30日はないので、日だけを捨てる
    let issued = b.issued.unwrap();
    assert_eq!(
        (issued.year, issued.month, issued.day),
        (2019, Some(2), None)
    );
    let names: Vec<_> = b.authors.iter().map(Author::display).collect();
    assert_eq!(names, ["Yamada Hanako", "WHO"]);
    assert_eq!(b.keywords, ["RNA, Small Interfering"]);
    assert_eq!(b.extra["ISSN"], "1234-5678");
    assert_eq!(b.extra["URL"], "https://example.com/a");
    assert_eq!(b.extra["editor"][0]["family"], "Ditor");
    assert_eq!(p.memo(), "とても重要\np < 0.05");
    assert_eq!(p.added_at.timestamp_millis(), 1_400_000_000_001);
    assert!(!p.is_read_later);
    let marks = lib.repository().marks().await.unwrap();
    let mark = marks.marks.iter().find(|m| m.id == p.mark_ids[0]).unwrap();
    assert_eq!(mark.builtin(), Some("important"));
    let labels = lib.repository().labels().await.unwrap();
    let paths: Vec<_> = p.label_ids.iter().filter_map(|l| labels.path(*l)).collect();
    assert_eq!(paths, ["親/子／孫", "タグ"]);
    assert_eq!(labels.labels.len(), 4);

    // 補足資料が先に登録されていても、論文が本文になる
    let roles: Vec<_> = p
        .files
        .iter()
        .map(|f| (f.role, &*f.original_name))
        .collect();
    let expected = [
        (FileRole::Main, "本文 (1).pdf"),
        (FileRole::Supporting, "si.pdf"),
    ];
    assert_eq!(roles, expected);

    let set = lib.repository().annotations(p.id).await.unwrap();
    let find = |id: &str| {
        set.annotations
            .iter()
            .find(|a| a.id.starts_with(id))
            .unwrap()
    };
    let joined = find("aaaa0000-0000-4000-8000-000000000001");
    assert_eq!((&*joined.note, &*joined.color), ("角のコメント", "#FFF5AD"));
    assert_eq!(joined.created_at.to_rfc3339(), "2014-01-02T03:04:05+00:00");
    assert_eq!(joined.updated_at.to_rfc3339(), "2015-01-02T03:04:05+00:00");
    let AnnotationKind::Highlight { quads, .. } = &joined.kind else {
        panic!()
    };
    assert_eq!(quads.len(), 2);
    let pin = find("bbbb0000-0000-4000-8000-000000000002");
    assert_eq!(
        pin.kind,
        AnnotationKind::Pin {
            x: 300.5,
            y: 400.25
        }
    );
    assert_eq!((pin.page, &*pin.note), (2, "離れた\n< 5"));
    // ページをまたぐハイライトは、ページごとに分ける
    assert_eq!(find("aaaa0000-0000-4000-8000-000000000002-2").page, 2);
    assert_eq!(set.annotations.len(), 4);

    // PDFにも書き込まれていて、最初に取り込んだときの記録は元のファイルのまま
    let (data, _) = lib.read_pdf(&p.files[0]).await.unwrap();
    assert_eq!(annotations::read(&data).unwrap().items.len(), 4);
    let original = std::fs::read(dir.path().join("本文 (1).pdf")).unwrap();
    assert!(data.starts_with(&original));
    assert_eq!(
        p.files[0].original_sha256,
        papermagi_core::pdf::sha256_hex(&original)
    );
    let state = lib.repository().reading_state(p.id).await.unwrap().unwrap();
    assert_eq!(
        (state.positions[0].page, state.last_read_at.timestamp()),
        (2, 1_500_000_000)
    );

    let alone = lib.repository().paper(uuid(2)).await.unwrap();
    // PDFがない注釈は、PDFが追加されるまで待つ
    let set = lib.repository().annotations(alone.id).await.unwrap();
    assert_eq!(alone.memo(), "");
    assert_eq!(set.annotations.len(), 2);
    assert!(set.annotations.iter().all(|a| a.is_waiting()));
    assert!(alone.is_read_later);
    // Mendeleyの中での重複は、統合を選べる
    assert_eq!(lib.duplicate_groups().unwrap().len(), 1);
}

#[tokio::test]
async fn importing_again_only_adds_what_is_new() {
    let dir = tempfile::tempdir().unwrap();
    let db = mendeley(dir.path());
    let lib = library().await;
    // 途中で止まった場合: 論文だけが登録されている
    let contents = mendeley::open(dir.path()).unwrap();
    lib.import_mendeley(contents, false).await.unwrap();
    let (r, notes) = import(&lib, dir.path()).await;
    assert_eq!((r.added, r.known, notes), (0, 3, 4));

    let p = lib.repository().paper(uuid(1)).await.unwrap();
    let gone = "aaaa0000-0000-4000-8000-000000000001";
    lib.edit_annotations(p.id, |set| {
        for a in &mut set.annotations {
            if a.id == gone {
                a.deleted_at = Some(now());
                a.updated_at = touch(a.updated_at);
            }
        }
    })
    .await
    .unwrap();
    lib.set_memo(p.id, "書き直した").await.unwrap();
    lib.trash_file(p.id, p.files[1].id).await.unwrap();
    lib.delete_label(p.label_ids[1]).await.unwrap();
    lib.trash(uuid(2)).await.unwrap();
    db.execute(
        "INSERT INTO FileNotes (uuid, documentId, fileHash, page, x, y, note, createdTime, modifiedTime)
         VALUES ('{cccc0000-0000-4000-8000-000000000001}', 1, 'main', 1, 5, 5, '後から', '2020-01-02T03:04:05Z', '')",
        [],
    )
    .unwrap();

    let (r, notes) = import(&lib, dir.path()).await;
    assert_eq!((r.added, r.known, notes), (0, 2, 1));
    let p = lib.repository().paper(p.id).await.unwrap();
    assert_eq!(p.memo(), "書き直した");
    assert_eq!(p.active_files().count(), 1);
    let set = lib.repository().annotations(p.id).await.unwrap();
    assert!(
        set.annotations
            .iter()
            .any(|a| a.id == gone && a.deleted_at.is_some())
    );
    let (data, _) = lib.read_pdf(&p.files[0]).await.unwrap();
    assert_eq!(annotations::read(&data).unwrap().items.len(), 4);
    let labels = lib.repository().labels().await.unwrap();
    assert!(
        !labels
            .labels
            .iter()
            .any(|l| l.name == "タグ" && l.deleted_at.is_none())
    );
    let trash = ListQuery {
        scope: Scope::Trash,
        ..Default::default()
    };
    assert_eq!(lib.list(&trash).unwrap().len(), 1);
}

#[tokio::test]
async fn known_papers_are_completed() {
    let dir = tempfile::tempdir().unwrap();
    drop(mendeley(dir.path()));
    let lib = library().await;
    let mut p = Paper::new(Biblio {
        title: "自分で付けた題名".into(),
        doi: Some("10.1000/abc".into()),
        ..Default::default()
    });
    p.set_memo("前からのメモ");
    let path = papermagi_core::repository::layout::paper(p.id);
    lib.repository().write_json(&path, &p).await.unwrap();
    lib.sync().await.unwrap();

    let (r, notes) = import(&lib, dir.path()).await;
    // 同じDOIの2件は、どちらも登録済みの論文に入る
    assert_eq!((r.added, r.known, notes), (1, 2, 4));
    let p = lib.repository().paper(p.id).await.unwrap();
    assert_eq!(p.biblio.title, "自分で付けた題名");
    assert_eq!(p.biblio.pmid.as_deref(), Some("123"));
    assert_eq!(p.memo(), "前からのメモ\n\nとても重要\np < 0.05");
    assert_eq!(p.active_files().count(), 2);

    let (r, notes) = import(&lib, dir.path()).await;
    assert_eq!((r.added, r.known, notes), (0, 3, 0));
    let again = lib.repository().paper(p.id).await.unwrap();
    assert_eq!(again.memo(), p.memo());
    assert_eq!(again.active_files().count(), 2);
}

/// 「行き先なし」のハイライトとコメントのPDFを、`lines` の内容で作り直す。
fn waiting_for(db: &Connection, data: &[u8]) {
    let hash = papermagi_core::pdf::sha1_hex(data);
    for (table, column) in [
        ("Files", "hash"),
        ("DocumentFiles", "hash"),
        ("FileHighlights", "fileHash"),
        ("FileNotes", "fileHash"),
    ] {
        let sql = format!("UPDATE {table} SET {column} = ?1 WHERE {column} = 'gone'");
        db.execute(&sql, [&hash]).unwrap();
    }
}

async fn waiting(lib: &Library, paper: Uuid) -> usize {
    let set = lib.repository().annotations(paper).await.unwrap();
    set.annotations.iter().filter(|a| a.is_waiting()).count()
}

#[tokio::test]
async fn comments_wait_for_their_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let db = mendeley(dir.path());
    let data = pdf(&["One", "Two", "Three", "Four"]);
    waiting_for(&db, &data);
    let lib = library().await;
    import(&lib, dir.path()).await;
    let id = uuid(2);
    assert_eq!(waiting(&lib, id).await, 2);

    // ページの足りないPDFには付けない
    assert!(lib.add_file(id, "short.pdf", pdf(&["One"])).await.unwrap());
    assert_eq!(waiting(&lib, id).await, 2);

    // 同じPDFなら、補足資料として追加しても、元の位置に付いてPDFにも書き込まれる
    assert!(lib.add_file(id, "paper.pdf", data.clone()).await.unwrap());
    assert_eq!(waiting(&lib, id).await, 0);
    let p = lib.repository().paper(id).await.unwrap();
    let file = &p.files[1];
    let set = lib.repository().annotations(id).await.unwrap();
    assert!(set.annotations.iter().all(|a| a.file_id == file.id));
    let pin = set
        .annotations
        .iter()
        .find(|a| a.note == "行き先なし")
        .unwrap();
    assert_eq!(
        (pin.page, &pin.kind),
        (4, &AnnotationKind::Pin { x: 10.0, y: 10.0 })
    );
    let (written, _) = lib.read_pdf(file).await.unwrap();
    assert!(written.starts_with(&data));
    assert_eq!(annotations::read(&written).unwrap().items.len(), 2);

    // PDFを削除して追加し直しても、注釈は戻る
    lib.trash_file(id, file.id).await.unwrap();
    assert!(lib.add_file(id, "paper.pdf", data).await.unwrap());
    let p = lib.repository().paper(id).await.unwrap();
    let again = p.active_files().last().unwrap().id;
    let set = lib.repository().annotations(id).await.unwrap();
    let count = set
        .annotations
        .iter()
        .filter(|a| a.file_id == again)
        .count();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn comments_find_their_pdf_when_mendeley_has_it_again() {
    let dir = tempfile::tempdir().unwrap();
    drop(mendeley(dir.path()));
    let lib = library().await;
    import(&lib, dir.path()).await;
    // 消した注釈は、PDFが見つかっても戻さない
    let gone = "bbbb0000-0000-4000-8000-000000000003";
    lib.delete_waiting(uuid(2), gone).await.unwrap();
    assert_eq!(waiting(&lib, uuid(2)).await, 1);

    let data = pdf(&["One", "Two", "Three", "Four"]);
    std::fs::write(dir.path().join("gone.pdf"), data).unwrap();
    import(&lib, dir.path()).await;
    assert_eq!(waiting(&lib, uuid(2)).await, 0);
    let p = lib.repository().paper(uuid(2)).await.unwrap();
    let (written, _) = lib.read_pdf(&p.files[0]).await.unwrap();
    assert_eq!(annotations::read(&written).unwrap().items.len(), 1);
}

/// どのページにも、同じ位置に文字が並んでいることにする。
struct Letters(f32);

#[async_trait::async_trait]
impl papermagi_core::pdf::TextExtractor for Letters {
    async fn extract(&self, _: &[u8]) -> Option<Vec<String>> {
        None
    }

    async fn letters(&self, _: &[u8], pages: &[u32]) -> Option<Vec<Vec<Rect>>> {
        let row = |i: i32| Rect {
            x0: self.0 + (i % 50) as f32 * 7.0,
            y0: 1.0 + (i / 50) as f32 * 12.0,
            x1: self.0 + 5.0 + (i % 50) as f32 * 7.0,
            y1: 2.0 + (i / 50) as f32 * 12.0,
        };
        Some(pages.iter().map(|_| (0..300).map(row).collect()).collect())
    }
}

#[tokio::test]
async fn similar_pdfs_are_told_apart_by_the_letters() {
    // ハイライトは x = 1 から始まる
    for (left, expected) in [(1.0, 0), (3.5, 2)] {
        let dir = tempfile::tempdir().unwrap();
        drop(mendeley(dir.path()));
        let lib = library().await.with_text_extractor(Arc::new(Letters(left)));
        import(&lib, dir.path()).await;
        let data = pdf(&["One", "Two", "Three", "Four"]);
        assert!(lib.add_file(uuid(2), "paper.pdf", data).await.unwrap());
        assert_eq!(waiting(&lib, uuid(2)).await, expected);
        // 違うPDFだと分かっていても、利用者が選べば付ける
        assert_eq!(lib.attach_waiting(uuid(2)).await.unwrap(), 0);
        let p = lib.repository().paper(uuid(2)).await.unwrap();
        let (written, _) = lib.read_pdf(&p.files[0]).await.unwrap();
        assert_eq!(annotations::read(&written).unwrap().items.len(), 2);
    }
}

#[tokio::test]
async fn other_files_come_over_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = mendeley(dir.path());
    std::fs::write(dir.path().join("data.xlsx"), b"PK\x03\x04 sheet").unwrap();
    let folder = dir.path().to_string_lossy().replace('\\', "/");
    db.execute(
        "INSERT INTO Files VALUES ('sheet', ?1)",
        [format!(
            "file:///{}/data.xlsx",
            folder.trim_start_matches('/')
        )],
    )
    .unwrap();
    db.execute("INSERT INTO DocumentFiles VALUES (1, 'sheet', 'false')", [])
        .unwrap();
    let s = mendeley::open(dir.path()).unwrap().summary();
    assert_eq!((s.pdfs, s.attachments), (2, 1));

    let lib = library().await;
    import(&lib, dir.path()).await;
    import(&lib, dir.path()).await;
    let p = lib.repository().paper(uuid(1)).await.unwrap();
    assert_eq!(p.active_files().count(), 2);
    let [sheet] = &p.attachments[..] else {
        panic!("{:?}", p.attachments)
    };
    assert_eq!(sheet.original_name, "data.xlsx");
    let data = lib.read_attachment(sheet).await.unwrap();
    assert_eq!(data, b"PK\x03\x04 sheet");

    // 削除したファイルは、取り込み直しても戻さない
    lib.trash_attachment(p.id, sheet.id).await.unwrap();
    import(&lib, dir.path()).await;
    let p = lib.repository().paper(p.id).await.unwrap();
    assert_eq!(p.active_attachments().count(), 0);
}

#[tokio::test]
async fn only_comments_without_a_page_are_left() {
    let dir = tempfile::tempdir().unwrap();
    drop(mendeley(dir.path()));
    let lib = library().await;
    import(&lib, dir.path()).await;
    let id = uuid(2);
    assert!(lib.add_file(id, "short.pdf", pdf(&["One"])).await.unwrap());
    assert_eq!(waiting(&lib, id).await, 2);
    // ハイライトは1ページ目、コメントは4ページ目
    assert_eq!(lib.attach_waiting(id).await.unwrap(), 1);
    let p = lib.repository().paper(id).await.unwrap();
    let (written, _) = lib.read_pdf(&p.files[0]).await.unwrap();
    assert_eq!(annotations::read(&written).unwrap().items.len(), 1);
}
