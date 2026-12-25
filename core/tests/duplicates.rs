//! 重複した論文の検出と統合。

use lopdf::{Document, Object, Stream, dictionary};
use papermagi_core::{
    Error, annotations,
    cache::{Cache, DuplicateReason, ListQuery, Scope, SortKey},
    library::{ImportAction, Library},
    model::*,
    repository::layout,
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
    translate::{Paragraph, Translation},
};
use std::sync::Arc;
use uuid::Uuid;

async fn device(storage: &Arc<dyn StorageBackend>) -> Library {
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(storage.clone(), sync, cache, Uuid::new_v4()).await;
    opened.unwrap().0
}

fn memory() -> Arc<dyn StorageBackend> {
    Arc::new(MemoryBackend::default())
}

/// 3ページのPDF。`stamp` は全ページの下に入れる文、`cover` は表紙、`edit` は2ページ目の1行。
fn pdf(stamp: &str, cover: bool, edit: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut texts: Vec<Vec<String>> = (1..=3)
        .map(|n| {
            let name = ["", "First", "Second", "Third"][n];
            let line = |c| format!("{name} page {c} about delivery of siRNA to hepatocytes");
            let mut lines: Vec<_> = ('a'..'m').map(line).collect();
            if n == 2 && !edit.is_empty() {
                lines[5] = edit.into();
            }
            if !stamp.is_empty() {
                lines.push(format!("{stamp} {n}"));
            }
            lines
        })
        .collect();
    if cover {
        texts.insert(0, vec!["This is a cover page".into()]);
    }
    let kids: Vec<Object> = texts
        .iter()
        .map(|lines| {
            let mut body = String::from("BT /F1 10 Tf 72 760 Td 20 TL\n");
            for l in lines {
                body += &format!("({l}) Tj T*\n");
            }
            body += "ET";
            let content = doc.add_object(Stream::new(dictionary! {}, body.into_bytes()));
            doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages, "Contents" => content,
            })
            .into()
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

async fn add(lib: &Library, data: Vec<u8>, title: &str) -> Paper {
    let c = lib.prepare_import(data, "a.pdf", None).await.unwrap();
    let p = lib.commit_import(c, ImportAction::CreateNew).await.unwrap();
    lib.update_paper(p.id, |p| p.biblio.title = title.into())
        .await
        .unwrap()
}

async fn bare(lib: &Library, f: impl FnOnce(&mut Biblio)) -> Uuid {
    let mut b = Biblio::default();
    f(&mut b);
    let p = Paper::new(b);
    let path = layout::paper(p.id);
    lib.repository().write_json(&path, &p).await.unwrap();
    lib.sync().await.unwrap();
    p.id
}

fn note(p: &Paper, page: u32, y: f32, text: &str) -> Annotation {
    let t = now();
    let (x0, y0, x1, y1) = (72.0, y, 300.0, y + 12.0);
    Annotation {
        id: Uuid::now_v7().to_string(),
        file_id: p.files[0].id,
        page,
        kind: AnnotationKind::Highlight {
            quads: vec![Rect { x0, y0, x1, y1 }],
            text: "siRNA".into(),
        },
        color: "#FFE45C".into(),
        note: text.into(),
        storage: AnnotationStorage::Pdf,
        waiting_for: None,
        created_at: t,
        updated_at: t,
        deleted_at: None,
        extra: Default::default(),
    }
}

async fn annotate(lib: &Library, p: &Paper, list: Vec<Annotation>) {
    lib.edit_annotations(p.id, |s| s.annotations.extend(list))
        .await
        .unwrap();
    lib.write_annotations(p.id, p.files[0].id).await.unwrap();
}

/// JSONとPDFの両方にある注釈（ページ、高さ、メモ）。両方が同じことも確かめる。
async fn notes(lib: &Library, p: &Paper, file: usize) -> Vec<(u32, i32, String)> {
    let f = p.active_files().nth(file).unwrap();
    let key = |page, kind: &AnnotationKind, note: &str| match kind {
        AnnotationKind::Highlight { quads, .. } => (page, quads[0].y0 as i32, note.to_owned()),
        _ => (page, 0, note.to_owned()),
    };
    let set = lib.repository().annotations(p.id).await.unwrap();
    let mut json: Vec<_> = set
        .annotations
        .iter()
        .filter(|a| a.file_id == f.id && a.deleted_at.is_none())
        .map(|a| key(a.page, &a.kind, &a.note))
        .collect();
    let data = lib.read_pdf(f).await.unwrap().0;
    let mut pdf: Vec<_> = annotations::read(&data)
        .unwrap()
        .items
        .iter()
        .map(|a| key(a.page, &a.kind, &a.note))
        .collect();
    json.sort();
    pdf.sort();
    assert_eq!(json, pdf);
    json
}

#[tokio::test]
async fn comments_on_the_same_pdf_end_up_in_one_file() {
    let s = memory();
    let lib = device(&s).await;
    let a = add(&lib, pdf("", false, ""), "Delivery").await;
    let b = add(&lib, pdf("", false, ""), "Delivery").await;
    annotate(
        &lib,
        &a,
        vec![note(&a, 1, 700.0, "Aの感想"), note(&a, 1, 600.0, "")],
    )
    .await;
    annotate(
        &lib,
        &b,
        vec![
            note(&b, 1, 700.5, "Bの感想"),
            note(&b, 1, 600.0, "Bだけのメモ"),
            note(&b, 3, 500.0, "3ページ目"),
        ],
    )
    .await;
    lib.set_memo(a.id, "Aのメモ").await.unwrap();
    lib.set_memo(b.id, "Bのメモ").await.unwrap();
    lib.add_label(b.id, "RNA/siRNA").await.unwrap();

    let m = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(m.active_files().count(), 1);
    let expected = [
        (1, 600, "Bだけのメモ".to_owned()),
        (1, 700, "Aの感想\n\nBの感想".into()),
        (3, 500, "3ページ目".into()),
    ];
    assert_eq!(notes(&lib, &m, 0).await, expected);
    assert_eq!(m.memo(), "Aのメモ\n\nBのメモ");
    assert_eq!(m.label_ids.len(), 1);

    // 統合元は、注釈もPDFも元のまま戻せる。もう一度統合しても増えない
    let b = lib.restore(b.id).await.unwrap();
    assert_eq!(notes(&lib, &b, 0).await.len(), 3);
    let again = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(notes(&lib, &again, 0).await, expected);
    assert_eq!(again.memo(), "Aのメモ\n\nBのメモ");
    lib.purge(b.id).await.unwrap();
    assert_eq!(notes(&lib, &again, 0).await, expected);
}

#[tokio::test]
async fn comments_move_across_stamps_and_covers() {
    let s = memory();
    let lib = device(&s).await;
    let a = add(
        &lib,
        pdf("Downloaded by Univ A on 2026-01-02 p", true, ""),
        "Delivery",
    )
    .await;
    let b = add(&lib, pdf("", false, ""), "Delivery").await;
    annotate(&lib, &b, vec![note(&b, 2, 700.0, "2ページ目")]).await;
    lib.save_position(b.id, b.files[0].id, 3, 10.0, 1.0)
        .await
        .unwrap();
    let m = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(m.active_files().count(), 1);
    assert_eq!(notes(&lib, &m, 0).await, [(3, 700, "2ページ目".to_owned())]);
    let state = lib.repository().reading_state(a.id).await.unwrap().unwrap();
    let p = &state.positions[0];
    assert_eq!((p.file_id, p.page), (a.files[0].id, 4));
}

#[tokio::test]
async fn revised_pdfs_are_both_kept() {
    let s = memory();
    let lib = device(&s).await;
    let a = add(&lib, pdf("", false, ""), "Delivery").await;
    let b = add(&lib, pdf("", false, "Corrected sentence"), "Delivery").await;
    annotate(&lib, &a, vec![note(&a, 1, 700.0, "A")]).await;
    annotate(&lib, &b, vec![note(&b, 1, 700.0, "B")]).await;
    let m = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(m.active_files().count(), 2);
    assert_eq!(notes(&lib, &m, 0).await[0].2, "A");
    assert_eq!(notes(&lib, &m, 1).await[0].2, "B");
}

#[tokio::test]
async fn comments_from_other_apps_are_not_lost() {
    let s = memory();
    let lib = device(&s).await;
    let a = add(&lib, pdf("", false, ""), "Delivery").await;
    // 他のアプリで付けたまま、まだ一度も開いていない
    let mut set = AnnotationSet::new(a.id);
    set.annotations = vec![note(&a, 1, 700.0, "他のアプリ")];
    let marked = annotations::write(&pdf("", false, ""), a.files[0].id, &set);
    let b = add(&lib, marked.unwrap().unwrap(), "Delivery").await;
    let m = lib.merge_papers(a.id, b.id).await.unwrap();
    assert_eq!(m.active_files().count(), 1);
    assert_eq!(notes(&lib, &m, 0).await[0].2, "他のアプリ");

    // 手書きは移せないので、PDFごと残す
    let mut doc = Document::load_mem(&pdf("", false, "")).unwrap();
    let page = doc.get_pages()[&1];
    let ink = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Ink",
        "Rect" => vec![10.into(), 10.into(), 50.into(), 50.into()],
    });
    let d = doc.get_object_mut(page).unwrap().as_dict_mut().unwrap();
    d.set("Annots", vec![ink.into()]);
    let mut data = vec![];
    doc.save_to(&mut data).unwrap();
    let c = add(&lib, data, "Delivery").await;
    let m = lib.merge_papers(a.id, c.id).await.unwrap();
    assert_eq!(m.active_files().count(), 2);
}

#[tokio::test]
async fn translation_is_carried_over() {
    let s = memory();
    let lib = device(&s).await;
    let a = add(&lib, pdf("", false, ""), "Delivery").await;
    let b = add(&lib, pdf("", false, ""), "Delivery").await;
    let list: Vec<Paragraph> = vec![];
    let t = Translation::new(b.id, b.files[0].id, "model", list);
    t.save(lib.repository()).await.unwrap();
    lib.merge_papers(a.id, b.id).await.unwrap();
    let t = Translation::load(lib.repository(), a.id).await.unwrap();
    assert_eq!(t.unwrap().file_id, a.files[0].id);
}

#[tokio::test]
async fn trashed_papers_are_not_a_target() {
    let s = memory();
    let lib = device(&s).await;
    let a = bare(&lib, |b| b.title = "A".into()).await;
    let b = bare(&lib, |b| b.title = "B".into()).await;
    lib.trash(a).await.unwrap();
    assert!(matches!(
        lib.merge_papers(a, b).await,
        Err(Error::Invalid(_))
    ));
    assert!(
        lib.repository()
            .paper(b)
            .await
            .unwrap()
            .deleted_at
            .is_none()
    );
}

fn author(name: &str) -> Vec<Author> {
    vec![Author {
        family: Some(name.into()),
        given: Some("Taro".into()),
        ..Default::default()
    }]
}

#[tokio::test]
async fn duplicates_are_found_and_can_be_dismissed() {
    let s = memory();
    let lib = device(&s).await;
    let long = "Targeted delivery of siRNA to hepatocytes";
    let make = |title: &'static str, doi: Option<&'static str>, name: &'static str, year: i32| {
        move |b: &mut Biblio| {
            b.title = title.into();
            b.doi = doi.map(Into::into);
            b.authors = author(name);
            b.issued = Some(IssuedDate {
                year,
                month: None,
                day: None,
            });
        }
    };
    let doi = Some("10.1/a");
    let a = bare(&lib, make(long, doi, "Sato", 2020)).await;
    let editorial = bare(&lib, make("Editorial", None, "Ito", 2020)).await;
    let b = bare(
        &lib,
        make(
            "Targeted Delivery of siRNA to Hepatocytes.",
            doi,
            "Sato",
            2020,
        ),
    )
    .await;
    // 年が1つずれていても、題名と著者が同じ
    let c = bare(&lib, make(long, None, "Sato", 2021)).await;
    // 別の論文
    bare(&lib, make(long, Some("10.1/other"), "Sato", 2020)).await;
    bare(&lib, make(long, None, "Suzuki", 2020)).await;
    bare(&lib, make("Editorial", None, "Kato", 2020)).await;
    let groups = lib.duplicate_groups().unwrap();
    // DOIの違う論文も、DOIのないcとは題名が合うので、同じ組に入る
    assert_eq!(groups.len(), 1);
    assert!([a, b, c].iter().all(|id| groups[0].ids.contains(id)));
    assert!(!groups[0].ids.contains(&editorial) && !groups[0].certain);
    assert_eq!(
        groups[0].reasons,
        [DuplicateReason::Doi, DuplicateReason::Title]
    );
    let extra: Vec<_> = groups[0]
        .ids
        .iter()
        .filter(|id| ![a, b, c].contains(id))
        .copied()
        .collect();
    lib.mark_distinct(&extra, &groups[0].ids).await.unwrap();
    let groups = lib.duplicate_groups().unwrap();
    assert_eq!(groups[0].ids, [a, b, c]);
    lib.mark_distinct(&[c], &[a, b]).await.unwrap();
    let groups = lib.duplicate_groups().unwrap();
    assert_eq!((&groups[0].ids[..], groups[0].certain), (&[a, b][..], true));
    assert_eq!(lib.counts().unwrap().duplicates, 2);

    // 別の端末でも同じ
    let other = device(&s).await;
    assert_eq!(other.duplicate_groups().unwrap(), groups);
    assert_eq!(other.merge_certain().await.unwrap().0.len(), 1);
    assert!(other.duplicate_groups().unwrap().is_empty());
    // 統合前に入れた引用も、統合先の論文になる
    let cited = other.current_papers(&[a, b, Uuid::new_v4()]).await;
    let cited: Vec<_> = cited.iter().map(|(id, p)| (*id, p.id)).collect();
    let keep = cited[0].1;
    assert_eq!(cited, [(a, keep), (b, keep)]);
    assert_eq!(other.counts().unwrap().duplicates, 0);
}

#[tokio::test]
async fn duplicates_are_listed_side_by_side() {
    let s = memory();
    let lib = device(&s).await;
    let mut ids = vec![];
    for (doi, year) in [
        ("10.1/a", 2001),
        ("10.1/b", 2002),
        ("10.1/a", 2003),
        ("10.1/b", 2004),
        ("10.1/c", 2005),
    ] {
        let make = |b: &mut Biblio| {
            b.doi = Some(doi.into());
            b.issued = Some(IssuedDate {
                year,
                month: None,
                day: None,
            });
        };
        ids.push(bare(&lib, make).await);
    }
    let q = ListQuery {
        scope: Scope::Duplicates,
        sort: SortKey::Year,
        ascending: true,
        ..Default::default()
    };
    let list: Vec<_> = lib.list(&q).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(list, [ids[0], ids[2], ids[1], ids[3]]);
    // 情報が揃っているほうを勧める
    let fill = |p: &mut Paper| p.biblio.abstract_text = Some("x".into());
    lib.update_paper(ids[2], fill).await.unwrap();
    let choices = lib.duplicate_choices(&[ids[0], ids[2]]).await.unwrap();
    assert_eq!(choices.keep, ids[2]);
}
