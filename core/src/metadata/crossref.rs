use super::{HttpClient, encode, non_empty, parse_json, plain_text};
use crate::{
    Error, Result,
    model::{Author, Biblio, IssuedDate},
};
use serde_json::Value;

pub async fn fetch(http: &dyn HttpClient, doi: &str) -> Result<Biblio> {
    parse(
        &http
            .get(&format!("https://api.crossref.org/works/{}", encode(doi)))
            .await?,
    )
}

pub fn parse(body: &str) -> Result<Biblio> {
    let json = parse_json(body)?;
    let m = json
        .get("message")
        .ok_or_else(|| Error::MetadataParse("message".into()))?;
    let text = |key: &str| m[key].as_str().and_then(non_empty);
    let first = |key: &str| m[key][0].as_str().map(plain_text).filter(|s| !s.is_empty());

    let title = match (first("title"), first("subtitle")) {
        (Some(t), Some(s)) if !t.contains(&s) => format!("{t}: {s}"),
        (Some(t), _) => t,
        _ => return Err(Error::MetadataParse("title".into())),
    };
    let authors = m["author"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| Author {
            family: a["family"].as_str().and_then(non_empty),
            given: a["given"].as_str().and_then(non_empty),
            literal: a["name"].as_str().and_then(non_empty),
        })
        .collect();
    let issued = issued(m);

    Ok(Biblio {
        csl_type: text("type").map(|t| csl_type(&t).to_owned()),
        title,
        authors,
        container_title: first("container-title"),
        container_title_short: first("short-container-title"),
        issued,
        volume: text("volume"),
        issue: text("issue"),
        page: text("page").or_else(|| text("article-number")),
        publisher: text("publisher"),
        doi: text("DOI").map(|d| d.to_lowercase()),
        pmid: None,
        abstract_text: m["abstract"].as_str().map(plain_text).and_then(non_empty),
        keywords: vec![],
        extra: Default::default(),
    })
}

/// 出版日。年は `issued`（最も早い出版日）に従う。
///
/// `issued` が年だけで、月日は冊子の出版日などにしか入っていないことがあるので、年が同じなら補う。
fn issued(m: &Value) -> Option<IssuedDate> {
    let get = |v: &Value| date(&v["date-parts"][0]);
    let base = get(&m["issued"])
        .or_else(|| get(&m["published"]))
        .or_else(|| get(&m["created"]))?;
    if base.month.is_some() {
        return Some(base);
    }
    [
        &m["published-online"],
        &m["published-print"],
        &m["journal-issue"]["published-online"],
        &m["journal-issue"]["published-print"],
    ]
    .into_iter()
    .filter_map(get)
    .find(|d| d.year == base.year && d.month.is_some())
    .or(Some(base))
}

fn date(parts: &Value) -> Option<IssuedDate> {
    Some(IssuedDate {
        year: parts[0].as_i64()? as i32,
        month: parts[1].as_u64().map(|v| v as u32),
        day: parts[2].as_u64().map(|v| v as u32),
    })
}

fn csl_type(crossref: &str) -> &str {
    match crossref {
        "journal-article" => "article-journal",
        "proceedings-article" => "paper-conference",
        "book-chapter" | "book-section" => "chapter",
        "monograph" | "edited-book" | "reference-book" => "book",
        "posted-content" => "article",
        "dissertation" => "thesis",
        other => other,
    }
}
