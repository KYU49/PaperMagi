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
