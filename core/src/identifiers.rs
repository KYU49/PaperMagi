//! DOI / PMID の検出と正規化。

use regex::Regex;
use std::sync::LazyLock;

static DOI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b10\.\d{4,9}/[^\s"<>\[\]{}|\\^`,]+"#).unwrap());
/// DOIだけが書かれているとき。古いWileyのDOI（`10.1002/(SICI)…37:7<940::AID…>3.0.CO;2-9`）は
/// `<` を含むが、本文から探すときはタグと区別できないので、この形のときだけ認める。
static WHOLE_DOI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)?(10\.\d{4,9}/[^\s"{}|\\^`,]+)$"#)
        .unwrap()
});
static LABELED_DOI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)doi(?:\.org/|\s*:\s*|\s+)(?:https?://(?:dx\.)?doi\.org/)?(10\.\d{4,9}/[^\s"<>\[\]{}|\\^`,]+)"#)
        .unwrap()
});
static PMID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\bPMID\s*:?\s*|pubmed\.ncbi\.nlm\.nih\.gov/|ncbi\.nlm\.nih\.gov/pubmed/)(\d{1,8})\b").unwrap()
});

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Identifier {
    Doi(String),
    Pmid(String),
}

/// 後ろに付いた句読点と、対応の取れない閉じ括弧を除き、小文字にする。
fn clean_doi(raw: &str) -> String {
    let mut s = raw;
    loop {
        let t = s.trim_end_matches(['.', ';', ':', '\'', '’', '”', '。', '、', '*']);
        let t = if t.ends_with(')') && t.matches(')').count() > t.matches('(').count() {
            &t[..t.len() - 1]
        } else {
            t
        };
        if t == s {
            return s.to_lowercase();
        }
        s = t;
    }
}

/// 利用者が入力した1行をDOIかPMIDとして読む。数字だけならPMIDとみなす。
pub fn parse(input: &str) -> Option<Identifier> {
    let s = input.trim();
    if let Some(c) = WHOLE_DOI.captures(s) {
        return Some(Identifier::Doi(clean_doi(&c[1])));
    }
    if let Some(m) = DOI.find(s) {
        return Some(Identifier::Doi(clean_doi(m.as_str())));
    }
    if (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) {
        return Some(Identifier::Pmid(s.to_owned()));
    }
    PMID.captures(s).map(|c| Identifier::Pmid(c[1].to_owned()))
}

/// 文の中に書いてあるDOI。なければPMID。
pub(crate) fn mentioned(text: &str) -> Option<Identifier> {
    let doi = DOI
        .find(text)
        .map(|m| Identifier::Doi(clean_doi(m.as_str())));
    doi.or_else(|| {
        let pmid = PMID.captures(text)?;
        Some(Identifier::Pmid(pmid[1].to_owned()))
    })
}

/// 論文本文から、その論文自身のDOIを探す。
///
/// 参考文献のDOIを拾わないように先頭2ページだけを見て、「doi:」や `doi.org/` が付いたものを優先する。
pub fn detect_doi(pages: &[String]) -> Option<String> {
    let head = &pages[..pages.len().min(2)];
    head.iter()
        .find_map(|p| LABELED_DOI.captures(p).map(|c| clean_doi(&c[1])))
        .or_else(|| {
            head.iter()
                .find_map(|p| DOI.find(p).map(|m| clean_doi(m.as_str())))
        })
}

pub fn detect_pmid(pages: &[String]) -> Option<String> {
    pages
        .iter()
        .take(2)
        .find_map(|p| PMID.captures(p).map(|c| c[1].to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doi(s: &str) -> Option<Identifier> {
        Some(Identifier::Doi(s.into()))
    }

    #[test]
    fn parses_user_input() {
        assert_eq!(parse("10.1038/Nature12373"), doi("10.1038/nature12373"));
        assert_eq!(
            parse(" https://doi.org/10.1038/nature12373. "),
            doi("10.1038/nature12373")
        );
        assert_eq!(
            parse("(doi:10.1016/S0140-6736(05)67728-8)"),
            doi("10.1016/s0140-6736(05)67728-8")
        );
        let sici = "10.1002/(sici)1521-3773(19980420)37:7<940::aid-anie940>3.0.co;2-9";
        assert_eq!(parse(&sici.to_uppercase()), doi(sici));
        assert_eq!(parse(&format!("https://doi.org/{sici}")), doi(sici));
        assert_eq!(parse("<b>10.1234/x</b>"), doi("10.1234/x"));
        assert_eq!(parse("23903748"), Some(Identifier::Pmid("23903748".into())));
        assert_eq!(
            parse("PMID: 23903748"),
            Some(Identifier::Pmid("23903748".into()))
        );
        assert_eq!(
            parse("https://pubmed.ncbi.nlm.nih.gov/23903748/"),
            Some(Identifier::Pmid("23903748".into()))
        );
        assert_eq!(parse("hello"), None);
    }

    #[test]
    fn prefers_labeled_doi_and_ignores_references() {
        let pages = vec![
            "cf. 10.1000/other\nhttps://doi.org/10.1038/s41586-020-1234-5\n".to_owned(),
            String::new(),
            "References doi:10.9999/ref".to_owned(),
        ];
        assert_eq!(detect_doi(&pages).unwrap(), "10.1038/s41586-020-1234-5");
        assert_eq!(detect_doi(&pages[1..2]), None);
        assert_eq!(
            detect_doi(&[String::new(), String::new(), pages[2].clone()]),
            None
        );
    }
}
