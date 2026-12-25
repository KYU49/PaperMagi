//! 無料で公開されているPDFを探す（OpenAlex / Europe PMC / PubMed Central）。
//!
//! Unpaywallは問い合わせにメールアドレスが要るので使わない
//! （`docs/decisions/0023-retraction-and-open-pdf.md`）。

use super::{HttpClient, encode, parse_json};
use crate::{Error, Result};

/// 原稿の段階。並び順は、優先する順。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    Published,
    /// 査読を終えた原稿。
    Accepted,
    /// 査読前の原稿か、分からないもの。大学の倉庫にある出版社のPDFも、よくこれになっている。
    Submitted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPdf {
    pub url: String,
    pub version: Version,
    /// 査読前の原稿の置き場（arXivなど）にある。
    pub preprint: bool,
}

/// 見つかった公開版。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// 試す順に並べたPDF。
    pub pdfs: Vec<OpenPdf>,
    /// ブラウザで開くページ。PDFを取得できなかったときに使う。
    pub page: Option<String>,
}

/// PubMed Centralが、機械での取得のために公開している置き場。
const PMC: &str = "https://pmc-oa-opendata.s3.amazonaws.com/";

pub async fn find(http: &dyn HttpClient, doi: &str) -> Result<Found> {
    let (mut found, pmcid) = match openalex(http, doi).await {
        Ok(v) => v,
        // OpenAlexにないか、つながらない
        Err(e) => match (europe_pmc(http, doi).await, e) {
            (Ok(Some(id)), _) => (Found::default(), Some(id)),
            (_, Error::MetadataNotFound(_)) => return Ok(Found::default()),
            (_, e) => return Err(e),
        },
    };
    if let Some(id) = pmcid {
        found
            .page
            .get_or_insert_with(|| format!("https://pmc.ncbi.nlm.nih.gov/articles/{id}/"));
        // 公開していない論文も多いので、失敗しても続ける
        if let Ok(Some(url)) = pmc_pdf(http, &id).await {
            // 出版社のサイトは機械での取得を断ることが多いので、先に試す
            let pdf = OpenPdf {
                url,
                version: Version::Published,
                preprint: false,
            };
            found.pdfs.insert(0, pdf);
        }
    }
    Ok(found)
}

async fn openalex(http: &dyn HttpClient, doi: &str) -> Result<(Found, Option<String>)> {
    let url = format!(
        "https://api.openalex.org/works/doi:{}?select=ids,best_oa_location,locations",
        encode(doi)
    );
    let json = parse_json(&http.get(&url).await?)?;
    let mut found = Found::default();
    let all = json["locations"].as_array().into_iter().flatten();
    for l in std::iter::once(&json["best_oa_location"]).chain(all) {
        if l["is_oa"] != true {
            continue;
        }
        let link = |key: &str| l[key].as_str().filter(|u| is_web(u)).map(str::to_owned);
        if let Some(url) = link("pdf_url")
            && !found.pdfs.iter().any(|p| p.url == url)
        {
            let version = match l["version"].as_str() {
                Some("publishedVersion") => Version::Published,
                Some("acceptedVersion") => Version::Accepted,
                _ => Version::Submitted,
            };
            let preprint = version == Version::Submitted
                && (l["raw_type"] == "posted-content" || url.contains("//arxiv.org/"));
            found.pdfs.push(OpenPdf {
                url,
                version,
                preprint,
            });
        }
        if found.page.is_none() {
            found.page = link("landing_page_url").or_else(|| link("pdf_url"));
        }
    }
    found.pdfs.sort_by_key(|p| p.version);
    // `https://www.ncbi.nlm.nih.gov/pmc/articles/8371605` の形で、`PMC` が付かないこともある
    let pmcid = json["ids"]["pmcid"]
        .as_str()
        .and_then(|s| s.trim_end_matches('/').rsplit('/').next())
        .map(|s| s.trim_start_matches("PMC"))
        .filter(|s| is_number(s))
        .map(|s| format!("PMC{s}"));
    Ok((found, pmcid))
}

/// PubMed CentralのID。なければ `None`。
async fn europe_pmc(http: &dyn HttpClient, doi: &str) -> Result<Option<String>> {
    let url = format!(
        "https://www.ebi.ac.uk/europepmc/webservices/rest/search?query=DOI:%22{}%22&format=json",
        encode(doi)
    );
    let json = parse_json(&http.get(&url).await?)?;
    let id = json["resultList"]["result"][0]["pmcid"].as_str();
    Ok(id
        .filter(|s| s.strip_prefix("PMC").is_some_and(is_number))
        .map(str::to_owned))
}

/// 公開の置き場にあるPDF。`PMC123.1/PMC123.1.pdf` の形で、版ごとに分かれている。
async fn pmc_pdf(http: &dyn HttpClient, id: &str) -> Result<Option<String>> {
    let list = http
        .get(&format!("{PMC}?list-type=2&prefix={id}.&delimiter=/"))
        .await?;
    let start = format!("<Prefix>{id}.");
    let latest = list
        .split(&start)
        .skip(1)
        .filter_map(|s| s.split_once("/</Prefix>")?.0.parse::<u32>().ok())
        .max();
    Ok(latest.map(|v| format!("{PMC}{id}.{v}/{id}.{v}.pdf")))
}

fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 探していた論文のPDFか。題名の語が、初めの2ページにほとんど出てくれば正しいとみなす。
///
/// 登録されているURLが、雑誌の1号分や別の資料を指していることがある。文字のないPDFは確かめられない
/// ので、正しいとみなす。
pub fn matches_title(title: &str, pages: &[String]) -> bool {
    let normal = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let head: String = pages.iter().take(2).map(|p| normal(p)).collect();
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(normal)
        .collect();
    if head.is_empty() || words.is_empty() {
        return true;
    }
    let hits = words.iter().filter(|w| head.contains(w.as_str())).count();
    hits * 10 >= words.len() * 6
}
