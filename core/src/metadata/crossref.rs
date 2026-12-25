use super::{HttpClient, encode, non_empty, parse_json, plain_text};
use crate::{
    Error, Result,
    model::{Author, Biblio, IssuedDate, Retraction},
};
use serde_json::Value;
use std::collections::HashMap;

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
    let b = biblio(m);
    if b.title.is_empty() {
        return Err(Error::MetadataParse("title".into()));
    }
    Ok(b)
}

/// 引用文献の文字列に近い論文を、近い順に探す。違う論文も混ざる。
pub async fn search(http: &dyn HttpClient, text: &str) -> Result<Vec<Biblio>> {
    const FIELDS: &str = "DOI,type,title,subtitle,author,container-title,short-container-title,\
        issued,volume,issue,page,article-number,publisher,abstract,updated-by";
    let text: String = text.chars().take(500).collect();
    let url = format!(
        "https://api.crossref.org/works?rows=5&select={FIELDS}&query.bibliographic={}",
        encode(&text)
    );
    let json = parse_json(&http.get(&url).await?)?;
    let items = json["message"]["items"]
        .as_array()
        .ok_or_else(|| Error::MetadataParse("items".into()))?;
    Ok(items.iter().map(biblio).collect())
}

/// 古い記事には、題名が登録されていないことがある。
fn biblio(m: &Value) -> Biblio {
    let text = |key: &str| m[key].as_str().and_then(non_empty);
    let first = |key: &str| m[key][0].as_str().map(plain_text).filter(|s| !s.is_empty());

    let title = match (first("title"), first("subtitle")) {
        (Some(t), Some(s)) if !t.contains(&s) => format!("{t}: {s}"),
        (Some(t), _) => t,
        _ => String::new(),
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

    Biblio {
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
        retraction: retraction(m),
        extra: Default::default(),
    }
}

/// 1回にまとめて調べるDOIの数。
pub const MAX_CHECKED: usize = 50;

/// 撤回されているかを、まとめて調べる。Crossrefにない論文は、結果に入らない。
///
/// CrossrefはRetraction Watchのデータも含む（`docs/decisions/0023-retraction-and-open-pdf.md`）。
pub async fn retractions(
    http: &dyn HttpClient,
    dois: &[String],
) -> Result<HashMap<String, Option<Retraction>>> {
    // 形の正しくないDOIが1つでもあると、全体が断られる。カンマは条件の区切りになる
    static VALID: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^10\.\d{4,9}/[^\s,]+$").unwrap());
    let filter: Vec<String> = dois
        .iter()
        .filter(|d| VALID.is_match(d))
        .map(|d| format!("doi:{}", encode(d)))
        .collect();
    if filter.is_empty() {
        return Ok(HashMap::new());
    }
    let url = format!(
        "https://api.crossref.org/v1/works?filter={}&select=DOI,updated-by&rows={}",
        filter.join(","),
        filter.len()
    );
    let json = parse_json(&http.get(&url).await?)?;
    let items = json["message"]["items"]
        .as_array()
        .ok_or_else(|| Error::MetadataParse("items".into()))?;
    Ok(items
        .iter()
        .filter_map(|m| Some((m["DOI"].as_str()?.to_lowercase(), retraction(m))))
        .collect())
}

/// 論文に付いた知らせ（訂正など）の中から、撤回を探す。
fn retraction(m: &Value) -> Option<Retraction> {
    let mut found: Option<Retraction> = None;
    let mut updates: Vec<&Value> = m["updated-by"].as_array().into_iter().flatten().collect();
    updates.sort_by_key(|u| u["updated"]["timestamp"].as_i64());
    for u in updates {
        match u["type"].as_str() {
            Some("retraction" | "withdrawal" | "removal") => {
                // 同じ知らせが、出版社とRetraction Watchの両方から入っていることがある
                found.get_or_insert_with(|| Retraction {
                    doi: u["DOI"].as_str().map(str::to_lowercase),
                    date: date(&u["updated"]["date-parts"][0]),
                    extra: Default::default(),
                });
            }
            // 撤回が取り消された
            Some("reinstatement") => found = None,
            _ => {}
        }
    }
    found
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
