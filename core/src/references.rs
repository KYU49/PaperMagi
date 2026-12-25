//! 文献ファイル（BibTeX / RIS / CSL-JSON）の読み込み。Zotero、Mendeley、EndNoteからの移行に使う。
//!
//! 書き出しは [`crate::citation::export`]。読む範囲は `docs/decisions/0011-reference-import.md`。
//! 1件が壊れていても残りを読めるように、読めなかったものは [`References::problems`] に入れる。

use crate::{
    Error, Result,
    form::split_keywords,
    identifiers::{self, Identifier},
    metadata::plain_text,
    model::{Author, Biblio, IssuedDate},
};
use encoding_rs::{Encoding, SHIFT_JIS, WINDOWS_1252};
use regex::Regex;
use rust_i18n::t;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use unicode_normalization::UnicodeNormalization;

/// 読み込めるファイルの拡張子。形式は中身で見分けるので、選ぶときの目安にだけ使う。
pub const EXTENSIONS: [&str; 5] = ["bib", "bibtex", "ris", "json", "txt"];

#[derive(Debug, Default)]
pub struct Item {
    pub biblio: Biblio,
    /// コレクション（フォルダ）。`親/子` の形。
    pub groups: Vec<String>,
    pub pdfs: Vec<Link>,
    /// 利用者が書いたメモ。なければ空。
    pub memo: String,
}

/// PDFの場所。書き方がソフトによって違い、どれが場所かは中身だけでは決まらないので、
/// 候補を確からしい順に並べる。
pub type Link = Vec<String>;

#[derive(Debug, Default)]
pub struct References {
    pub items: Vec<Item>,
    /// 読めなかった文献の説明。
    pub problems: Vec<String>,
}

impl References {
    fn push(&mut self, name: &str, mut item: Item) {
        clean(&mut item.biblio);
        if item.biblio.title.is_empty() {
            self.problems
                .push(t!("references.no_title", name = name).into_owned());
        } else {
            self.items.push(item);
        }
    }
}

/// 中身から形式を見分けて読む。
pub fn parse(data: &[u8]) -> Result<References> {
    static RIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*TY  ?- ?\S").unwrap());
    static BIB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\s*[A-Za-z]+\s*[{(]").unwrap());
    let text = decode(data);
    let out = if text.trim_start().starts_with(['[', '{']) {
        csl_json(&text)?
    } else if RIS.is_match(&text) {
        ris(&text)
    } else if BIB.is_match(&text) {
        bibtex(&text)
    } else {
        return Err(Error::Invalid(t!("references.unknown").into_owned()));
    };
    if out.items.is_empty() && out.problems.is_empty() {
        return Err(Error::Invalid(t!("references.empty").into_owned()));
    }
    Ok(out)
}

/// EndNoteや古いソフトは、UTF-8以外で書き出すことがある。
fn decode(data: &[u8]) -> String {
    if let Some((encoding, _)) = Encoding::for_bom(data) {
        return encoding.decode(data).0.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(data) {
        return s.to_owned();
    }
    // 欧文の `é` などもShift_JISの漢字として読めてしまうので、かながあるときだけ日本語とみなす
    let (s, _, broken) = SHIFT_JIS.decode(data);
    if !broken && s.contains(|c| matches!(c, 'ぁ'..='ヿ')) {
        return s.into_owned();
    }
    WINDOWS_1252.decode(data).0.into_owned()
}

// ---- 共通 ----

/// 書式のタグや余分な空白を除く。
pub(crate) fn clean(b: &mut Biblio) {
    b.title = plain_text(&b.title);
    for v in [
        &mut b.container_title,
        &mut b.container_title_short,
        &mut b.volume,
        &mut b.issue,
        &mut b.page,
        &mut b.publisher,
        &mut b.abstract_text,
    ] {
        *v = v.as_deref().map(plain_text).filter(|s| !s.is_empty());
    }
    if b.container_title_short == b.container_title {
        b.container_title_short = None;
    }
}

pub(crate) fn some(s: impl AsRef<str>) -> Option<String> {
    let s = s.as_ref().trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn literal(name: &str) -> Option<Author> {
    Some(Author {
        literal: Some(some(name.trim_matches([',', ' ']))?),
        ..Default::default()
    })
}

pub(crate) fn person(family: &str, given: &str) -> Option<Author> {
    match (some(family), some(given)) {
        (Some(f), Some(g)) => Some(Author {
            family: Some(f),
            given: Some(g),
            literal: None,
        }),
        (Some(s), None) | (None, Some(s)) => literal(&s),
        (None, None) => None,
    }
}

pub(crate) fn doi(s: &str) -> Option<String> {
    match identifiers::parse(&plain_entities(s)) {
        Some(Identifier::Doi(d)) => Some(d),
        _ => None,
    }
}

/// `&lt;` などを戻す。DOIの `<` を、タグとして消さないように [`plain_text`] とは分けている。
fn plain_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `https://doi.org/` のURLだけをDOIとして読む。出版社のURLは、余分な文字が付くことがある。
pub(crate) fn doi_from_url(url: &str) -> Option<String> {
    let url = url.trim();
    if !url.contains("doi.org/") {
        return None;
    }
    doi(&percent_decode(url))
}

fn percent_decode(s: &str) -> String {
    let mut bytes = vec![];
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let hex = (b == b'%')
            .then(|| std::str::from_utf8(tail.get(..2)?).ok())
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(b));
        rest = if hex.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn is_pdf(path: &str) -> bool {
    let end = path.len().checked_sub(4).and_then(|i| path.get(i..));
    end.is_some_and(|e| e.eq_ignore_ascii_case(".pdf"))
}

/// `file://` で始まる場所を、ふつうのパスにする。
pub(crate) fn local_path(s: &str) -> String {
    let Some(rest) = s.strip_prefix("file://") else {
        return s.to_owned();
    };
    let rest = percent_decode(rest.strip_prefix("localhost").unwrap_or(rest));
    // `/C:/Users/…`
    let drive = rest.strip_prefix('/').filter(|r| r.get(1..2) == Some(":"));
    drive.map(str::to_owned).unwrap_or(rest)
}

/// 文献ファイルのあるフォルダ `folder` から、`link` のPDFを探す。
pub fn find_pdf(folder: &Path, link: &Link) -> Option<PathBuf> {
    link.iter().find_map(|s| {
        // EndNoteは、ライブラリと同じ名前の `.Data` フォルダにPDFを入れる
        if let Some(name) = s.strip_prefix("internal-pdf://") {
            let dirs = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path());
            let mut data = dirs.filter(|p| p.extension().is_some_and(|e| e == "Data"));
            let names = [name.to_owned(), percent_decode(name)];
            return data.find_map(|d| {
                let mut paths = names.iter().map(|n| d.join("PDF").join(n));
                paths.find(|p| p.is_file())
            });
        }
        let mut path = local_path(s);
        if cfg!(not(windows)) {
            path = path.replace('\\', "/");
        }
        // 他人から受け取ったファイルを開いただけで、知らないサーバーに接続しないようにする
        if path.starts_with(['/', '\\']) && path[1..].starts_with(['/', '\\']) {
            return None;
        }
        // Mendeleyは、先頭の `/` を省く
        let paths = [folder.join(&path), Path::new("/").join(&path)];
        paths.into_iter().find(|p| p.is_file())
    })
}

pub(crate) fn pmid(s: &str) -> Option<String> {
    match identifiers::parse(s) {
        Some(Identifier::Pmid(p)) => Some(p),
        _ => None,
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn month(s: &str) -> Option<u32> {
    let s = s.trim().to_lowercase();
    let name = MONTHS.iter().position(|m| s.starts_with(m));
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    name.map(|i| i as u32 + 1)
        .or_else(|| digits.parse().ok())
        .filter(|m| (1..=12).contains(m))
}

/// `2020`、`2020-03-05`、`2020/03/05/`、`5 March 2020` など。
fn date(s: &str) -> Option<IssuedDate> {
    static ISO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b([1-9]\d{3})(?:[-/](\d{1,2})\b(?:[-/](\d{1,2})\b)?)?").unwrap()
    });
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*").unwrap()
    });
    let c = ISO.captures(s)?;
    let number = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let year = number(1)? as i32;
    let by_number = number(2).filter(|m| (1..=12).contains(m));
    let day = by_number
        .and(number(3))
        .filter(|d| chrono::NaiveDate::from_ymd_opt(year, by_number.unwrap_or(1), *d).is_some());
    Some(IssuedDate {
        year,
        month: by_number.or_else(|| month(NAME.find(s)?.as_str())),
        day,
    })
}

// ---- CSL-JSON ----

fn csl_json(text: &str) -> Result<References> {
    let json: Value = serde_json::from_str(text)
        .map_err(|e| Error::Invalid(t!("references.json", detail = e).into_owned()))?;
    let items = match json {
        Value::Array(a) => a,
        Value::Object(mut o) => match o.remove("items") {
            Some(Value::Array(a)) => a,
            _ => vec![Value::Object(o)],
        },
        _ => vec![],
    };
    let mut out = References::default();
    for (i, v) in items.iter().enumerate() {
        // 数字のまま書かれた巻やページもある
        let text = |key: &str| match &v[key] {
            Value::String(s) => some(s),
            Value::Number(n) => Some(n.to_string()),
            Value::Array(a) => a.first().and_then(Value::as_str).and_then(some),
            _ => None,
        };
        let name = text("id").unwrap_or_else(|| (i + 1).to_string());
        let authors = v["author"].as_array().into_iter().flatten();
        let b = Biblio {
            csl_type: text("type"),
            title: text("title").unwrap_or_default(),
            authors: authors.filter_map(csl_author).collect(),
            container_title: text("container-title"),
            container_title_short: text("container-title-short")
                .or_else(|| text("journalAbbreviation")),
            issued: csl_date(&v["issued"]),
            volume: text("volume"),
            issue: text("issue"),
            page: text("page").or_else(|| text("number")),
            publisher: text("publisher"),
            doi: text("DOI")
                .and_then(|s| doi(&s))
                .or_else(|| doi_from_url(&text("URL")?)),
            pmid: text("PMID")
                .and_then(|s| pmid(&s))
                .or_else(|| identifiers::detect_pmid(&[text("note")?])),
            abstract_text: text("abstract"),
            keywords: text("keyword").map_or(vec![], |s| split_keywords(&s)),
            retraction: None,
            extra: Default::default(),
        };
        let item = Item {
            biblio: b,
            memo: text("annote").map(|s| memo(&s)).unwrap_or_default(),
            ..Default::default()
        };
        out.push(&name, item);
    }
    Ok(out)
}

fn csl_author(a: &Value) -> Option<Author> {
    let text = |key: &str| a[key].as_str().unwrap_or_default().trim();
    if let Some(l) = some(text("literal")) {
        return literal(&l);
    }
    let family = format!("{} {}", text("non-dropping-particle"), text("family"));
    let given = format!("{} {}", text("given"), text("dropping-particle"));
    person(&family, &given)
}

fn csl_date(v: &Value) -> Option<IssuedDate> {
    let parts = &v["date-parts"][0];
    let number = |i: usize| match &parts[i] {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    if let Some(year) = number(0) {
        let month = number(1).filter(|m| (1..=12).contains(m));
        let day = month.and(number(2)).filter(|d| (1..=31).contains(d));
        return Some(IssuedDate {
            year: i32::try_from(year).ok()?,
            month: month.map(|m| m as u32),
            day: day.map(|d| d as u32),
        });
    }
    ["raw", "literal"]
        .iter()
        .find_map(|k| date(v[*k].as_str()?))
}

// ---- RIS ----

fn ris(text: &str) -> References {
    static LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*([A-Z][A-Z0-9])  ?-(?:\s(.*))?$").unwrap());
    let mut out = References::default();
    let mut fields: Vec<(String, String)> = vec![];
    let mut count = 0;
    let mut finish = |fields: &mut Vec<(String, String)>| {
        if !fields.is_empty() {
            count += 1;
            let item = Item {
                biblio: ris_biblio(fields),
                pdfs: ris_pdfs(fields),
                memo: ris_memo(fields),
                ..Default::default()
            };
            out.push(&count.to_string(), item);
            fields.clear();
        }
    };
    for line in text.lines() {
        match LINE.captures(line) {
            Some(c) => {
                let value = c.get(2).map_or("", |m| m.as_str().trim());
                match &c[1] {
                    "ER" => finish(&mut fields),
                    tag => {
                        // ERのないまま次の文献が始まっているファイルもある
                        if tag == "TY" {
                            finish(&mut fields);
                        }
                        // 最初のTYより前にある説明は読まない
                        if tag == "TY" || !fields.is_empty() {
                            fields.push((tag.to_owned(), value.to_owned()));
                        }
                    }
                }
            }
            // 長い抄録などは、途中で改行されていることがある
            None => {
                if let Some((_, value)) = fields.last_mut() {
                    value.push('\n');
                    value.push_str(line.trim());
                }
            }
        }
    }
    finish(&mut fields);
    out
}

fn ris_pdfs(fields: &[(String, String)]) -> Vec<Link> {
    const ENDNOTE: &str = "internal-pdf://";
    let mut out = vec![];
    for (_, v) in fields.iter().filter(|(tag, _)| tag == "L1") {
        // EndNoteは、1つの項目に続けて書く
        let several = v.starts_with(ENDNOTE);
        for s in v.split(ENDNOTE).map(str::trim).filter(|s| is_pdf(s)) {
            let web = s.contains("://") && !s.starts_with("file://");
            if several {
                out.push(vec![format!("{ENDNOTE}{s}")]);
            } else if !web {
                out.push(vec![s.to_owned()]);
            }
        }
    }
    out
}

/// `RN` はEndNoteの、`N1` はZoteroなどのメモ。
fn ris_memo(fields: &[(String, String)]) -> String {
    let notes = fields.iter().filter(|(tag, value)| match tag.as_str() {
        "RN" => true,
        // PubMedから取り込んだときに、EndNoteが自動で入れる文章
        "N1" => !["Journal Article", "PMID", "eng\n"]
            .iter()
            .any(|s| value.contains(s)),
        _ => false,
    });
    let notes: Vec<String> = notes.map(|(_, v)| memo(v)).collect();
    notes.join("\n\n").trim().to_owned()
}

/// メモの文章。Zoteroのメモは、HTMLで書かれている。
fn memo(s: &str) -> String {
    static BREAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br[^<>]*>|</(?:p|div|li|h\d|tr|blockquote)>").unwrap());
    let s = BREAK.replace_all(s, "\n");
    let mut out = String::new();
    for line in s.lines().map(plain_text) {
        // 空の行は、続けて1つまで
        if !line.is_empty() || !(out.is_empty() || out.ends_with("\n\n")) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

fn ris_biblio(fields: &[(String, String)]) -> Biblio {
    let all = |tags: &'static [&'static str]| {
        tags.iter().flat_map(move |tag| {
            let same = fields.iter().filter(move |(t, _)| t == tag);
            same.filter_map(|(_, v)| some(v))
        })
    };
    let first = |tags| all(tags).next();
    let kind = first(&["TY"]).unwrap_or_default();
    let csl_type = match kind.as_str() {
        "JOUR" | "JFULL" | "EJOUR" | "INPR" | "ABST" => "article-journal",
        "MGZN" => "article-magazine",
        "NEWS" => "article-newspaper",
        "CPAPER" | "CONF" => "paper-conference",
        "CHAP" | "ECHAP" => "chapter",
        "BOOK" | "EBOOK" | "EDBOOK" => "book",
        "THES" => "thesis",
        "UNPB" | "PREP" => "article",
        "RPRT" => "report",
        "ELEC" | "WEB" | "BLOG" => "webpage",
        "DATA" => "dataset",
        "PAT" => "patent",
        _ => "document",
    };
    let (title, container) = match first(&["TI", "T1", "CT"]) {
        Some(t) => (t, first(&["T2", "JF", "JO", "BT", "JA"])),
        None => (
            first(&["BT", "T2"]).unwrap_or_default(),
            first(&["JF", "JO"]),
        ),
    };
    let page = match (first(&["SP"]), first(&["EP"])) {
        (Some(s), Some(e)) if s != e && !s.contains(['-', '–']) => Some(format!("{s}-{e}")),
        (s, e) => s.or(e).or_else(|| first(&["C7"])),
    };
    // ANは、どのデータベースの番号かが分かるときだけPMIDとみなす
    let pubmed = all(&["DB", "DP"]).any(|s| {
        let s = s.to_lowercase();
        ["pubmed", "medline", "nlm"].iter().any(|n| s.contains(n))
    });
    let accession = first(&["AN"]).filter(|_| pubmed);
    // DAのほうが詳しいことがあるが、年が違えば出版日ではない
    let year = first(&["PY", "Y1"]).and_then(|s| date(&s));
    let full = first(&["DA"]).and_then(|s| date(&s));
    let issued = match (year, full) {
        (Some(y), Some(f)) if y.month.is_none() && y.year == f.year => Some(f),
        (y, f) => y.or(f),
    };
    Biblio {
        csl_type: Some(csl_type.into()),
        title,
        authors: all(&["AU", "A1"])
            .filter_map(|a| {
                let mut parts = a.split(',');
                // 3つ目は `Jr.` など
                match (parts.next(), parts.next()) {
                    (Some(f), Some(g)) => person(f, g),
                    _ => literal(&a),
                }
            })
            .collect(),
        container_title: container,
        container_title_short: first(&["J2", "JA", "J1", "JO"]),
        issued,
        volume: first(&["VL"]),
        issue: first(&["IS"]),
        page,
        publisher: first(&["PB"]),
        doi: all(&["DO", "M3"])
            .find_map(|s| doi(&s))
            .or_else(|| all(&["UR", "LK", "L2"]).find_map(|s| doi_from_url(&s))),
        pmid: accession
            .and_then(|s| pmid(&s))
            .or_else(|| all(&["N1", "UR"]).find_map(|s| identifiers::detect_pmid(&[s]))),
        abstract_text: first(&["AB", "N2"]),
        keywords: {
            // `RNA, Small Interfering` のような語があるので、カンマでは分けない。
            // 1つの項目に、改行で並べるソフトもある
            let mut out: Vec<String> = vec![];
            for k in all(&["KW"]) {
                for k in k.split(['\n', ';']).filter_map(some) {
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
            out
        },
        retraction: None,
        extra: Default::default(),
    }
}

// ---- BibTeX ----

fn bibtex(text: &str) -> References {
    let mut out = References::default();
    let mut p = Bib {
        text,
        at: 0,
        strings: HashMap::new(),
    };
    while let Some(found) = text[p.at..].find('@') {
        let start = p.at + found;
        p.at = start + 1;
        p.space();
        let kind = p.word().to_lowercase();
        p.space();
        // 文献の外にあるメールアドレスなどは読み飛ばす
        if kind.is_empty() || !p.peek().is_some_and(|c| "{(".contains(c)) {
            continue;
        }
        let mut key = "";
        let done = match kind.as_str() {
            "comment" | "preamble" => p.group().map(drop),
            "string" => p.fields().map(|f| p.strings.extend(f)),
            _ => p.entry(&mut key).map(|f| {
                let item = Item {
                    biblio: bib_biblio(&kind, &f),
                    groups: bib_groups(&f),
                    memo: bib_memo(&f),
                    pdfs: f.get("file").map(|s| bib_pdfs(s)).unwrap_or_default(),
                };
                out.push(key, item);
            }),
        };
        if done.is_none() {
            let line = text[..start].matches('\n').count() + 1;
            out.problems
                .push(t!("references.broken", line = line, name = key).into_owned());
            // 括弧が閉じていない。次の行頭の @ から読み直す
            static NEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*@").unwrap());
            p.at = NEXT
                .find_at(text, start + 1)
                .map_or(text.len(), |m| m.end() - 1);
        }
    }
    out
}

type Fields = HashMap<String, String>;

/// 値は、LaTeXの命令を残したまま取り出す。著者名の区切りに括弧が関わるため。
struct Bib<'a> {
    text: &'a str,
    at: usize,
    strings: Fields,
}

impl<'a> Bib<'a> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn take(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = &self.text[self.at..];
        let s = &rest[..rest.find(|c| !f(c)).unwrap_or(rest.len())];
        self.at += s.len();
        s
    }

    fn space(&mut self) {
        self.take(char::is_whitespace);
    }

    fn word(&mut self) -> &'a str {
        self.take(|c| !c.is_whitespace() && !"{}()=,\"#@".contains(c))
    }

    /// 括弧か引用符で囲まれた中身。閉じていなければ `None`。
    fn group(&mut self) -> Option<&'a str> {
        let close = match self.next()? {
            '{' => '}',
            '(' => ')',
            _ => '"',
        };
        let start = self.at;
        let mut depth = 0;
        loop {
            let end = self.at;
            match self.next()? {
                // `\{` は、文字としての括弧
                '\\' => drop(self.next()),
                c if c == close && depth == 0 => return Some(&self.text[start..end]),
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
    }

    fn entry(&mut self, key: &mut &'a str) -> Option<Fields> {
        let open = self.at;
        self.next();
        self.space();
        *key = self.take(|c| !c.is_whitespace() && !"{},=".contains(c));
        self.space();
        // 名前がなく、すぐ項目が始まっているもの
        if self.peek() == Some('=') {
            *key = "";
            self.at = open;
            return self.fields();
        }
        self.rest_of_fields()
    }

    fn fields(&mut self) -> Option<Fields> {
        self.next();
        self.rest_of_fields()
    }

    fn rest_of_fields(&mut self) -> Option<Fields> {
        let mut out = Fields::new();
        loop {
            self.take(|c| c.is_whitespace() || c == ',');
            if matches!(self.peek()?, '}' | ')') {
                self.next();
                return Some(out);
            }
            let name = self.word().to_lowercase();
            self.space();
            if name.is_empty() || self.next()? != '=' {
                return None;
            }
            let value = self.value()?;
            out.entry(name).or_insert(value);
        }
    }

    /// `#` でつないだ値。
    fn value(&mut self) -> Option<String> {
        let mut out = String::new();
        loop {
            self.space();
            if matches!(self.peek()?, '{' | '"') {
                out.push_str(self.group()?);
            } else {
                let word = self.word();
                if word.is_empty() {
                    return None;
                }
                // `jan` などの月の名前は、[`month`] で読む
                let known = self.strings.get(&word.to_lowercase());
                out.push_str(known.map_or(word, String::as_str));
            }
            self.space();
            if self.peek()? != '#' {
                return Some(out);
            }
            self.next();
        }
    }
}

/// メモ。`note` には、Zoteroなどが書誌情報の残りを入れるので読まない。
fn bib_memo(f: &Fields) -> String {
    let notes = ["annote", "annotation", "comment"]
        .iter()
        .filter_map(|n| f.get(*n));
    // 1行の長さで折り返しただけの改行と、段落の区切りを見分ける
    static PARAGRAPH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\n\s*\n|\\par\b|\\\\").unwrap());
    let notes = notes.flat_map(|s| PARAGRAPH.split(s)).map(detex);
    memo(&notes.collect::<Vec<_>>().join("\n"))
}

/// MendeleyとJabRefのコレクション。
fn bib_groups(f: &Fields) -> Vec<String> {
    let names = ["mendeley-groups", "groups"]
        .iter()
        .filter_map(|n| f.get(*n));
    let names = names.flat_map(|s| split(s, false));
    names.filter_map(|s| some(detex(s))).collect()
}

/// `file` の項目。`説明:場所:種類` を `;` でつないだもの（Zotero、Mendeley、JabRef）か、
/// 場所だけを並べたもの（Better BibTeX）。
fn bib_pdfs(value: &str) -> Vec<Link> {
    let value = value
        .replace(r"$\backslash$", r"\")
        .replace(r"{\textbackslash}", r"\")
        .replace(['{', '}'], "");
    let mut out = vec![];
    // エスケープを外しながら、`;` と `:` で分ける
    let (mut parts, mut part) = (vec![], String::new());
    let mut chars = value.chars().chain([';']).peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let known = chars.next_if(|c| r"\:;_&%#$ ".contains(*c));
                part.push(known.unwrap_or('\\'));
            }
            ':' => parts.push(std::mem::take(&mut part)),
            ';' => {
                parts.push(std::mem::take(&mut part));
                let mut link = Link::new();
                for (i, s) in parts.iter().enumerate().rev() {
                    let s = s.trim();
                    if !is_pdf(s) || s.starts_with("//") {
                        continue;
                    }
                    // `C:` の `:` がエスケープされていないとき
                    let drive = i.checked_sub(1).map(|i| parts[i].trim());
                    if let Some(d) = drive.filter(|d| d.len() == 1 && s.starts_with(['/', '\\'])) {
                        link.push(format!("{d}:{s}"));
                    }
                    link.push(s.to_owned());
                }
                parts.clear();
                if !link.is_empty() {
                    out.push(link);
                }
            }
            c => part.push(c),
        }
    }
    out
}

fn bib_biblio(kind: &str, f: &Fields) -> Biblio {
    let raw = |names: &[&str]| names.iter().find_map(|n| f.get(*n).and_then(some));
    let text = |names: &[&str]| raw(names).and_then(|s| some(detex(&s)));
    // DOIの `_` や `--` はそのままの意味なので、エスケープだけを外す
    let verbatim = |names: &[&str]| raw(names).map(|s| s.replace('\\', "").replace(['{', '}'], ""));
    let csl_type = match kind {
        "article" | "periodical" => "article-journal",
        "inproceedings" | "conference" | "proceedings" => "paper-conference",
        "incollection" | "inbook" | "bookinbook" | "suppbook" => "chapter",
        "book" | "mvbook" | "collection" | "booklet" | "manual" => "book",
        "phdthesis" | "mastersthesis" | "thesis" => "thesis",
        "techreport" | "report" => "report",
        "online" | "electronic" | "www" => "webpage",
        "dataset" => "dataset",
        "patent" => "patent",
        // プレプリントは、書き出すときも含めて `misc` になる
        _ => "article",
    };
    let mut title = text(&["title"]).unwrap_or_default();
    if let Some(s) = text(&["subtitle"]) {
        title = format!("{title}: {s}");
    }
    let issued = text(&["date", "year"]).and_then(|s| date(&s)).map(|mut d| {
        if d.month.is_none() {
            d.month = text(&["month"]).and_then(|m| month(&m));
        }
        if let (Some(m), None) = (d.month, d.day) {
            d.day = text(&["day"])
                .and_then(|s| s.parse().ok())
                .filter(|day| chrono::NaiveDate::from_ymd_opt(d.year, m, *day).is_some());
        }
        d
    });
    Biblio {
        csl_type: Some(csl_type.into()),
        title,
        authors: raw(&["author"])
            .map(|s| split(&s, true).into_iter().filter_map(bib_author).collect())
            .unwrap_or_default(),
        container_title: text(&[
            "journal",
            "journaltitle",
            "booktitle",
            "howpublished",
            "series",
        ])
        // Zoteroは `howpublished` にURLを入れる
        .filter(|s| !s.contains("://")),
        container_title_short: text(&["shortjournal", "journalabbreviation", "journal-abbrev"]),
        issued,
        volume: text(&["volume"]),
        issue: text(&["number", "issue"]),
        page: text(&["pages", "eid", "article-number"]).map(|s| s.replace(['–', '—'], "-")),
        publisher: text(&["publisher", "school", "institution", "organization"]),
        doi: verbatim(&["doi"])
            .and_then(|s| doi(&s))
            .or_else(|| doi_from_url(&verbatim(&["url", "howpublished"])?)),
        pmid: text(&["pmid"])
            .and_then(|s| pmid(&s))
            .or_else(|| identifiers::detect_pmid(&[text(&["note", "annote"])?])),
        abstract_text: text(&["abstract"]),
        keywords: text(&["keywords", "keyword"]).map_or(vec![], |s| split_keywords(&s)),
        retraction: None,
        extra: Default::default(),
    }
}

/// 括弧の外にある ` and `（`and` が真のとき）か、カンマで分ける。
fn split(s: &str, and: bool) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (vec![], 0, 0);
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        // 区切りとして使った部分
        if i < start {
            continue;
        }
        let len = match c {
            '\\' => {
                chars.next();
                0
            }
            '{' => {
                depth += 1;
                0
            }
            '}' => {
                depth -= 1;
                0
            }
            ',' if !and && depth == 0 => 1,
            c if and && depth == 0 && c.is_whitespace() => {
                let word = s[i..].trim_start();
                let is_and = word.get(..3).is_some_and(|w| w.eq_ignore_ascii_case("and"))
                    && word[3..].starts_with(char::is_whitespace);
                if is_and {
                    s[i..].len() - word.len() + 3
                } else {
                    0
                }
            }
            _ => 0,
        };
        if len > 0 {
            out.push(&s[start..i]);
            start = i + len;
        }
    }
    out.push(&s[start..]);
    out
}

fn bib_author(raw: &str) -> Option<Author> {
    let raw = raw.trim();
    // 全体が括弧に入っていれば団体名
    let inside = raw.strip_prefix('{').and_then(|s| s.strip_suffix('}'));
    if let Some(name) = inside
        && !name.contains(['{', '}'])
    {
        return literal(&detex(name));
    }
    let parts: Vec<String> = split(raw, false).into_iter().map(detex).collect();
    match &parts[..] {
        [name] if name.eq_ignore_ascii_case("others") => None,
        // 「名 姓」の順
        [name] => {
            let words: Vec<&str> = name.split_whitespace().collect();
            let cjk = |c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}');
            let n = words.len();
            if n < 2 {
                return literal(name);
            }
            // 日本語などの名前は「姓 名」の順に書かれる
            if name.contains(cjk) {
                return person(words[0], &words[1..].join(" "));
            }
            // `van der Berg` は、小文字の部分から後ろが姓
            let at = (1..n)
                .find(|i| words[*i].starts_with(char::is_lowercase))
                .unwrap_or(n - 1);
            person(&words[at..].join(" "), &words[..at].join(" "))
        }
        // 3つに分かれているときは「姓, Jr., 名」
        [family, .., given] => person(family, given),
        [] => None,
    }
}

/// LaTeXの書き方を、ふつうの文字に直す。
fn detex(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let text = untex(&chars, false);
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfc()
        .collect()
}

fn untex(s: &[char], mut math: bool) -> String {
    let mut out = String::new();
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        i += 1;
        match c {
            '\\' => command(s, &mut i, math, &mut out),
            '{' | '}' => {}
            '$' => math = !math,
            '^' | '_' if math => {}
            '~' => out.push(' '),
            '-' | '`' | '\'' => {
                let n = 1 + s[i..].iter().take_while(|x| **x == c).count();
                let (text, used) = match (c, n) {
                    ('-', 3..) => ("—", 3),
                    ('-', 2) => ("–", 2),
                    ('`', 2..) => ("“", 2),
                    ('\'', 2..) => ("”", 2),
                    ('`', _) => ("‘", 1),
                    ('-', _) => ("-", 1),
                    _ => ("'", 1),
                };
                out.push_str(text);
                i += used - 1;
            }
            c => out.push(c),
        }
    }
    out
}

/// `\` の後ろを読む。知らない命令は、名前だけを捨てて中身を残す。
fn command(s: &[char], i: &mut usize, math: bool, out: &mut String) {
    let Some(&c) = s.get(*i) else { return };
    let start = *i;
    *i += 1;
    if c.is_ascii_alphabetic() {
        while s.get(*i).is_some_and(char::is_ascii_alphabetic) {
            *i += 1;
        }
    }
    let name: String = s[start..*i].iter().collect();
    if let Some(mark) = accent(&name) {
        let arg = argument(s, i, math);
        let mut arg = arg.chars();
        match arg.next() {
            Some(base) => {
                // 点のない i と j に記号を付けると、ふつうの i と j に付けた形になる
                out.push(match base {
                    'ı' => 'i',
                    'ȷ' => 'j',
                    b => b,
                });
                out.push(mark);
                out.extend(arg);
            }
            // `\~{}` は、記号そのもの
            None => out.push_str(&name),
        }
        return;
    }
    if c.is_ascii_alphabetic() {
        // 命令の後ろの空白は、区切りであって文字ではない
        while s.get(*i).is_some_and(|c| c.is_whitespace()) {
            *i += 1;
        }
        if let Some(text) = symbol(&name) {
            out.push_str(text);
        }
        return;
    }
    match c {
        ',' | ';' | ':' | '\\' | ' ' => out.push(' '),
        '-' | '/' | '!' | '(' | ')' | '[' | ']' | '@' => {}
        c => out.push(c),
    }
}

/// 命令に渡す1つ分（括弧の中、命令、1文字のどれか）。
fn argument(s: &[char], i: &mut usize, math: bool) -> String {
    while s.get(*i).is_some_and(|c| c.is_whitespace()) {
        *i += 1;
    }
    let start = *i;
    let Some(&c) = s.get(start) else {
        return String::new();
    };
    *i += 1;
    if c == '\\' {
        let mut out = String::new();
        command(s, i, math, &mut out);
        return out;
    }
    if c == '{' {
        let mut depth = 1;
        while depth > 0
            && let Some(c) = s.get(*i)
        {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            *i += 1;
        }
    }
    untex(&s[start..*i], math)
}

/// 前の文字に付ける記号（Unicodeの結合文字）。
fn accent(name: &str) -> Option<char> {
    Some(match name {
        "`" => '\u{300}',
        "'" => '\u{301}',
        "^" => '\u{302}',
        "~" => '\u{303}',
        "=" => '\u{304}',
        "u" => '\u{306}',
        "." => '\u{307}',
        "\"" => '\u{308}',
        "r" => '\u{30a}',
        "H" => '\u{30b}',
        "v" => '\u{30c}',
        "d" => '\u{323}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        "b" => '\u{331}',
        _ => return None,
    })
}

fn symbol(name: &str) -> Option<&'static str> {
    const SYMBOLS: &[(&str, &str)] = &[
        ("ss", "ß"),
        ("o", "ø"),
        ("O", "Ø"),
        ("l", "ł"),
        ("L", "Ł"),
        ("ae", "æ"),
        ("AE", "Æ"),
        ("oe", "œ"),
        ("OE", "Œ"),
        ("aa", "å"),
        ("AA", "Å"),
        ("i", "ı"),
        ("j", "ȷ"),
        ("dh", "ð"),
        ("DH", "Ð"),
        ("dj", "đ"),
        ("DJ", "Đ"),
        ("th", "þ"),
        ("TH", "Þ"),
        ("alpha", "α"),
        ("beta", "β"),
        ("gamma", "γ"),
        ("delta", "δ"),
        ("epsilon", "ε"),
        ("varepsilon", "ε"),
        ("zeta", "ζ"),
        ("eta", "η"),
        ("theta", "θ"),
        ("iota", "ι"),
        ("kappa", "κ"),
        ("lambda", "λ"),
        ("mu", "μ"),
        ("nu", "ν"),
        ("xi", "ξ"),
        ("pi", "π"),
        ("rho", "ρ"),
        ("sigma", "σ"),
        ("tau", "τ"),
        ("upsilon", "υ"),
        ("phi", "φ"),
        ("varphi", "φ"),
        ("chi", "χ"),
        ("psi", "ψ"),
        ("omega", "ω"),
        ("Gamma", "Γ"),
        ("Delta", "Δ"),
        ("Theta", "Θ"),
        ("Lambda", "Λ"),
        ("Xi", "Ξ"),
        ("Pi", "Π"),
        ("Sigma", "Σ"),
        ("Phi", "Φ"),
        ("Psi", "Ψ"),
        ("Omega", "Ω"),
        ("textalpha", "α"),
        ("textbeta", "β"),
        ("textgamma", "γ"),
        ("textdelta", "δ"),
        ("textkappa", "κ"),
        ("textlambda", "λ"),
        ("textmu", "μ"),
        ("textomega", "ω"),
        ("times", "×"),
        ("texttimes", "×"),
        ("pm", "±"),
        ("textpm", "±"),
        ("cdot", "·"),
        ("textperiodcentered", "·"),
        ("sim", "∼"),
        ("approx", "≈"),
        ("leq", "≤"),
        ("le", "≤"),
        ("geq", "≥"),
        ("ge", "≥"),
        ("infty", "∞"),
        ("rightarrow", "→"),
        ("to", "→"),
        ("leftarrow", "←"),
        ("prime", "′"),
        ("circ", "°"),
        ("degree", "°"),
        ("textdegree", "°"),
        ("ldots", "…"),
        ("dots", "…"),
        ("textellipsis", "…"),
        ("backslash", "\\"),
        ("textbackslash", "\\"),
        ("textasciitilde", "~"),
        ("textasciicircum", "^"),
        ("textunderscore", "_"),
        ("textless", "<"),
        ("textgreater", ">"),
        ("textbar", "|"),
        ("textendash", "–"),
        ("textemdash", "—"),
        ("textquoteleft", "‘"),
        ("textquoteright", "’"),
        ("textquotedblleft", "“"),
        ("textquotedblright", "”"),
        ("textquotesingle", "'"),
        ("textregistered", "®"),
        ("texttrademark", "™"),
        ("textcopyright", "©"),
        ("S", "§"),
    ];
    SYMBOLS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex() {
        for (tex, plain) in [
            (
                r#"M{\"u}ller, \'Alvarez, \v{S}koda"#,
                "Müller, Álvarez, Škoda",
            ),
            (r"Garc{\'{\i}}a \O stergaard \c{c}a", "García Østergaard ça"),
            (
                r"{siRNA} \& {DNA:} a 50\% increase",
                "siRNA & DNA: a 50% increase",
            ),
            (r"Fe$_3$O$_4$ and $\alpha$-helix", "Fe3O4 and α-helix"),
            (r"\textit{In vivo} 5{\textquoteright}-end", "In vivo 5’-end"),
            (r"2546--2549 a_b a\_b \~{}x", "2546–2549 a_b a_b ~x"),
            (r"C:{\textbackslash}x \unknown{kept}", r"C:\x kept"),
        ] {
            assert_eq!(detex(tex), plain, "{tex}");
        }
    }

    #[test]
    fn places_of_pdfs() {
        for (value, expected) in [
            // Zotero
            (
                "Full Text PDF:files/12/Ono - 2020 - A.pdf:application/pdf;Snapshot:files/13/a.html:text/html",
                &["files/12/Ono - 2020 - A.pdf"][..],
            ),
            (
                r"a.pdf:C\:\\Users\\me\\Zotero\\a b.pdf:application/pdf",
                &[r"C:\Users\me\Zotero\a b.pdf"],
            ),
            // Better BibTeX
            (
                r"/home/me/a.pdf;/home/me/b\;c.PDF",
                &["/home/me/a.pdf", "/home/me/b;c.PDF"],
            ),
            // Mendeley
            (
                r":C$\backslash$:/Users/me/a{\_}b.pdf:pdf",
                &["C:/Users/me/a_b.pdf"],
            ),
            (":home/me/a.pdf:pdf", &["home/me/a.pdf"]),
            // エスケープされていないもの
            (r"C:\Users\me\a.pdf", &[r"C:\Users\me\a.pdf"]),
            ("https://example.com/a.pdf", &[]),
            ("", &[]),
        ] {
            let found = bib_pdfs(value);
            let first: Vec<_> = found.iter().map(|l| l[0].as_str()).collect();
            assert_eq!(first, expected, "{value}");
        }
        let ris = |v: &str| ris_pdfs(&[("L1".into(), v.into())]);
        assert_eq!(ris("files/1/a.pdf"), [["files/1/a.pdf"]]);
        assert_eq!(
            ris("internal-pdf://12/a.pdf internal-pdf://34/b.pdf"),
            [["internal-pdf://12/a.pdf"], ["internal-pdf://34/b.pdf"]]
        );
        assert!(ris("https://example.com/a.pdf").is_empty());
    }

    #[test]
    fn pdfs_are_found_from_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for p in ["files/1/a b.pdf", "My.Data/PDF/12/c.pdf"] {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"%PDF").unwrap();
        }
        let find = |s: &str| find_pdf(root, &vec![s.to_owned()]);
        assert!(find("files/1/a b.pdf").is_some());
        assert!(find("internal-pdf://12/c.pdf").is_some());
        let absolute = root
            .join("files/1/a b.pdf")
            .to_string_lossy()
            .replace('\\', "/");
        assert!(find(&absolute).is_some());
        let url = absolute.trim_start_matches('/').replace(' ', "%20");
        assert!(find(&format!("file:///{url}")).is_some());
        assert_eq!(find("files/1/none.pdf"), None);
        assert_eq!(find("files/1"), None);
        // ネットワークの場所は、あっても開かない
        if cfg!(windows) {
            let unc = format!(r"\\localhost\{}", absolute.replacen(':', "$", 1));
            assert_eq!(find(&unc), None);
        }
    }

    #[test]
    fn dates() {
        let d = |s| date(s).map(|d| (d.year, d.month, d.day));
        assert_eq!(d("2020"), Some((2020, None, None)));
        assert_eq!(d("2020/03/05/"), Some((2020, Some(3), Some(5))));
        assert_eq!(d("2020///Spring"), Some((2020, None, None)));
        assert_eq!(d("5 March 2020"), Some((2020, Some(3), None)));
        assert_eq!(d("2020-02-31"), Some((2020, Some(2), None)));
        assert_eq!(d("2020/2021"), Some((2020, None, None)));
        assert_eq!(d("in press"), None);
    }
}
