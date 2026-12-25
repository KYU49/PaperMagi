//! 文献ファイル（BibTeX / RIS / CSL-JSON）の取り込み。文献はどれも架空のもの。

use papermagi_core::{
    cache::{Cache, ListQuery, Scope},
    citation::{self, ExportFormat},
    library::Library,
    model::*,
    references,
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use std::sync::Arc;
use uuid::Uuid;

fn parse(text: &str) -> Vec<Biblio> {
    let r = references::parse(text.as_bytes()).unwrap();
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    r.items.into_iter().map(|i| i.biblio).collect()
}

fn names(b: &Biblio) -> Vec<String> {
    b.authors
        .iter()
        .map(|a| match &a.literal {
            Some(l) => format!("[{l}]"),
            None => format!(
                "{}|{}",
                a.family.as_deref().unwrap_or("?"),
                a.given.as_deref().unwrap_or("?")
            ),
        })
        .collect()
}

fn ymd(b: &Biblio) -> (i32, Option<u32>, Option<u32>) {
    let d = b.issued.unwrap();
    (d.year, d.month, d.day)
}

/// 書き出したファイルを読むと、元の内容に戻る。
#[test]
fn round_trip() {
    let author = |f: &str, g: &str| Author {
        family: Some(f.into()),
        given: Some(g.into()),
        literal: None,
    };
    let a = Paper::new(Biblio {
        csl_type: Some("article-journal".into()),
        title: "Delivery of siRNA & DNA: a 50% increase – part_1".into(),
        authors: vec![
            author("Müller", "Anna Maria"),
            author("van der Berg", "Jan"),
            Author {
                literal: Some("Research and Development Group".into()),
                ..Default::default()
            },
        ],
        container_title: Some("Journal of Internal Examples".into()),
        container_title_short: Some("J. Intern. Ex.".into()),
        issued: Some(IssuedDate {
            year: 2020,
            month: Some(3),
            day: None,
        }),
        volume: Some("56".into()),
        issue: Some("17".into()),
        page: Some("2546-2549".into()),
        publisher: Some("Example Press".into()),
        doi: Some("10.1002/(sici)1521-3773(19980420)37:7<940::aid-x>3.0.co;2-9".into()),
        pmid: Some("12345678".into()),
        ..Default::default()
    });
    let b = Paper::new(Biblio {
        csl_type: Some("book".into()),
        title: "核酸医薬の肝臓送達".into(),
        authors: vec![author("久我", "太郎")],
        issued: Some(IssuedDate {
            year: 2024,
            month: None,
            day: None,
        }),
        publisher: Some("架空出版".into()),
        doi: Some("10.1234/a_b--c.1".into()),
        ..Default::default()
    });
    for format in ExportFormat::ALL {
        let text = citation::export(&[&a, &b], format);
        let got = parse(&text);
        assert_eq!(got, [a.biblio.clone(), b.biblio.clone()], "{text}");
    }
}

#[test]
fn bibtex_from_other_software() {
    let items = parse(
        r#"
連絡先 someone@example.com は読み飛ばす
@comment{jabref-meta: databaseType:bibtex;}
@preamble{"\newcommand{\x}{y}"}
@string{jie = "Journal of " # {Internal Examples}}

% Zotero
@article{muller_delivery_2020,
	title = {Delivery of {siRNA} in {Fe}\textsubscript{3}{O}\textsubscript{4} \textit{in vivo}},
	volume = {56},
	copyright = {http://example.com/license},
	issn = {1234-5678},
	url = {https://pubs.example.org/doi/10.9999/wrong?ref=pdf},
	doi = {10.1234/A\_b.1},
	language = {en},
	number = {17},
	urldate = {2024-01-02},
	journal = jie,
	author = {Müller, Anna and {Example Consortium} and Sm{\'{\i}}th, Jr., John and others},
	month = mar,
	year = {2020},
	note = {PMID: 12345678},
	pages = {2546--2549},
}

% Mendeley
@article{Ono2019,
abstract = {We found a 5{\%} increase {\textless}10 nm.},
author = {Ono, Yui and Sato, Ken},
file = {:C$\backslash$:/Users/x/paper.pdf:pdf},
mendeley-groups = {RNA/siRNA},
title = {{A title in double braces}},
url = {https://doi.org/10.1234/ono%282019%29},
year = {2019}
}
@InProceedings(conf1, title = "Quoted {"}title{"}", author = "Jan van der Berg
  and Ada Lovelace", booktitle = "Proc. Examples", year = 2018, month = 7)
@phdthesis{t, title={Thesis}, author={山田 太郎 and 佐藤花子}, school={架空大学}, date={2017-02-03}}
@misc{p, title={A preprint}, year={2021}, howpublished={\url{https://example.org}}}
"#,
    );
    let [z, m, c, t, p] = &items[..] else {
        panic!("{items:#?}")
    };
    assert_eq!(z.title, "Delivery of siRNA in Fe3O4 in vivo");
    assert_eq!(
        z.container_title.as_deref(),
        Some("Journal of Internal Examples")
    );
    assert_eq!(
        names(z),
        ["Müller|Anna", "[Example Consortium]", "Smíth|John"]
    );
    assert_eq!(ymd(z), (2020, Some(3), None));
    assert_eq!(z.doi.as_deref(), Some("10.1234/a_b.1"));
    assert_eq!(z.pmid.as_deref(), Some("12345678"));
    assert_eq!(z.page.as_deref(), Some("2546-2549"));

    assert_eq!(m.title, "A title in double braces");
    assert_eq!(m.doi.as_deref(), Some("10.1234/ono(2019)"));
    assert_eq!(
        m.abstract_text.as_deref(),
        Some("We found a 5% increase <10 nm.")
    );

    assert_eq!(c.title, "Quoted \"title\"");
    assert_eq!(c.csl_type.as_deref(), Some("paper-conference"));
    assert_eq!(names(c), ["van der Berg|Jan", "Lovelace|Ada"]);
    assert_eq!(ymd(c), (2018, Some(7), None));

    assert_eq!(names(t), ["山田|太郎", "[佐藤花子]"]);
    assert_eq!(t.publisher.as_deref(), Some("架空大学"));
    assert_eq!(ymd(t), (2017, Some(2), Some(3)));

    assert_eq!(p.csl_type.as_deref(), Some("article"));
    assert_eq!(p.container_title, None);
}

/// 1件が壊れていても、前後の文献は読める。
#[test]
fn broken_entries_are_reported() {
    let r = references::parse(
        "@article{a, title={First}, year=2020}\n\
         @article{b, title={Unclosed, year=2020}\n\
         @article{c, title={Third}}\n\
         @article{d, author={No Title}}\n"
            .as_bytes(),
    )
    .unwrap();
    let titles: Vec<_> = r.items.iter().map(|i| i.biblio.title.as_str()).collect();
    assert_eq!(titles, ["First", "Third"]);
    assert_eq!(r.problems.len(), 2, "{:?}", r.problems);
    assert!(r.problems[0].contains('2') && r.problems[0].contains('b'));

    for text in ["", "ただの文章です。", "{\"items\": []}", "[1, 2"] {
        assert!(references::parse(text.as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn ris_from_other_software() {
    // EndNote（BOM付き）、Zotero、出版社のサイトの形を混ぜている。3件目の後にERがない
    let items = parse(
        "\u{feff}TY  - JOUR\r\nAU  - Müller, Anna\r\nAU  - Smith, John, Jr.\r\n\
         AU  - Example Consortium,\r\nPY  - 2020\r\nDA  - 2020/03/05/\r\n\
         TI  - siRNA delivery\r\nT2  - Journal of Internal Examples\r\nJ2  - J. Intern. Ex.\r\n\
         SP  - 2546\r\nEP  - 2549\r\nVL  - 56\r\nIS  - 17\r\nDO  - 10.1234/x\r\n\
         AN  - WOS:000123\r\nAB  - First line\r\nsecond line.\r\n\r\nER  - \r\n\r\n\
         TY  - CHAP\r\nT1  - A chapter\r\nA1  - Ono, Yui\r\nBT  - A book\r\nY1  - 2019///\r\n\
         SP  - 10-20\r\nUR  - https://doi.org/10.1234/chap\r\nER  -\r\n\
         TY  - JOUR\r\nTI  - From PubMed\r\nJF  - J. Ex.\r\nDP  - NLM\r\nAN  - 12345678\r\n\
         TY  - BOOK\r\nTI  - Last\r\nAN  - 7654321\r\nER  - \r\n",
    );
    let [a, c, p, b] = &items[..] else {
        panic!("{items:#?}")
    };
    assert_eq!(
        names(a),
        ["Müller|Anna", "Smith|John", "[Example Consortium]"]
    );
    assert_eq!(ymd(a), (2020, Some(3), Some(5)));
    assert_eq!(a.container_title_short.as_deref(), Some("J. Intern. Ex."));
    assert_eq!(a.page.as_deref(), Some("2546-2549"));
    assert_eq!(a.abstract_text.as_deref(), Some("First line second line."));
    assert_eq!(a.pmid, None);

    assert_eq!(c.csl_type.as_deref(), Some("chapter"));
    assert_eq!(c.container_title.as_deref(), Some("A book"));
    assert_eq!(c.page.as_deref(), Some("10-20"));
    assert_eq!(c.doi.as_deref(), Some("10.1234/chap"));

    assert_eq!(p.pmid.as_deref(), Some("12345678"));
    assert_eq!(p.container_title.as_deref(), Some("J. Ex."));
    // どのデータベースの番号か分からなければ、PMIDとみなさない
    assert_eq!((b.title.as_str(), &b.pmid), ("Last", &None));
}

#[test]
fn csl_json_from_zotero() {
    let items = parse(
        r#"[{"id":"http://zotero.org/users/1/items/A","type":"article-journal",
        "title":"Role of <i>N</i>-acetyl &amp; H<sub>2</sub>O","container-title":"Journal","volume":56,
        "author":[{"family":"Berg","given":"Jan","non-dropping-particle":"van der"},{"literal":"WHO"}],
        "issued":{"date-parts":[["2020",3,"5"]]},"DOI":"10.1234/X","note":"PMID: 123"},
        {"id":2,"title":"Raw date","issued":{"raw":"2019-04"}}]"#,
    );
    assert_eq!(items[0].title, "Role of N-acetyl & H2O");
    assert_eq!(items[0].volume.as_deref(), Some("56"));
    assert_eq!(names(&items[0]), ["van der Berg|Jan", "[WHO]"]);
    assert_eq!(ymd(&items[0]), (2020, Some(3), Some(5)));
    assert_eq!(items[0].doi.as_deref(), Some("10.1234/x"));
    assert_eq!(items[0].pmid.as_deref(), Some("123"));
    assert_eq!(ymd(&items[1]), (2019, Some(4), None));
}

#[test]
fn other_encodings() {
    let text = "TY  - JOUR\r\nTI  - 核酸医薬のはなし\r\nAU  - 久我, 太郎\r\nER  - \r\n";
    let sjis = encoding_rs::SHIFT_JIS.encode(text).0;
    let utf16: Vec<u8> = "\u{feff}"
        .encode_utf16()
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    for data in [&sjis[..], &utf16] {
        let r = references::parse(data).unwrap();
        assert_eq!(r.items[0].biblio.title, "核酸医薬のはなし");
        assert_eq!(names(&r.items[0].biblio), ["久我|太郎"]);
    }
    let latin = "@article{a, title={Etude}, author={Lef\u{e8}vre, Ren\u{e9}e}}";
    let latin: Vec<u8> = latin.chars().map(|c| c as u8).collect();
    let r = references::parse(&latin).unwrap();
    assert_eq!(names(&r.items[0].biblio), ["Lefèvre|Renée"]);
}

async fn library() -> Library {
    let s: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(s.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(s, sync, cache, Uuid::new_v4()).await;
    opened.unwrap().0
}

fn list(lib: &Library, search: &str) -> usize {
    let q = ListQuery {
        search: search.into(),
        ..Default::default()
    };
    lib.list(&q).unwrap().len()
}

#[tokio::test]
async fn importing_twice_adds_nothing() {
    let lib = library().await;
    // DOIのない文献と、ファイルの中での重複（書き方の違う題名）を含む
    let file = br#"
        @article{a, title={With DOI}, doi={10.1234/a}, author={Ono, Yui}, year=2020}
        @book{b, title={An {Old} Book}, author={Sato, Ken}, year=1980}
        @book{c, title={An old book.}, author={Sato, K.}, year=1980}
        @article{d, title={Editorial}, author={Ono, Yui}, year=2020}
        @article{e, title={Editorial}, author={Sato, Ken}, year=2020}
        @article{f, title={Editorial}, author={Ono, Yui}, year=2021}"#;
    let r = lib.import_references(file, None).await.unwrap();
    assert_eq!((r.added, r.known, r.fillable.len()), (5, 1, 0));
    assert_eq!(list(&lib, ""), 5);
    assert_eq!(list(&lib, "old book"), 1);
    let r = lib.import_references(file, None).await.unwrap();
    assert_eq!((r.added, r.known), (0, 6));
    assert_eq!(list(&lib, ""), 5);
    // 同じ題名でも、DOIが違えば別の論文
    let other = b"@article{x, title={With DOI}, doi={10.1234/b}, author={Ono, Yui}, year=2020}";
    assert_eq!(lib.import_references(other, None).await.unwrap().added, 1);
}

#[tokio::test]
async fn known_papers_are_filled_only_on_request() {
    let lib = library().await;
    let first = b"@article{a, title={My title}, author={Ono, Yui}, year=2020}";
    lib.import_references(first, None).await.unwrap();
    let more = b"TY  - JOUR\nTI  - My Title\nAU  - Ono, Y.\nPY  - 2020\nVL  - 5\nDO  - 10.1234/a\nER  - \n";
    let r = lib.import_references(more, None).await.unwrap();
    assert_eq!((r.added, r.known, r.fillable.len()), (0, 1, 1));
    // 言語を変えるテストは別のファイルにあるので、ここでは件数だけを見る
    assert_eq!(r.fillable[0].fields.len(), 2);
    assert!(r.fillable[0].fields.contains(&"DOI".to_owned()));
    let id = r.fillable[0].paper_id;
    let paper = |id| {
        let lib = &lib;
        async move { lib.repository().paper(id).await.unwrap() }
    };
    assert_eq!(paper(id).await.biblio.volume, None);

    assert_eq!(lib.fill_references(r.fillable).await.unwrap(), 1);
    let b = paper(id).await.biblio;
    assert_eq!(b.volume.as_deref(), Some("5"));
    assert_eq!(b.doi.as_deref(), Some("10.1234/a"));
    assert_eq!(
        (b.title.as_str(), names(&b)),
        ("My title", vec!["Ono|Yui".into()])
    );

    // ゴミ箱の論文は、登録し直さず、変えもしない
    lib.trash(id).await.unwrap();
    let again = b"@article{a, title={My title}, doi={10.1234/a}, publisher={New}}";
    let r = lib.import_references(again, None).await.unwrap();
    assert_eq!((r.added, r.known, r.fillable.len()), (0, 1, 0));
    let q = ListQuery {
        scope: Scope::Trash,
        ..Default::default()
    };
    assert_eq!(lib.list(&q).unwrap().len(), 1);
}

/// PDFとコレクションを、新しい論文には自動で、登録済みの論文には望んだときだけ付ける。
#[tokio::test]
async fn pdfs_and_groups_come_with_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str| std::fs::write(dir.path().join(name), format!("%PDF-1.4 {name}"));
    write("a.pdf").unwrap();
    write("si.pdf").unwrap();
    let lib = library().await;
    let known = b"@article{k, title={Known}}";
    lib.import_references(known, None).await.unwrap();

    let file = br#"
        @article{a, title={New paper}, year=2020, mendeley-groups={RNA/siRNA,Delivery},
            file={Main:a.pdf:application/pdf;SI:si.pdf:application/pdf;:gone.pdf:PDF}}
        @article{b, title={Another}, year=2021, mendeley-groups={RNA/siRNA}}
        @article{c, title={Known}, mendeley-groups={Other}, file={:a.pdf:PDF}}"#;
    let r = lib.import_references(file, Some(dir.path())).await.unwrap();
    assert_eq!((r.added, r.known, r.problems.len()), (2, 1, 0));
    let lost: Vec<_> = r.missing.iter().map(|m| (&*m.title, &*m.path)).collect();
    assert_eq!(lost, [("New paper", "gone.pdf")]);
    assert_eq!((r.pdfs.len(), r.fillable.len()), (2, 1));
    assert_eq!(r.fillable[0].fields, ["PDF"]);

    for p in &r.pdfs {
        lib.attach_pdf(p).await.unwrap();
    }
    let paper = lib.repository().paper(r.pdfs[0].paper_id).await.unwrap();
    let roles: Vec<_> = paper.active_files().map(|f| f.role).collect();
    assert_eq!(roles, [FileRole::Main, FileRole::Supporting]);
    assert_eq!(paper.biblio.title, "New paper");
    let labels = lib.repository().labels().await.unwrap();
    let paths: Vec<_> = paper.label_ids.iter().map(|l| labels.path(*l)).collect();
    assert_eq!(paths, [Some("RNA/siRNA".into()), Some("Delivery".into())]);
    // 登録済みの論文のコレクションは、ラベルにしない
    assert_eq!(labels.labels.len(), 3);

    let known = &r.fillable[0];
    assert_eq!(
        lib.repository()
            .paper(known.paper_id)
            .await
            .unwrap()
            .files
            .len(),
        0
    );
    lib.attach_pdf(&known.pdfs[0]).await.unwrap();
    // もう一度読んでも、PDFは増えない
    let r = lib.import_references(file, Some(dir.path())).await.unwrap();
    assert_eq!((r.added, r.pdfs.len(), r.fillable.len()), (0, 0, 0));
    assert_eq!(r.missing, []);
}

#[test]
fn keywords_and_memos() {
    let read = |s: &str| {
        let mut r = references::parse(s.as_bytes()).unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let item = r.items.remove(0);
        (item.biblio.keywords, item.memo)
    };
    let (keywords, memo) = read(
        "@article{a, title={T}, keywords={siRNA, 2,3-butanediol,Lipid},\n note={Publisher: ACS},\n \
         annote={First line\n continues \\& ends.\n\nSecond.}}",
    );
    assert_eq!(keywords, ["siRNA", "2,3-butanediol", "Lipid"]);
    assert_eq!(memo, "First line continues & ends.\nSecond.");

    let (keywords, memo) = read(
        "TY  - JOUR\nTI  - T\nKW  - RNA, Small Interfering\nLipids\nKW  - Lipids\n\
         N1  - <div><h1>Check</h1><p>A &amp; B</p></div>\nN1  - Journal Article\nEngland\n\
         RN  - Mine\nER  - \n",
    );
    assert_eq!(keywords, ["RNA, Small Interfering", "Lipids"]);
    assert_eq!(memo, "Check\nA & B\n\nMine");

    let (keywords, memo) = read(r#"[{"type":"book","title":"T","keyword":"a, b","annote":"M"}]"#);
    assert_eq!(keywords, ["a", "b"]);
    assert_eq!(memo, "M");
}

#[tokio::test]
async fn memos_are_kept_and_offered_for_known_papers() {
    let lib = library().await;
    let first = "@article{a, title={One}, year=2020, annote={From file}}";
    lib.import_references(first.as_bytes(), None).await.unwrap();
    let id = lib.list(&Default::default()).unwrap()[0].id;
    let paper = lib.repository().paper(id).await.unwrap();
    assert_eq!(paper.memo(), "From file");

    // 手で書いたメモは変えない。消したメモは、選んだときだけ戻る
    lib.set_memo(id, "手書き").await.unwrap();
    let r = lib.import_references(first.as_bytes(), None).await.unwrap();
    assert_eq!((r.known, r.fillable.len()), (1, 0));
    lib.set_memo(id, " ").await.unwrap();
    let r = lib.import_references(first.as_bytes(), None).await.unwrap();
    lib.fill_references(r.fillable).await.unwrap();
    assert_eq!(
        lib.repository().paper(id).await.unwrap().memo(),
        "From file"
    );
}
