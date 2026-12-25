//! 注釈のPDFへの書き込みと、他のアプリでの変更の取り込み。
//!
//! `PAPERMAGI_TEST_OUT` にフォルダを指定すると、書き込んだPDFを残す。他のソフトで開けるかは
//! `python tools/check_annotations.py <フォルダ>` で確かめる。

use papermagi_core::{
    Error,
    annotations::{read, reconcile, write},
    cache::{Cache, ListQuery},
    library::{ImportAction, Library, PdfChange},
    model::*,
    pdf::content_fingerprint,
    repository::layout,
    storage::{RelPath, StorageBackend, memory::MemoryBackend},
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

fn annotation(file: Uuid, page: u32, kind: AnnotationKind, color: &str, note: &str) -> Annotation {
    let t = now();
    Annotation {
        id: Uuid::now_v7().to_string(),
        file_id: file,
        page,
        kind,
        color: color.into(),
        note: note.into(),
        storage: AnnotationStorage::Pdf,
        waiting_for: None,
        created_at: t,
        updated_at: t,
        deleted_at: None,
        extra: Default::default(),
    }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    Rect { x0, y0, x1, y1 }
}

fn highlight(file: Uuid, y: f32, note: &str) -> Annotation {
    let kind = AnnotationKind::Highlight {
        quads: vec![
            rect(72.0, y, 200.5, y + 12.0),
            rect(72.0, y - 20.0, 150.0, y - 8.0),
        ],
        text: "Delivery".into(),
    };
    annotation(file, 1, kind, "#FFE45C", note)
}

fn sample(file: Uuid) -> AnnotationSet {
    let mut set = AnnotationSet::new(Uuid::now_v7());
    set.annotations = vec![
        highlight(file, 757.0, "日本語のメモ (括弧) \\ と\n改行、𠮷"),
        highlight(file, 697.0, ""),
        annotation(
            file,
            1,
            AnnotationKind::Area {
                rect: rect(100.0, 300.0, 300.0, 450.0),
            },
            "#2468CC",
            "figure",
        ),
        annotation(
            file,
            1,
            AnnotationKind::Pin { x: 400.0, y: 500.0 },
            "#C9EFC0",
            "ピン",
        ),
    ];
    set
}

#[test]
fn writes_to_every_kind_of_pdf_without_touching_the_original() {
    let out_dir = std::env::var_os("PAPERMAGI_TEST_OUT").map(std::path::PathBuf::from);
    for name in [
        "paper.pdf",
        "japanese.pdf",
        "scan_red.pdf",
        // 参照表がストリーム形式で、オブジェクトも圧縮されているPDF
        "resaved_qpdf.pdf",
        // 編集を制限しているPDF（AES-256とRC4）
        "owner_locked.pdf",
        "owner_locked_rc4.pdf",
        "annotated_pypdf.pdf",
        "annotated_mupdf.pdf",
    ] {
        let data = fixture(name);
        let file = Uuid::now_v7();
        let mut set = sample(file);
        // 前からあった注釈も取り込む
        reconcile(&mut set, file, &read(&data).unwrap());
        let count = set.annotations.len();
        let out = write(&data, file, &set).unwrap().unwrap();
        assert!(out.starts_with(&data), "{name}: 元の内容が変わった");
        assert_eq!(content_fingerprint(&out), content_fingerprint(&data));

        let back = read(&out).unwrap();
        assert_eq!(back.items.len(), count, "{name}");
        let first = back
            .items
            .iter()
            .find(|p| p.name.as_deref() == Some(set.annotations[0].id.as_str()))
            .unwrap();
        assert_eq!(first.note, set.annotations[0].note, "{name}");
        assert_eq!(first.color, "#FFE45C");
        // 2回目は書くことがない
        assert!(write(&out, file, &set).unwrap().is_none(), "{name}");

        // 変更と削除
        let mut edited = set.clone();
        edited.annotations[0].note = "changed".into();
        edited.annotations[0].color = "#BFE3FF".into();
        edited.annotations[0].updated_at = touch(set.annotations[0].updated_at);
        edited.annotations[1].deleted_at = Some(now());
        let out2 = write(&out, file, &edited).unwrap().unwrap();
        let back = read(&out2).unwrap();
        assert_eq!(back.items.len(), count - 1, "{name}");
        assert!(
            back.items
                .iter()
                .any(|p| p.note == "changed" && p.color == "#BFE3FF")
        );
        if let Some(dir) = &out_dir {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(name), &out2).unwrap();
        }
    }
}

#[test]
fn unreadable_pdfs_are_refused() {
    let file = Uuid::now_v7();
    for data in [fixture("user_locked.pdf"), b"%PDF-1.4 broken".to_vec()] {
        assert!(matches!(
            write(&data, file, &sample(file)),
            Err(Error::Pdf(_))
        ));
    }
}

#[test]
fn reads_annotations_from_other_apps() {
    let file = Uuid::now_v7();
    let mut set = AnnotationSet::new(Uuid::now_v7());
    let pdf = read(&fixture("annotated_mupdf.pdf")).unwrap();
    let r = reconcile(&mut set, file, &pdf);
    assert!(r.json_changed && r.pending_since.is_none());
    assert_eq!(set.annotations[0].note, "重要");
    assert_eq!(set.annotations[0].page, 1);
    // もう一度突き合わせても増えない
    assert!(!reconcile(&mut set, file, &pdf).json_changed);
    assert_eq!(set.annotations.len(), 1);

    // 名前（/NM）を付けないアプリの注釈も、同じものだと分かる
    let mut set = AnnotationSet::new(Uuid::now_v7());
    let data = fixture("annotated_pypdf.pdf");
    let pdf = read(&data).unwrap();
    assert_eq!(pdf.items[0].name, None);
    reconcile(&mut set, file, &pdf);
    assert!(!reconcile(&mut set, file, &pdf).json_changed);
    // それにメモを足すと、名前も付く
    set.annotations[0].note = "メモ".into();
    set.annotations[0].updated_at = touch(set.annotations[0].updated_at);
    // 日時のない注釈では、PDFの方を採るので、変更は書き込みの直前に行う必要がある
    let out = write(&data, file, &set).unwrap().unwrap();
    let item = &read(&out).unwrap().items[0];
    assert_eq!(item.name.as_deref(), Some(set.annotations[0].id.as_str()));
    assert_eq!(item.note, "メモ");
}

#[test]
fn tells_deletion_in_other_apps_from_unwritten_annotations() {
    let data = fixture("paper.pdf");
    let file = Uuid::now_v7();
    let mut set = sample(file);
    let written = write(&data, file, &set).unwrap().unwrap();

    // 書いた後に足した注釈は、PDFになくても消さない
    set.annotations
        .push(highlight(file, 737.0, "まだ書いていない"));
    let r = reconcile(&mut set, file, &read(&written).unwrap());
    assert!(!r.json_changed && r.pending_since.is_some());

    // 他のアプリで1つ消された状態を作る。別のファイルの写しで1つ消して書き、記録だけ元に戻す
    let mut pdf = read(&written).unwrap();
    let removed = pdf.items.remove(2).name.unwrap();
    let r = reconcile(&mut set, file, &pdf);
    assert!(r.json_changed);
    let gone: Vec<_> = set
        .annotations
        .iter()
        .filter(|a| a.deleted_at.is_some())
        .map(|a| a.id.clone())
        .collect();
    assert_eq!(gone, [removed]);

    // 一度も書いていないPDF（同期が追いついていない場合など）では、何も消さない
    let mut set = sample(file);
    let r = reconcile(&mut set, file, &read(&data).unwrap());
    assert!(!r.json_changed && r.pending_since.is_some());
}

#[test]
fn newer_side_wins() {
    let data = fixture("paper.pdf");
    let file = Uuid::now_v7();
    let mut set = sample(file);
    let pdf = read(&write(&data, file, &set).unwrap().unwrap()).unwrap();

    let mut theirs = pdf.clone();
    theirs.items[0].note = "他のアプリで変更".into();
    theirs.items[0].modified = Some(now() + chrono::Duration::seconds(5));
    let r = reconcile(&mut set, file, &theirs);
    assert!(r.json_changed && r.pending_since.is_none());
    assert_eq!(set.annotations[0].note, "他のアプリで変更");

    set.annotations[1].note = "このアプリで変更".into();
    set.annotations[1].updated_at = now() + chrono::Duration::seconds(10);
    let r = reconcile(&mut set, file, &theirs);
    assert!(!r.json_changed && r.pending_since.is_some());
    assert_eq!(set.annotations[1].note, "このアプリで変更");
}

async fn device(s: &Arc<dyn StorageBackend>) -> Library {
    let sync = Arc::new(FolderSyncCoordinator::new(s.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(s.clone(), sync, cache, Uuid::new_v4()).await;
    opened.unwrap().0
}

#[tokio::test]
async fn library_saves_json_first_then_pdf() {
    let s: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let a = device(&s).await;
    let c = a
        .prepare_import(fixture("paper.pdf"), "paper.pdf", None)
        .await
        .unwrap();
    let p = a.commit_import(c, ImportAction::CreateNew).await.unwrap();
    let f = p.files[0].clone();
    assert!(a.write_annotations(p.id, f.id).await.unwrap().is_none());

    a.edit_annotations(p.id, |set| {
        set.annotations.push(highlight(f.id, 757.0, "肝臓への送達"));
    })
    .await
    .unwrap();
    // PDFに書く前から検索できる
    let q = ListQuery {
        search: "肝臓".into(),
        ..Default::default()
    };
    assert_eq!(a.list(&q).unwrap().len(), 1);
    let (data, _) = a.write_annotations(p.id, f.id).await.unwrap().unwrap();
    // 書いても同じPDFとして扱う
    let (read_back, change) = a.read_pdf(&f).await.unwrap();
    assert_eq!(
        (read_back, change),
        (data.clone(), PdfChange::AnnotationsOnly)
    );
    assert!(a.write_annotations(p.id, f.id).await.unwrap().is_none());

    // JSONがない端末でも、PDFだけから注釈を取り戻せる
    s.remove(&layout::annotations(p.id)).await.unwrap();
    let b = device(&s).await;
    let (set, _) = b.open_annotations(p.id, f.id, &data).await.unwrap();
    assert_eq!(set.annotations[0].note, "肝臓への送達");

    // 別のPDFに差し替えられていたら書き込まない
    let path = RelPath::new(f.path.clone()).unwrap();
    s.write_atomic(&path, &fixture("scan_red.pdf"))
        .await
        .unwrap();
    b.edit_annotations(p.id, |set| {
        set.annotations.push(highlight(f.id, 700.0, "x"));
    })
    .await
    .unwrap();
    assert!(b.write_annotations(p.id, f.id).await.is_err());
    assert_eq!(s.read(&path).await.unwrap(), fixture("scan_red.pdf"));
}
