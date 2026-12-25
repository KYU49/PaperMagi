//! 引用文献の一覧の1件（出版社ごとの書き方の文字列）が、どの論文を指すかの判定。

use crate::{
    Result,
    identifiers::{self, Identifier},
    metadata::{self, HttpClient, crossref},
    model::{Biblio, Paper},
};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// 題名だけで同じ論文とみなすのに必要な長さ。
const LONG_TITLE: usize = 20;
/// これより短い題名は、ほかの言葉の一部とも一致する。
const SHORTEST_TITLE: usize = 4;

const GREEK: [(char, &str); 12] = [
    ('α', "alpha"),
    ('β', "beta"),
    ('γ', "gamma"),
    ('δ', "delta"),
    ('ε', "epsilon"),
    ('κ', "kappa"),
    ('λ', "lambda"),
    ('μ', "mu"),
    ('π', "pi"),
    ('σ', "sigma"),
    ('τ', "tau"),
    ('ω', "omega"),
];

/// 引用文献が指す論文。
#[derive(Clone, Debug, Default)]
pub struct Cited {
    pub biblio: Option<Biblio>,
    /// ライブラリにあれば、その論文。
    pub paper: Option<Box<Paper>>,
}

impl Cited {
    /// 論文のページ。DOIなどが分からなければ `None`。
    pub fn url(&self) -> Option<String> {
        let b = self.biblio.as_ref()?;
        let doi = b.doi.as_ref().map(|d| {
            let d = metadata::encode(d);
            format!("https://doi.org/{d}")
        });
        let pmid = |p: &String| format!("https://pubmed.ncbi.nlm.nih.gov/{p}/");
        doi.or_else(|| b.pmid.as_ref().map(pmid))
    }
}

/// 論文を特定できないときに開く、検索のページ。
pub fn search_url(text: &str) -> String {
    let text = metadata::encode(text);
    format!("https://scholar.google.com/scholar?q={text}")
}

/// 書き方の違いを無視して比べるための形。記号と空白を除くので、行末のハイフンも影響しない。
/// アクセント記号も除く。PDFでは、文字と記号が分かれていることがある。
fn key(text: &str) -> String {
    let letters = text.nfkd().filter(|c| c.is_alphanumeric());
    let mut out = String::new();
    for c in letters.flat_map(char::to_lowercase) {
        // 「PPARγ」と「PPARgamma」のように、どちらでも書く
        match GREEK.iter().find(|(letter, _)| *letter == c) {
            Some((_, name)) => out.push_str(name),
            None => out.push(c),
        }
    }
    out
}

/// 引用文献の1件。何件もの論文と比べるので、比べる形にしておく。
pub(crate) struct Citation {
    key: String,
    words: Vec<String>,
    years: Vec<i32>,
    id: Option<Identifier>,
}

impl Citation {
    pub fn new(text: &str) -> Self {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words: Vec<String> = words
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        // 「2016a」のように、同じ年の論文を区別する文字が付くことがある
        let year = |w: &String| {
            let digits = w.trim_end_matches(|c: char| c.is_ascii_lowercase());
            let year = digits.parse().ok().filter(|_| digits.len() == 4);
            year.filter(|y| (1800..=2100).contains(y))
        };
        Self {
            key: key(text),
            years: words.iter().filter_map(year).collect(),
            words,
            id: identifier(text),
        }
    }

    /// この論文かもしれないか。詳しく比べる前に、数を減らすために使う。
    pub fn maybe(&self, title: &str, authors: &str, year: Option<i32>, doi: Option<&str>) -> bool {
        let names = authors.split(|c: char| !c.is_alphanumeric());
        let mut names = names.filter(|n| !n.is_empty()).take(4).map(key);
        (year.is_some_and(|y| self.near(y)) && names.any(|n| self.key.contains(&n)))
            || self.has_title(title)
            || self.has_doi(doi)
    }

    fn near(&self, year: i32) -> bool {
        self.years.iter().any(|y| y.abs_diff(year) <= 1)
    }

    fn has_title(&self, title: &str) -> bool {
        let title = key(title);
        title.chars().count() >= SHORTEST_TITLE && self.key.contains(&title)
    }

    fn has_doi(&self, doi: Option<&str>) -> bool {
        doi.is_some_and(|d| self.key.contains(&key(d)))
    }

    /// この論文を指しているか。
    pub fn is(&self, b: &Biblio) -> bool {
        let author = b.authors.first().map(|a| {
            let name = a.family.clone().unwrap_or_else(|| a.display());
            // 姓名に分かれていない名前では、姓は最後に来ることが多い。団体名は略されることがある
            let last = name.split_whitespace().last().unwrap_or(&name);
            self.key.contains(&key(last))
        });
        if author == Some(false) {
            return false;
        }
        if self.has_doi(b.doi.as_deref()) {
            return true;
        }
        let year = b.issued.map(|d| d.year);
        // プレプリントや、オンライン版と冊子では、年が1つずれることがある
        let near = year.map(|y| self.near(y));
        if near == Some(false) && !self.years.is_empty() {
            return false;
        }
        let sure = (author, near) == (Some(true), Some(true));
        let titled = |title: &str| {
            self.has_title(title) && (sure || key(title).chars().count() >= LONG_TITLE)
        };
        let main = b.title.split(": ").next().unwrap_or_default();
        if titled(&b.title) || key(main).chars().count() >= LONG_TITLE && titled(main) {
            return true;
        }
        // 化学の雑誌などは題名を書かない
        let has = |v: Option<&str>| {
            v.map(str::to_lowercase)
                .is_some_and(|v| !v.is_empty() && self.words.contains(&v))
        };
        let first = b.page.as_deref().and_then(|p| p.split(['-', '–']).next());
        year.is_some_and(|y| self.years.contains(&y))
            && has(b.volume.as_deref())
            && has(first)
            && b.volume.as_deref() != first
    }
}

/// 文字列に書いてあるDOIなど。arXivの番号はDOIに直す。
fn identifier(text: &str) -> Option<Identifier> {
    static ARXIV: LazyLock<Regex> = LazyLock::new(|| {
        let number = r"(\d{4}\.\d{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})";
        Regex::new(&format!(r"(?:(?i:arxiv)[:.\s]\s*|\babs/){number}")).expect("固定の式")
    });
    let found = identifiers::mentioned(text);
    if let Some(Identifier::Doi(_)) = found {
        return found;
    }
    let arxiv = ARXIV.captures(text);
    let arxiv = arxiv.map(|c| Identifier::Doi(format!("10.48550/arxiv.{}", c[1].to_lowercase())));
    arxiv.or(found)
}

/// 引用文献の文字列から、書誌情報を探す。見つからなければ `None`。
pub async fn find(http: &dyn HttpClient, text: &str) -> Result<Option<Biblio>> {
    let citation = Citation::new(text);
    if let Some(id) = &citation.id {
        match metadata::fetch(http, id).await {
            // 行の折り返しで途中までになったDOIが、別のものを指すことがある
            Ok(b) if matches!(id, Identifier::Pmid(_)) || citation.is(&b) => return Ok(Some(b)),
            _ => {}
        }
    }
    let found = crossref::search(http, text).await?;
    let Some(mut b) = found.into_iter().find(|b| citation.is(b)) else {
        return Ok(None);
    };
    if b.abstract_text.is_none()
        && let Some(doi) = b.doi.clone()
        && let Ok(more) = metadata::semantic_scholar::fetch(http, &doi).await
    {
        b.fill_from(&more);
    }
    Ok(Some(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Author, IssuedDate};

    fn paper(family: &str, year: i32, title: &str) -> Biblio {
        Biblio {
            title: title.into(),
            authors: vec![Author {
                family: Some(family.into()),
                ..Default::default()
            }],
            issued: Some(IssuedDate {
                year,
                month: None,
                day: None,
            }),
            ..Default::default()
        }
    }

    fn doi(text: &str) -> Option<String> {
        match Citation::new(text).id? {
            Identifier::Doi(d) => Some(d),
            Identifier::Pmid(_) => None,
        }
    }

    #[test]
    fn titles_and_authors_are_compared() {
        let c = Citation::new(
            "Wu¨thrich, K. & Lei Ba, J. Layer normal-\nization of long recur- rent networks. 2016a.",
        );
        let title = "Layer normalization of long recurrent networks";
        assert!(c.is(&paper("Wüthrich", 2016, title)));
        assert!(c.is(&paper("Wüthrich", 2017, "Layer Normalization")));
        assert!(!c.is(&paper("Wüthrich", 2012, title)));
        assert!(!c.is(&paper("Hinton", 2016, title)));
        assert!(!c.is(&paper("Wüthrich", 2016, "Batch normalization")));
        let c = Citation::new("Marrewijk, L. M. SR2067 for PPARgamma Agonism. 2016, 11, 273.");
        assert!(c.is(&paper("van Marrewijk", 2016, "SR2067 for PPARγ Agonism")));
        let c = Citation::new("Wüthrich, K. Layer normalization of long recurrent networks. 2016");
        let subtitle = format!("{title}: a review of methods");
        assert!(c.is(&paper("Wüthrich", 2016, &subtitle)));
    }

    #[test]
    fn citations_without_titles_are_matched_by_place() {
        let c = Citation::new("J. D. Watson and F. H. C. Crick, Nature, 1953, 171, 737–738.");
        let mut b = paper("Watson", 1953, "Molecular Structure of Nucleic Acids");
        (b.volume, b.page) = (Some("171".into()), Some("737-738".into()));
        assert!(c.is(&b));
        b.page = Some("964-967".into());
        assert!(!c.is(&b));
        b.page = Some("737".into());
        b.issued.as_mut().unwrap().year = 1954;
        assert!(!c.is(&b));
    }

    #[test]
    fn identifiers_in_citations() {
        let layer = Some("10.48550/arxiv.1607.06450".to_owned());
        assert_eq!(doi("Ba. arXiv preprint arXiv:1607.06450, 2016."), layer);
        assert_eq!(doi("Ba. CoRR, abs/1607.06450, 2016."), layer);
        assert_eq!(
            doi("Old. arXiv:hep-th/9901001").as_deref(),
            Some("10.48550/arxiv.hep-th/9901001")
        );
        assert_eq!(
            doi("X. Nature. 2013. https://doi.org/10.1038/Nature12373. PMID: 23903748").as_deref(),
            Some("10.1038/nature12373")
        );
        assert_eq!(doi("Nature 171, 737 (1953)"), None);
        // 折り返しで切れたDOI
        let c = Citation::new("Ba, J. Nature (2020). doi:10.1038/s41586- 020-1234-5");
        let mut b = paper("Ba", 2020, "Another");
        b.doi = Some("10.1038/s41586-020-1234-5".into());
        assert!(c.is(&b));
    }
}
