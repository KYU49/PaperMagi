//! 引用の整形と、文献ファイルへの書き出し。

use papermagi_core::{
    Error, Result,
    cache::Cache,
    citation::{self, ExportFormat, Formatted, html, plain},
    library::Library,
    metadata::HttpClient,
    model::*,
    repository::layout,
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use std::sync::Arc;
use uuid::Uuid;

fn author(family: &str, given: &str) -> Author {
    Author {
        family: Some(family.into()),
        given: Some(given.into()),
        literal: None,
    }
}

fn papers() -> Vec<Paper> {
    let mut a = Paper::new(Biblio {
        csl_type: Some("article-journal".into()),
        title: "Delivery of siRNA & DNA: a 50% increase".into(),
        authors: vec![
            author("Müller", "Anna Maria"),
            author("Sato", "Ken"),
            author("Ono", "Yui"),
        ],
        container_title: Some("Journal of Internal Examples".into()),
        container_title_short: Some("J. Intern. Ex.".into()),
        issued: Some(IssuedDate {
            year: 2020,
            month: Some(3),
            day: Some(5),
        }),
        volume: Some("56".into()),
        issue: Some("17".into()),
        page: Some("2546-2549".into()),
        doi: Some("10.1234/a_b.1".into()),
        ..Default::default()
    });
    let mut b = Paper::new(Biblio {
        title: "核酸医薬の肝臓送達".into(),
        authors: vec![author("久我", "太郎"), author("三枝", "花子")],
        container_title: Some("架空薬学雑誌".into()),
        issued: Some(IssuedDate {
            year: 2024,
            month: None,
            day: None,
        }),
        volume: Some("144".into()),
        page: Some("e12".into()),
        ..Default::default()
    });
    a.id = Uuid::from_u128(1);
    b.id = Uuid::from_u128(2);
    vec![a, b]
}

fn cite(style: &str) -> Formatted {
    let p = papers();
    citation::format(
        &p.iter().collect::<Vec<_>>(),
        citation::builtin_style(style).unwrap(),
    )
    .unwrap()
}

#[test]
fn formats_like_the_journals() {
    let acs = cite("american-chemical-society");
    assert_eq!(html(&acs.citation), "<sup>1,2</sup>");
    assert_eq!(
        html(&acs.entries[0]),
        "(1) Müller, A. M.; Sato, K.; Ono, Y. Delivery of siRNA &amp; DNA: A 50% Increase. \
         <i>J. Intern. Ex.</i> <b>2020</b>, <i>56</i> (17), 2546–2549. https://doi.org/10.1234/a_b.1"
    );
    let rsc = cite("royal-society-of-chemistry");
    assert_eq!(
        plain(&rsc.entries[0]),
        "1 A. M. Müller, K. Sato and Y. Ono, J. Intern. Ex., 2020, 56, 2546–2549."
    );
    // 略誌名がなければ、正式な誌名を使う
    assert_eq!(
        plain(&rsc.entries[1]),
        "2 久我太郎 and 三枝花子, 架空薬学雑誌, 2024, 144, e12."
    );
    let apa = cite("apa");
    assert_eq!(
        plain(&apa.citation),
        "(Müller et al., 2020; 久我 & 三枝, 2024)"
    );
}

#[test]
fn every_builtin_style_works() {
    for s in citation::builtin_styles() {
        let header = citation::inspect_style(citation::builtin_style(&s.id).unwrap()).unwrap();
        assert_eq!((header.id, header.parent), (s.id.clone(), None));
        let f = cite(&s.id);
        assert_eq!(f.entries.len(), 2, "{}", s.id);
        assert!(!f.citation.is_empty(), "{}", s.id);
        // 著者、年、誌名、ページが、どの書式でも抜けない
        let text = f.entries_plain();
        for part in ["Müller", "2020", "2546", "久我", "架空薬学雑誌", "144"] {
            assert!(text.contains(part), "{}: {part} がない\n{text}", s.id);
        }
    }
}

#[test]
fn markdown_keeps_numbers_and_symbols() {
    let f = cite("nature");
    let md = f.entries_markdown();
    assert!(md.starts_with("1\\. Müller"), "{md}");
    assert!(md.contains("*J. Intern. Ex.* **56**, 2546"), "{md}");
}

#[test]
fn bibtex_ris_json() {
    let mut p = papers();
    p.push(p[0].clone());
    let p: Vec<&Paper> = p.iter().collect();
    let bib = citation::export(&p, ExportFormat::BibTex);
    for part in [
        "@article{muller2020delivery,\n",
        "@article{muller2020delivery-2,\n",
        "@article{ref2024,\n",
        "title = {Delivery of {siRNA} \\& {DNA:} a 50\\% increase}",
        "author = {Müller, Anna Maria and Sato, Ken and Ono, Yui}",
        "pages = {2546--2549}",
        "doi = {10.1234/a_b.1}",
    ] {
        assert!(bib.contains(part), "{part}\n{bib}");
    }
    let ris = citation::export(&p[..1], ExportFormat::Ris);
    assert!(ris.starts_with("TY  - JOUR\r\nTI  - Delivery"), "{ris}");
    for part in [
        "AU  - Sato, Ken",
        "SP  - 2546",
        "EP  - 2549",
        "DA  - 2020/03/05",
    ] {
        assert!(ris.contains(part), "{part}\n{ris}");
    }
    assert!(ris.ends_with("ER  - \r\n\r\n"));
    let json: serde_json::Value =
        serde_json::from_str(&citation::export(&p, ExportFormat::CslJson)).unwrap();
    assert_eq!(json[0]["issued"]["date-parts"][0][1], 3);
}

struct Zotero;

#[async_trait::async_trait]
impl HttpClient for Zotero {
    async fn get(&self, url: &str) -> Result<String> {
        assert_eq!(url, "https://www.zotero.org/styles/parent-style");
        let nature = String::from_utf8(citation::builtin_style("nature").unwrap().to_vec());
        Ok(nature
            .unwrap()
            .replace("zotero.org/styles/nature", "zotero.org/styles/parent-style"))
    }
}

fn dependent(id: &str, parent: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0"?><style xmlns="http://purl.org/net/xbiblio/csl" version="1.0">
        <info><title>My Journal</title><id>http://www.zotero.org/styles/{id}</id>
        <link href="http://www.zotero.org/styles/{parent}" rel="independent-parent"/>
        <updated>2026-01-01T00:00:00+00:00</updated></info></style>"#
    )
    .into_bytes()
}

#[tokio::test]
async fn custom_styles() {
    let s: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(s.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(s.clone(), sync, cache, Uuid::new_v4()).await;
    let lib = opened.unwrap().0;
    let papers = papers();

    // 同梱の書式を指すもの
    let a = lib
        .add_style(&dependent("my-journal", "royal-society-of-chemistry"), None)
        .await
        .unwrap();
    assert_eq!(
        (a.id.as_str(), a.title.as_str()),
        ("my-journal", "My Journal")
    );
    let f = lib.cite(&papers, "my-journal").await.unwrap();
    assert_eq!(
        f,
        lib.cite(&papers, "royal-society-of-chemistry")
            .await
            .unwrap()
    );

    // 手元にない書式を指すもの。取得できなければ追加しない
    let csl = dependent("other", "parent-style");
    assert!(matches!(
        lib.add_style(&csl, None).await,
        Err(Error::NotFound(_))
    ));
    lib.add_style(&csl, Some(&Zotero)).await.unwrap();
    assert_eq!(lib.cite(&papers, "other").await.unwrap(), cite("nature"));
    let styles = lib.styles().await.unwrap();
    assert_eq!(styles.iter().filter(|s| s.custom).count(), 3);

    assert!(lib.add_style(b"<html></html>", None).await.is_err());
    // 書式の名前で、フォルダの外を指せない
    assert_eq!(
        citation::inspect_style(&dependent("../../x", "nature"))
            .unwrap()
            .id,
        "x"
    );
    assert!(layout::style("../x").is_err());
}

/// 画面で選んだ一部だけをコピーしても、斜体や太字が残る。
#[test]
fn selected_text_keeps_its_look() {
    let run = |text: &str, italic, bold| citation::Run {
        text: text.into(),
        italic,
        bold,
        ..Default::default()
    };
    let rows = [
        vec![
            run("(1) Müller, A. ", false, false),
            run("J. Ex.", true, false),
        ],
        vec![run("(2) Ono, Y. ", false, false), run("2020", false, true)],
    ];
    let one = citation::select(&rows, "A. J. Ex").unwrap();
    assert_eq!(html(&one[0]), "A. <i>J. Ex</i>");
    let two = citation::select(&rows, "Ex.\n\n(2) Ono, Y. 2020\n").unwrap();
    assert_eq!(two.len(), 2);
    assert_eq!(html(&two[1]), "(2) Ono, Y. <b>2020</b>");
    assert!(citation::select(&rows, "ない文字").is_none());
    assert!(citation::select(&rows, " \n").is_none());
}

#[test]
fn numbers_a_whole_document() {
    let p = papers();
    let ids: Vec<String> = (1..=4).map(|i| format!("p{i}")).collect();
    // 同じ論文を、別の文献として4件にする
    let mut items = citation::csl_json(&p.iter().take(1).collect::<Vec<_>>());
    let one = items[0].take();
    items = ids
        .iter()
        .map(|id| {
            let mut v = one.clone();
            v["id"] = id.as_str().into();
            v
        })
        .collect();
    let at = |n: &[usize]| n.iter().map(|i| ids[*i].clone()).collect::<Vec<_>>();
    let places = [at(&[2]), at(&[0, 1, 3]), at(&[2, 0])];
    let show = |style: &str, on| {
        let csl = citation::with_ranges(citation::builtin_style(style).unwrap(), on);
        let d = citation::format_document(&items, &places, &csl).unwrap();
        assert_eq!(d.entries.len(), 4);
        d.citations.iter().map(|c| plain(c)).collect::<Vec<_>>()
    };
    assert_eq!(show("nature", true), ["1", "2–4", "1,2"]);
    assert_eq!(show("nature", false), ["1", "2,3,4", "1,2"]);
    assert_eq!(show("ieee", true)[1], "[2]–[4]");
    assert_eq!(show("ieee", false)[1], "[2], [3], [4]");
    // 著者名と年の書式は、どちらでも同じ
    assert_eq!(show("apa", true), show("apa", false));
}
