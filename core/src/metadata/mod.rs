//! 外部APIからの書誌情報の取得（Crossref / PubMed / Semantic Scholar）。
//!
//! 通信は [`HttpClient`] に任せる。Web版ではブラウザの `fetch` に、テストでは固定の応答に差し替える。

pub mod crossref;
pub mod open_access;
pub mod pubmed;
pub mod semantic_scholar;

use crate::{Error, Result, identifiers::Identifier, model::Biblio, storage::MaybeSendSync};
use async_trait::async_trait;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait HttpClient: MaybeSendSync {
    /// 404は [`Error::MetadataNotFound`]、それ以外の失敗は [`Error::Http`]。
    async fn get(&self, url: &str) -> Result<String>;

    /// PDFなどのファイルを取得する。
    async fn get_file(&self, url: &str) -> Result<Vec<u8>> {
        Err(Error::MetadataNotFound(url.to_owned()))
    }
}

/// 識別子から書誌情報を取得する。
pub async fn fetch(http: &dyn HttpClient, id: &Identifier) -> Result<Biblio> {
    match id {
        Identifier::Doi(doi) => fetch_doi(http, doi).await,
        Identifier::Pmid(pmid) => pubmed::fetch(http, pmid).await,
    }
}

/// Crossrefを優先し、なければSemantic Scholarを使う（arXivなどCrossref以外のDOIのため）。
/// CrossrefにはAbstractがないことが多いので、その場合も補う。
async fn fetch_doi(http: &dyn HttpClient, doi: &str) -> Result<Biblio> {
    let primary = crossref::fetch(http, doi).await;
    if let Ok(b) = &primary
        && b.abstract_text.is_some()
    {
        return primary;
    }
    match (primary, semantic_scholar::fetch(http, doi).await) {
        (Ok(mut b), Ok(s)) => {
            b.fill_from(&s);
            Ok(b)
        }
        (Ok(b), Err(_)) => Ok(b),
        (Err(_), Ok(s)) => Ok(s),
        (Err(e), Err(_)) => Err(e),
    }
}

/// URLのパスに入れるためのエスケープ。
pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// 題名やAbstractに混ざるHTML/JATSのタグを除き、空白をそろえる。
pub(crate) fn plain_text(s: &str) -> String {
    static TAG: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"</?[A-Za-z][^<>]*>").unwrap());
    static STYLE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)</?(?:i|b|em|sub|sup|scp)>").unwrap());
    static BLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"</?(?:jats:)?(?:p|title|sec|br)\b[^<>]*>").unwrap()
    });
    let s = BLOCK.replace_all(s, " ");
    let s = TAG.replace_all(&s, "");
    let s = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    // 「&lt;I&gt;」のように、タグごと書き換えられていることがある
    let s = STYLE.replace_all(&s, "");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn non_empty(s: impl AsRef<str>) -> Option<String> {
    let s = s.as_ref().trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn parse_json(body: &str) -> Result<serde_json::Value> {
    serde_json::from_str(body).map_err(|e| Error::MetadataParse(e.to_string()))
}

#[cfg(feature = "native")]
pub struct ReqwestClient {
    client: crate::net::SharedClient,
}

#[cfg(feature = "native")]
impl ReqwestClient {
    /// `mailto` を渡すと、Crossrefが推奨する連絡先つきのリクエストになる。
    pub fn new(mailto: Option<&str>) -> Result<Self> {
        let mut agent = format!("PaperMagi/{}", env!("CARGO_PKG_VERSION"));
        if let Some(m) = mailto {
            agent.push_str(&format!(" (mailto:{m})"));
        }
        let client = crate::net::SharedClient::new(move |b| {
            b.user_agent(&agent)
                .timeout(std::time::Duration::from_secs(20))
        })?;
        Ok(Self { client })
    }
}

#[cfg(feature = "native")]
#[async_trait]
impl HttpClient for ReqwestClient {
    async fn get(&self, url: &str) -> Result<String> {
        let res = self.client.get()?.get(url).send().await;
        checked(url, res)?.text().await.map_err(crate::net::error)
    }

    async fn get_file(&self, url: &str) -> Result<Vec<u8>> {
        let request = self.client.get()?.get(url);
        let mut res = checked(url, request.timeout(FILE_TIMEOUT).send().await)?;
        let mut out = vec![];
        while let Some(part) = res.chunk().await.map_err(crate::net::error)? {
            out.extend_from_slice(&part);
            if out.len() > MAX_FILE {
                return Err(Error::Http(format!("> {MAX_FILE} bytes")));
            }
        }
        Ok(out)
    }
}

#[cfg(feature = "native")]
const FILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
/// 受け取るファイルの大きさの上限。
#[cfg(feature = "native")]
const MAX_FILE: usize = 200 << 20;

#[cfg(feature = "native")]
fn checked(url: &str, res: reqwest::Result<reqwest::Response>) -> Result<reqwest::Response> {
    let res = res.map_err(crate::net::error)?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(Error::MetadataNotFound(url.to_owned()));
    }
    res.error_for_status().map_err(crate::net::error)
}
