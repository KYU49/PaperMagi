//! 書誌情報を手で直すときの、入力欄の文字と [`Biblio`] の変換。

use crate::{
    Error, Result,
    identifiers::{self, Identifier},
    model::{Author, Biblio, IssuedDate},
};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// 選べる種類。CSLの名前。
pub const TYPES: [&str; 6] = [
    "article-journal",
    "article",
    "paper-conference",
    "chapter",
    "book",
    "thesis",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    pub csl_type: String,
    pub title: String,
    /// 1行に1人。`姓, 名` の形。カンマのない行は団体名とみなす。
    pub authors: String,
    pub container_title: String,
    pub container_title_short: String,
    /// `2020`、`2020-03`、`2020-03-05` のどれか。
    pub issued: String,
    pub volume: String,
    pub issue: String,
    pub page: String,
    pub publisher: String,
    pub doi: String,
    pub pmid: String,
    pub abstract_text: String,
    /// `;` で区切る。
    pub keywords: String,
}

fn author_line(a: &Author) -> String {
    match (&a.literal, &a.family, &a.given) {
        (None, Some(f), Some(g)) => format!("{f}, {g}"),
        _ => a.display(),
    }
}

fn parse_author(line: &str) -> Option<Author> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // 日本語入力のままの「，」「、」でもよい
    let parts = line.split_once([',', '，', '、']);
    let parts = parts.map(|(f, g)| (f.trim(), g.trim()));
    Some(match parts {
        Some((f, g)) if !f.is_empty() && !g.is_empty() => Author {
            family: Some(f.into()),
            given: Some(g.into()),
            literal: None,
        },
        _ => Author {
            literal: Some(line.trim_matches([',', '，', '、', ' ']).into()),
            ..Default::default()
        },
    })
}

/// `;` で区切る。なければカンマで区切るが、`2,3-` のような数字の間のカンマは語の一部とみなす。
pub fn split_keywords(s: &str) -> Vec<String> {
    let strong = |c| matches!(c, ';' | '；' | '、' | '\n');
    let chars: Vec<char> = s.chars().collect();
    let any = chars.iter().copied().any(strong);
    let digit = |i: Option<usize>| {
        let c = i.and_then(|i| chars.get(i));
        c.is_some_and(char::is_ascii_digit)
    };
    let (mut out, mut word) = (vec![], String::new());
    for (i, c) in chars.iter().copied().chain([';']).enumerate() {
        let comma =
            !any && matches!(c, ',' | '，') && !(digit(i.checked_sub(1)) && digit(Some(i + 1)));
        if strong(c) || comma {
            let k = word.split_whitespace().collect::<Vec<_>>().join(" ");
            if !k.is_empty() && !out.contains(&k) {
                out.push(k);
            }
            word.clear();
        } else {
            word.push(c);
        }
    }
    out
}

fn parse_date(s: &str) -> Result<Option<IssuedDate>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || Error::Invalid(t!("error.form_date", text = s).into_owned());
    let parts: Vec<u32> = s
        .split(['-', '/', '.', '年', '月', '日'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().map_err(|_| bad()))
        .collect::<Result<_>>()?;
    let ok = match parts[..] {
        [y] => y >= 1000,
        [y, m] => y >= 1000 && (1..=12).contains(&m),
        [y, m, d] => chrono::NaiveDate::from_ymd_opt(y as i32, m, d).is_some() && y >= 1000,
        _ => false,
    };
    if !ok || parts[0] > 9999 {
        return Err(bad());
    }
    Ok(Some(IssuedDate {
        year: parts[0] as i32,
        month: parts.get(1).copied(),
        day: parts.get(2).copied(),
    }))
}

impl From<&Biblio> for Form {
    fn from(b: &Biblio) -> Self {
        let text = |v: &Option<String>| v.clone().unwrap_or_default();
        Self {
            csl_type: b.csl_type.clone().unwrap_or_else(|| TYPES[0].into()),
            title: b.title.clone(),
            authors: b
                .authors
                .iter()
                .map(author_line)
                .collect::<Vec<_>>()
                .join("\n"),
            container_title: text(&b.container_title),
            container_title_short: text(&b.container_title_short),
            issued: b
                .issued
                .map(|d| {
                    let mut s = d.year.to_string();
                    for v in [d.month, d.day].into_iter().map_while(|v| v) {
                        s.push_str(&format!("-{v:02}"));
                    }
                    s
                })
                .unwrap_or_default(),
            volume: text(&b.volume),
            issue: text(&b.issue),
            page: text(&b.page),
            publisher: text(&b.publisher),
            doi: text(&b.doi),
            pmid: text(&b.pmid),
            abstract_text: text(&b.abstract_text),
            keywords: b.keywords.join("; "),
        }
    }
}

impl Form {
    /// 入力を確かめて `b` に反映する。入力欄のない項目は残す。
    pub fn apply(&self, b: &mut Biblio) -> Result<()> {
        let line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let some = |s: &str| Some(line(s)).filter(|s| !s.is_empty());
        let invalid = |text: Cow<str>| Error::Invalid(text.into_owned());
        let title = some(&self.title).ok_or_else(|| invalid(t!("error.form_title")))?;
        let doi = match (some(&self.doi), identifiers::parse(&self.doi)) {
            (None, _) => None,
            (Some(_), Some(Identifier::Doi(d))) => Some(d),
            _ => return Err(invalid(t!("error.form_doi"))),
        };
        let pmid = match (some(&self.pmid), identifiers::parse(&self.pmid)) {
            (None, _) => None,
            (Some(_), Some(Identifier::Pmid(p))) => Some(p),
            _ => return Err(invalid(t!("error.form_pmid"))),
        };
        let issued = parse_date(&self.issued)?;
        // 変えていない著者は、画面に出していない情報も含めてそのまま残す
        let authors = self
            .authors
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| {
                let same = b.authors.iter().find(|a| author_line(a) == l.trim());
                same.cloned().or_else(|| parse_author(l))
            })
            .collect();

        b.csl_type = some(&self.csl_type);
        b.title = title;
        b.authors = authors;
        b.container_title = some(&self.container_title);
        b.container_title_short = some(&self.container_title_short);
        b.issued = issued;
        b.volume = some(&self.volume);
        b.issue = some(&self.issue);
        b.page = some(&self.page);
        b.publisher = some(&self.publisher);
        if b.doi != doi {
            // 別の論文の知らせになるので消す。新しいDOIは、次の確認のときに調べる
            b.retraction = None;
        }
        b.doi = doi;
        b.pmid = pmid;
        b.abstract_text = Some(self.abstract_text.trim().to_owned()).filter(|s| !s.is_empty());
        if self.keywords != b.keywords.join("; ") {
            b.keywords = split_keywords(&self.keywords);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Biblio {
        let mut b = Biblio {
            title: "T".into(),
            authors: vec![
                parse_author("van der Berg, Jan").unwrap(),
                parse_author("Example Consortium").unwrap(),
            ],
            issued: parse_date("2020-03-05").unwrap(),
            doi: Some("10.1234/x".into()),
            ..Default::default()
        };
        b.extra.insert("future".into(), 1.into());
        b
    }

    #[test]
    fn unchanged_form_keeps_everything() {
        let mut b = sample();
        b.csl_type = Some("article-journal".into());
        let before = b.clone();
        Form::from(&before).apply(&mut b).unwrap();
        assert_eq!(b, before);
        assert_eq!(b.authors[1].literal.as_deref(), Some("Example Consortium"));
    }

    #[test]
    fn keywords() {
        let split = |s| split_keywords(s).join("|");
        assert_eq!(split("siRNA; DDS，肝臓;;siRNA"), "siRNA|DDS，肝臓");
        assert_eq!(
            split("RNA, 2,3-butanediol, lipid"),
            "RNA|2,3-butanediol|lipid"
        );
        assert_eq!(split("核酸、  脂質 "), "核酸|脂質");
        assert_eq!(split(" "), "");
    }

    #[test]
    fn edits() {
        let mut b = sample();
        let f = Form {
            title: "  New \n title ".into(),
            authors: "山田、太郎\n\nvan der Berg, Jan".into(),
            issued: "2021年4月".into(),
            doi: "https://doi.org/10.1234/ABC".into(),
            pmid: "123".into(),
            ..Form::from(&b)
        };
        f.apply(&mut b).unwrap();
        assert_eq!(b.title, "New title");
        assert_eq!(b.authors[0].family.as_deref(), Some("山田"));
        assert_eq!(b.authors.len(), 2);
        let d = b.issued.unwrap();
        assert_eq!((d.year, d.month, d.day), (2021, Some(4), None));
        assert_eq!(b.doi.as_deref(), Some("10.1234/abc"));
    }

    #[test]
    fn mistakes_are_reported_without_changing_anything() {
        let mut b = sample();
        for f in [
            Form {
                title: " ".into(),
                ..Form::from(&b)
            },
            Form {
                issued: "2020-13".into(),
                ..Form::from(&b)
            },
            Form {
                issued: "2020-02-30".into(),
                ..Form::from(&b)
            },
            Form {
                doi: "abc".into(),
                ..Form::from(&b)
            },
        ] {
            let before = b.clone();
            assert!(f.apply(&mut b).is_err(), "{f:?}");
            assert_eq!(b, before);
        }
    }
}
