//! 応答の例は、各APIの公開仕様の形に合わせて手で作ったもの。実際の通信はしない。

use async_trait::async_trait;
use papermagi_core::{
    Error, Result,
    identifiers::Identifier,
    metadata::{self, HttpClient, crossref, pubmed, semantic_scholar},
};

const CROSSREF: &str = r#"{"status":"ok","message":{"type":"journal-article","DOI":"10.1234/ABC",
 "title":["Delivery of <i>N</i>-acetyl siRNA &amp; more"],"container-title":["Example Journal"],"short-container-title":["Ex. J."],
 "author":[{"given":"Taro","family":"Yamada"},{"name":"Example Consortium"}],
 "issued":{"date-parts":[[2024,3]]},"volume":"012","issue":"4","page":"1-9"}}"#;
const S2: &str = r#"{"title":"Other title","abstract":"From S2.","year":2024,"publicationDate":"2024-03-05",
 "venue":"EJ","authors":[{"name":"Taro Yamada"}],"externalIds":{"DOI":"10.1234/ABC","PubMed":"123"}}"#;
const PUBMED: &str = r#"<?xml version="1.0"?>
<!DOCTYPE PubmedArticleSet PUBLIC "-//NLM//DTD PubMedArticle//EN" "https://dtd.nlm.nih.gov/x.dtd">
<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><Journal><JournalIssue>
<Volume>7</Volume><Issue>2</Issue><PubDate><Year>2020</Year><Month>Jan</Month></PubDate></JournalIssue>
<Title>Journal of Examples</Title><ISOAbbreviation>J Ex</ISOAbbreviation></Journal><ArticleTitle>Role of <i>TP53</i> in cells.</ArticleTitle>
<Pagination><MedlinePgn>10-20</MedlinePgn></Pagination>
<Abstract><AbstractText Label="METHODS">We did.</AbstractText><AbstractText Label="RESULTS">It worked.</AbstractText></Abstract>
<AuthorList><Author><LastName>Sato</LastName><ForeName>Hanako</ForeName></Author></AuthorList></Article></MedlineCitation>
<PubmedData><ReferenceList><Reference><ArticleIdList><ArticleId IdType="doi">10.9/ref</ArticleId></ArticleIdList></Reference></ReferenceList>
<ArticleIdList><ArticleId IdType="doi">10.1234/OWN</ArticleId></ArticleIdList></PubmedData></PubmedArticle></PubmedArticleSet>"#;

struct Fake {
    crossref: Option<&'static str>,
}

#[async_trait]
impl HttpClient for Fake {
    async fn get(&self, url: &str) -> Result<String> {
        let body = if url.contains("crossref") {
            self.crossref
        } else {
            Some(S2)
        };
        body.map(str::to_owned)
            .ok_or_else(|| Error::MetadataNotFound(url.into()))
    }
}

#[test]
fn parses_crossref() {
    let b = crossref::parse(CROSSREF).unwrap();
    assert_eq!(b.title, "Delivery of N-acetyl siRNA & more");
    assert_eq!(b.doi.as_deref(), Some("10.1234/abc"));
    assert_eq!(b.volume.as_deref(), Some("012"));
    assert_eq!(b.csl_type.as_deref(), Some("article-journal"));
    assert_eq!(b.container_title_short.as_deref(), Some("Ex. J."));
    assert_eq!(b.authors[1].display(), "Example Consortium");
    assert_eq!(b.issued.unwrap().month, Some(3));
}

#[test]
fn crossref_date_is_completed_from_same_year() {
    let day = |print: &str| {
        let body = format!(
            r#"{{"message":{{"title":["T"],"issued":{{"date-parts":[[2020]]}},
             "created":{{"date-parts":[[2020,1,9]]}},
             "journal-issue":{{"published-print":{{"date-parts":[{print}]}}}}}}}}"#
        );
        let d = crossref::parse(&body).unwrap().issued.unwrap();
        (d.year, d.month, d.day)
    };
    assert_eq!(day("[2020,2,27]"), (2020, Some(2), Some(27)));
    // 年が違う日付は混ぜない。登録日（created）も出版日としては使わない
    assert_eq!(day("[2021,1,5]"), (2020, None, None));
}

#[test]
fn parses_pubmed() {
    let b = pubmed::parse(PUBMED, "123").unwrap();
    assert_eq!(b.title, "Role of TP53 in cells");
    assert_eq!(b.container_title_short.as_deref(), Some("J Ex"));
    assert_eq!(b.doi.as_deref(), Some("10.1234/own"));
    assert_eq!(
        b.abstract_text.as_deref(),
        Some("METHODS: We did.\nRESULTS: It worked.")
    );
    assert_eq!(
        (b.issued.unwrap().year, b.issued.unwrap().month),
        (2020, Some(1))
    );
    assert!(matches!(
        pubmed::parse("<PubmedArticleSet/>", "1"),
        Err(Error::MetadataNotFound(_))
    ));
}

#[test]
fn parses_semantic_scholar() {
    let b = semantic_scholar::parse(S2).unwrap();
    assert_eq!(b.issued.unwrap().day, Some(5));
    assert_eq!(b.pmid.as_deref(), Some("123"));
}

#[tokio::test]
async fn fills_missing_abstract_and_falls_back() {
    let id = Identifier::Doi("10.1234/abc".into());
    let b = metadata::fetch(
        &Fake {
            crossref: Some(CROSSREF),
        },
        &id,
    )
    .await
    .unwrap();
    assert!(b.title.starts_with("Delivery"));
    assert_eq!(b.abstract_text.as_deref(), Some("From S2."));
    let b = metadata::fetch(&Fake { crossref: None }, &id)
        .await
        .unwrap();
    assert_eq!(b.title, "Other title");
}

/// URLの一部と、応答の組。
struct Routes(Vec<(&'static str, Result<String>)>, Vec<u8>);

#[async_trait]
impl HttpClient for Routes {
    async fn get(&self, url: &str) -> Result<String> {
        let found = self.0.iter().find(|(part, _)| url.contains(part));
        match found {
            Some((_, Ok(body))) => Ok(body.clone()),
            Some((_, Err(_))) => Err(Error::Http("offline".into())),
            None => Err(Error::MetadataNotFound(url.into())),
        }
    }

    async fn get_file(&self, url: &str) -> Result<Vec<u8>> {
        if url.contains("blocked") {
            return Err(Error::Http("HTTP 403".into()));
        }
        Ok(self.1.clone())
    }
}

fn update(kind: &str, doi: &str, year: i32) -> String {
    format!(
        r#"{{"DOI":"{doi}","type":"{kind}","updated":{{"date-parts":[[{year},2,6]],"timestamp":{year}}}}}"#
    )
}

fn message(updates: &[String]) -> String {
    format!(
        r#"{{"message":{{"title":["T"],"updated-by":[{}]}}}}"#,
        updates.join(",")
    )
}

#[test]
fn finds_a_retraction_among_updates() {
    let of = |updates: &[String]| crossref::parse(&message(updates)).unwrap().retraction;
    let retracted = of(&[
        update("retraction", "10.1234/N2", 2012),
        update("correction", "10.1234/c", 2004),
        update("retraction", "10.1234/N1", 2010),
    ])
    .unwrap();
    // 同じ論文に2つあれば、最初の日付を使う
    assert_eq!(retracted.doi.as_deref(), Some("10.1234/n1"));
    assert_eq!(retracted.date.unwrap().year, 2010);
    assert_eq!(of(&[update("correction", "10.1234/c", 2004)]), None);
    assert_eq!(
        of(&[update("expression_of_concern", "10.1234/c", 2004)]),
        None
    );
    let back = [
        update("retraction", "10.1234/a", 2010),
        update("reinstatement", "10.1234/b", 2011),
    ];
    assert_eq!(of(&back), None);
}

fn location(url: &str, version: &str, open: bool) -> String {
    format!(
        r#"{{"is_oa":{open},"pdf_url":"{url}","landing_page_url":"https://page.test/","version":"{version}"}}"#
    )
}

fn openalex(locations: &[String], pmcid: &str) -> (&'static str, Result<String>) {
    let body = format!(
        r#"{{"ids":{{{pmcid}}},"best_oa_location":{},"locations":[{}]}}"#,
        locations[0],
        locations.join(",")
    );
    ("api.openalex.org", Ok(body))
}

#[tokio::test]
async fn open_pdfs_are_tried_in_order() {
    use metadata::open_access::{Version, find};
    let locations = [
        location("https://arxiv.org/pdf/1", "submittedVersion", true),
        location("https://a.test/unknown.pdf", "submittedVersion", true),
        location("https://a.test/closed.pdf", "publishedVersion", false),
        location("https://a.test/final.pdf", "publishedVersion", true),
        location("javascript:alert(1)", "publishedVersion", true),
    ];
    let id = r#""pmcid":"https://www.ncbi.nlm.nih.gov/pmc/articles/123""#;
    let list = "<Prefix>PMC123.</Prefix><CommonPrefixes><Prefix>PMC123.1/</Prefix></CommonPrefixes>\
                <CommonPrefixes><Prefix>PMC123.10/</Prefix></CommonPrefixes>";
    let http = Routes(
        vec![openalex(&locations, id), ("pmc-oa", Ok(list.into()))],
        vec![],
    );
    let found = find(&http, "10.1234/abc").await.unwrap();
    let urls: Vec<_> = found.pdfs.iter().map(|p| p.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://pmc-oa-opendata.s3.amazonaws.com/PMC123.10/PMC123.10.pdf",
            "https://a.test/final.pdf",
            "https://arxiv.org/pdf/1",
            "https://a.test/unknown.pdf"
        ]
    );
    assert_eq!(found.pdfs[3].version, Version::Submitted);
    // 大学の倉庫のPDFは、出版社のものかもしれないので、査読前とは言わない
    let preprints: Vec<_> = found.pdfs.iter().map(|p| p.preprint).collect();
    assert_eq!(preprints, [false, false, true, false]);

    // どこにもなければ空、つながらなければエラー
    let found = find(&Routes(vec![], vec![]), "10.1234/abc").await.unwrap();
    assert!(found.pdfs.is_empty() && found.page.is_none());
    let offline = Err(Error::Http(String::new()));
    let http = Routes(vec![("api.openalex.org", offline)], vec![]);
    assert!(find(&http, "10.1234/abc").await.is_err());
}

async fn library() -> papermagi_core::library::Library {
    use papermagi_core::{
        cache::Cache, storage::memory::MemoryBackend, sync::FolderSyncCoordinator,
    };
    use std::sync::Arc;
    let storage = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let opened = papermagi_core::library::Library::open(
        storage,
        sync,
        Cache::in_memory().unwrap(),
        uuid::Uuid::now_v7(),
    );
    opened.await.unwrap().0
}

fn crossref_paper(doi: &str, title: &str) -> String {
    format!(r#"{{"message":{{"DOI":"{doi}","title":["{title}"],"abstract":"A"}}}}"#)
}

#[tokio::test]
async fn retractions_are_checked_once_a_week() {
    use papermagi_core::cache::{ListQuery, Scope};
    let lib = library().await;
    let work = Routes(
        vec![("/works/", Ok(crossref_paper("10.1234/abc", "T")))],
        vec![],
    );
    let id = Identifier::Doi("10.1234/abc".into());
    let paper = lib.add_by_identifier(&work, &id).await.unwrap().unwrap();
    assert_eq!(lib.counts().unwrap().retracted, 0);

    let offline = Routes(vec![("filter=", Err(Error::Http(String::new())))], vec![]);
    assert!(lib.check_retractions(&offline).await.is_err());

    // 失敗したときは、次にもう一度調べる
    let item = format!(
        r#"{{"message":{{"items":[{{"DOI":"10.1234/ABC","updated-by":[{}]}}]}}}}"#,
        update("retraction", "10.1234/n", 2010)
    );
    let http = Routes(vec![("filter=doi:10.1234/abc&", Ok(item))], vec![]);
    let checked = lib.check_retractions(&http).await.unwrap();
    assert_eq!((checked.found, checked.more), (1, false));
    assert_eq!(lib.counts().unwrap().retracted, 1);
    let rows = lib.list(&ListQuery {
        scope: Scope::Retracted,
        ..Default::default()
    });
    assert!(rows.unwrap()[0].is_retracted);
    let saved = lib.repository().paper(paper.id).await.unwrap();
    assert_eq!(saved.biblio.retraction.unwrap().date.unwrap().year, 2010);

    // 調べたばかりなので、通信しない
    let checked = lib.check_retractions(&offline).await.unwrap();
    assert_eq!((checked.found, checked.more), (0, false));
}

#[tokio::test]
async fn open_pdf_is_attached_or_linked() {
    let pdf = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/paper.pdf"
    ))
    .unwrap();
    let lib = library().await;
    let add = async |doi: &'static str| {
        let work = Routes(vec![("/works/", Ok(crossref_paper(doi, doi)))], vec![]);
        let id = Identifier::Doi(doi.into());
        lib.add_by_identifier(&work, &id).await.unwrap().unwrap().id
    };
    let a = add("10.1234/a").await;
    let pre = location("https://arxiv.org/pdf/1", "submittedVersion", true);
    let blocked = location("https://blocked.test/a.pdf", "publishedVersion", true);
    let http = Routes(vec![openalex(&[blocked.clone(), pre], "")], pdf.clone());
    let out = lib.find_open_pdfs(&http, &[a]).await.unwrap();
    assert_eq!((out.added, out.preprints, out.links.len()), (1, 1, 0));
    // すでにあれば探さない
    let out = lib.find_open_pdfs(&http, &[a]).await.unwrap();
    assert_eq!(out, Default::default());

    let (b, c) = (add("10.1234/b").await, add("10.1234/c").await);
    let http = Routes(vec![openalex(&[blocked], "")], pdf);
    let out = lib.find_open_pdfs(&http, &[b]).await.unwrap();
    assert_eq!(out.links[0].url, "https://page.test/");
    // PDFではないもの（ログイン画面など）は、追加しない
    let page = location("https://a.test/login", "publishedVersion", true);
    let http = Routes(vec![openalex(&[page], "")], b"<html>".to_vec());
    let out = lib.find_open_pdfs(&http, &[c]).await.unwrap();
    assert_eq!((out.added, out.links.len()), (0, 1));
}

#[test]
fn a_different_document_is_recognized() {
    use metadata::open_access::matches_title;
    let title = "Cationic polymer: positively charged molecule with improved RNA affinity";
    let page = |s: &str| vec![s.to_owned()];
    // 行末で切れた語や、合字の違いがあってもよい
    let same =
        "Cationic polymer: posi-\ntively charged molecule\nwith improved RNA a\u{fb03}nity";
    assert!(matches_title(title, &page(same)));
    assert!(!matches_title(
        title,
        &page("Annual report of the society 2020. Members and charged fees")
    ));
    assert!(matches_title(title, &[]));
}

#[tokio::test]
async fn cited_papers_are_searched_and_checked() {
    use papermagi_core::cited::find;
    let items = r#"{"message":{"items":[
        {"DOI":"10.1/flat","title":["Flat Minima"],"author":[{"family":"Hochreiter"}],
         "issued":{"date-parts":[[1997]]},"volume":"9","page":"1-42"},
        {"DOI":"10.1/LSTM","title":["Long Short-Term Memory"],"author":[{"family":"Hochreiter"}],
         "issued":{"date-parts":[[1997]]},"volume":"9","page":"1735-1780"}]}}"#;
    let http = Routes(vec![("query.bibliographic", Ok(items.into()))], vec![]);
    let text = "Sepp Hochreiter. Long short-term memory. Neural computation, 9(8):1735–1780, 1997.";
    let found = find(&http, text).await.unwrap().unwrap();
    assert_eq!(found.doi.as_deref(), Some("10.1/lstm"));
    let other = "Hinton, G. Something else entirely. Science 1, 2 (2006).";
    assert!(find(&http, other).await.unwrap().is_none());
}

#[tokio::test]
async fn cited_papers_in_the_library_need_no_network() {
    use papermagi_core::{
        cache::Cache, library::Library, storage::memory::MemoryBackend, sync::FolderSyncCoordinator,
    };
    use std::sync::Arc;
    let storage = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let lib = Library::open(storage, sync, cache, uuid::Uuid::new_v4()).await;
    let lib = lib.unwrap().0;
    let ris =
        "TY  - JOUR\nTI  - Long Short-Term Memory\nAU  - Hochreiter, Sepp\nPY  - 1997\nER  - \n";
    lib.import_references(ris.as_bytes(), None).await.unwrap();
    let offline = Routes(vec![("", Err(Error::Http("offline".into())))], vec![]);
    let text = "Sepp Hochreiter. Long short-term memory. Neural computation, 9(8):1735–1780, 1997.";
    let found = lib.find_cited(&offline, text, None).await.unwrap();
    let paper = found.paper.unwrap();
    assert_eq!(paper.biblio.title, "Long Short-Term Memory");
    lib.trash(paper.id).await.unwrap();
    assert!(lib.find_cited(&offline, text, None).await.is_err());
    let again = lib.find_cited(&offline, text, Some(paper.biblio)).await;
    let again = again.unwrap();
    assert!(again.paper.is_none() && again.biblio.is_some());
}
