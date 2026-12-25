use super::{HttpClient, non_empty};
use crate::{
    Error, Result,
    model::{Author, Biblio, IssuedDate},
};
use roxmltree::{Document, Node, ParsingOptions};

pub async fn fetch(http: &dyn HttpClient, pmid: &str) -> Result<Biblio> {
    // AbstractはXML形式でしか得られない
    let url = format!(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?db=pubmed&retmode=xml&tool=PaperMagi&id={pmid}"
    );
    parse(&http.get(&url).await?, pmid)
}

fn find<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.descendants().find(|d| d.has_tag_name(name))
}

/// `<i>` などの子要素の中も含めた文字列。
fn text(n: Node) -> Option<String> {
    let s: String = n
        .descendants()
        .filter(|d| d.is_text())
        .filter_map(|d| d.text())
        .collect();
    non_empty(s.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn month(s: &str) -> Option<u32> {
    const NAMES: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    s.parse().ok().or_else(|| {
        let head = s.get(..3)?.to_lowercase();
        NAMES.iter().position(|m| *m == head).map(|i| i as u32 + 1)
    })
}

pub fn parse(xml: &str, pmid: &str) -> Result<Biblio> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = Document::parse_with_options(xml, options)
        .map_err(|e| Error::MetadataParse(e.to_string()))?;
    let citation = find(doc.root(), "MedlineCitation")
        .ok_or_else(|| Error::MetadataNotFound(format!("PMID {pmid}")))?;
    let article =
        find(citation, "Article").ok_or_else(|| Error::MetadataParse("Article".into()))?;
    let get = |name: &str| find(article, name).and_then(text);

    let authors = article
        .descendants()
        .filter(|n| n.has_tag_name("Author"))
        .map(|n| {
            let field = |name| find(n, name).and_then(text);
            Author {
                family: field("LastName"),
                given: field("ForeName").or_else(|| field("Initials")),
                literal: field("CollectiveName"),
            }
        })
        .collect();

    let issued = find(article, "PubDate").and_then(|d| {
        let field = |name| find(d, name).and_then(text);
        // 「2020 Jan-Feb」のように1つの文字列で入っていることもある
        let year = field("Year").or_else(|| field("MedlineDate")?.get(..4).map(str::to_owned))?;
        Some(IssuedDate {
            year: year.parse().ok()?,
            month: field("Month").and_then(|m| month(&m)),
            day: field("Day").and_then(|d| d.parse().ok()),
        })
    });

    let sections: Vec<String> = article
        .descendants()
        .filter(|n| n.has_tag_name("AbstractText"))
        .filter_map(|n| {
            let body = text(n)?;
            Some(match n.attribute("Label") {
                Some(label) => format!("{label}: {body}"),
                None => body,
            })
        })
        .collect();

    let keywords = doc
        .descendants()
        .filter(|n| n.has_tag_name("Keyword"))
        .filter_map(text)
        .collect();

    // 参考文献の一覧にもArticleIdがあるので、論文自身の分だけを見る
    let doi = doc
        .descendants()
        .filter(|n| n.has_tag_name("ArticleId") && n.attribute("IdType") == Some("doi"))
        .find(|n| !n.ancestors().any(|a| a.has_tag_name("Reference")))
        .and_then(text)
        .map(|d| d.to_lowercase());

    let journal = |name| {
        find(article, "Journal")
            .and_then(|j| find(j, name))
            .and_then(text)
    };

    Ok(Biblio {
        csl_type: Some("article-journal".into()),
        title: get("ArticleTitle")
            .map(|t| t.trim_end_matches('.').to_owned())
            .ok_or_else(|| Error::MetadataParse("title".into()))?,
        authors,
        container_title: journal("Title"),
        container_title_short: journal("ISOAbbreviation"),
        issued,
        volume: get("Volume"),
        issue: get("Issue"),
        page: get("MedlinePgn"),
        publisher: None,
        doi,
        pmid: Some(pmid.to_owned()),
        abstract_text: non_empty(sections.join("\n")),
        keywords,
        retraction: None,
        extra: Default::default(),
    })
}
