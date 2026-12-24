use super::{HttpClient, encode, non_empty, parse_json};
use crate::{
    Error, Result,
    model::{Author, Biblio, IssuedDate},
};

pub async fn fetch(http: &dyn HttpClient, doi: &str) -> Result<Biblio> {
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/DOI:{}?fields=title,abstract,year,publicationDate,venue,authors,externalIds",
        encode(doi)
    );
    let mut b = parse(&http.get(&url).await?)?;
    b.doi.get_or_insert_with(|| doi.to_owned());
    Ok(b)
}

pub fn parse(body: &str) -> Result<Biblio> {
    let m = parse_json(body)?;
    let title = m["title"]
        .as_str()
        .and_then(non_empty)
        .ok_or_else(|| Error::MetadataParse("題名がない".into()))?;
    // 姓名に分かれていないので、推測で分けずにそのまま持つ
    let authors = m["authors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Author {
                literal: Some(non_empty(a["name"].as_str()?)?),
                ..Default::default()
            })
        })
        .collect();
    let mut date = m["publicationDate"]
        .as_str()
        .unwrap_or_default()
        .split('-')
        .map(str::parse::<u32>);
    let issued = m["year"].as_i64().map(|year| {
        date.next();
        IssuedDate {
            year: year as i32,
            month: date.next().and_then(|v| v.ok()),
            day: date.next().and_then(|v| v.ok()),
        }
    });
    Ok(Biblio {
        csl_type: None,
        title,
        authors,
        container_title: m["venue"].as_str().and_then(non_empty),
        issued,
        doi: m["externalIds"]["DOI"].as_str().map(str::to_lowercase),
        pmid: m["externalIds"]["PubMed"].as_str().map(str::to_owned),
        abstract_text: m["abstract"].as_str().and_then(non_empty),
        ..Default::default()
    })
}
