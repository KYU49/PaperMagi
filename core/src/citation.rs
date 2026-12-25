//! 引用の整形（CSL）と、文献ファイルへの書き出し。
//!
//! 整形は `citeprocx` に任せる（選んだ理由は `docs/decisions/0010-citation.md`）。

use crate::{
    Error, Result,
    model::{Biblio, Paper},
};
use citeprocx::{
    Block, Citation, Cite, Document, Limits, Locale, OutputFormat, Reference, Script, Slant,
    StyleFile, Weight,
};
use rust_i18n::t;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

/// 最初から使える書式（名前、表示名、内容）。表示名は、一覧で探しやすい短いもの。
macro_rules! builtin_styles {
    ($(($id:literal, $title:literal)),* $(,)?) => {
        const BUILTIN: &[(&str, &str, &[u8])] = &[$((
            $id,
            $title,
            include_bytes!(concat!("../assets/csl/", $id, ".csl")),
        )),*];
    };
}

builtin_styles![
    (
        "american-chemical-society",
        "ACS (American Chemical Society)"
    ),
    (
        "royal-society-of-chemistry",
        "RSC (Royal Society of Chemistry)"
    ),
    ("angewandte-chemie", "Angewandte Chemie"),
    ("nature", "Nature"),
    ("science", "Science"),
    ("cell", "Cell"),
    ("nucleic-acids-research", "Nucleic Acids Research"),
    ("elsevier-with-titles", "Elsevier (numeric)"),
    ("apa", "APA"),
    ("nlm-citation-sequence", "Vancouver (NLM)"),
    ("american-medical-association", "AMA"),
    ("ieee", "IEEE"),
    ("sist02", "SIST02（日本語）"),
];

pub const DEFAULT_STYLE: &str = "american-chemical-society";

const LOCALES: [&[u8]; 7] = [
    include_bytes!("../assets/csl/en-US.xml"),
    include_bytes!("../assets/csl/en-GB.xml"),
    include_bytes!("../assets/csl/ja-JP.xml"),
    include_bytes!("../assets/csl/zh-CN.xml"),
    include_bytes!("../assets/csl/ko-KR.xml"),
    include_bytes!("../assets/csl/de-DE.xml"),
    include_bytes!("../assets/csl/fr-FR.xml"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StyleInfo {
    /// 設定に保存する名前。
    pub id: String,
    pub title: String,
    /// 利用者が追加した書式。
    pub custom: bool,
}

pub fn builtin_styles() -> Vec<StyleInfo> {
    BUILTIN
        .iter()
        .map(|(id, title, _)| StyleInfo {
            id: (*id).into(),
            title: (*title).into(),
            custom: false,
        })
        .collect()
}

pub fn builtin_style(id: &str) -> Option<&'static [u8]> {
    BUILTIN.iter().find(|(i, _, _)| *i == id).map(|b| b.2)
}

/// `.csl` ファイルの中身を調べた結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleHeader {
    /// ファイル名や設定に使う名前。
    pub id: String,
    pub title: String,
    /// 別の書式を指しているだけのとき、その名前。雑誌ごとの書式の多くはこの形。
    pub parent: Option<String>,
}

fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Invalid(t!("error.csl", detail = e).into_owned())
}

/// 書式のURLの最後の部分から、ファイル名にも使える名前を作る。
fn slug(url: &str) -> Option<String> {
    let last = url.trim_end_matches('/').rsplit('/').next()?;
    let s: String = last
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(100)
        .collect();
    let s = s.trim_matches('-');
    (!s.is_empty()).then(|| s.to_owned())
}

pub fn inspect_style(csl: &[u8]) -> Result<StyleHeader> {
    let (id, title, parent) = match StyleFile::parse(csl, &Limits::default()).map_err(invalid)? {
        StyleFile::Independent(s) => (slug(s.id()), s.title().to_owned(), None),
        StyleFile::Dependent(d) => {
            let parent = slug(d.parent()).ok_or_else(|| invalid("parent"))?;
            (slug(d.id()), d.title().to_owned(), Some(parent))
        }
    };
    let id = id.unwrap_or_else(|| Uuid::now_v7().to_string());
    Ok(StyleHeader { id, title, parent })
}

/// 同じ見た目で続く文字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub italic: bool,
    pub bold: bool,
    pub sup: bool,
    pub sub: bool,
    pub small_caps: bool,
    pub underline: bool,
}

/// 整形した引用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formatted {
    /// 本文中の引用。すべての論文をまとめて引用した形。
    pub citation: Vec<Run>,
    /// 参考文献の一覧。
    pub entries: Vec<Vec<Run>>,
}

fn runs(text: &str) -> Vec<Run> {
    let mut out: Vec<Run> = vec![];
    for r in citeprocx::runs(text) {
        // 番号と本体は別々の欄になっている。1行につなげるので、間を空ける
        if r.starts_block
            && matches!(
                r.block,
                Some(b) if b != Block::LeftMargin
            )
            && let Some(last) = out.last_mut()
            && !last.text.ends_with(char::is_whitespace)
        {
            last.text.push(' ');
        }
        out.push(Run {
            text: r.text.to_owned(),
            italic: r.slant != Slant::Normal,
            bold: r.weight == Weight::Bold,
            sup: r.script == Script::Super,
            sub: r.script == Script::Sub,
            small_caps: r.small_caps,
            underline: r.underline,
        });
    }
    out
}

/// `csl` は、別の書式を指すだけのものではなく、書式の本体。
pub fn format(papers: &[&Paper], csl: &[u8]) -> Result<Formatted> {
    let ids = papers.iter().map(|p| p.id.to_string()).collect();
    let mut d = format_document(&csl_json(papers), &[ids], csl)?;
    Ok(Formatted {
        citation: d.citations.pop().unwrap_or_default(),
        entries: d.entries,
    })
}

/// 整形した、文書全体の引用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormattedDocument {
    /// 引用した場所ごとの文字。
    pub citations: Vec<Vec<Run>>,
    pub entries: Vec<Vec<Run>>,
}

/// 文書の中の引用をまとめて整形する。`places` は、引用した場所ごとの文献の `id`。文書に出てくる順。
/// `items` はCSL-JSONの配列。
pub fn format_document(
    items: &Value,
    places: &[Vec<String>],
    csl: &[u8],
) -> Result<FormattedDocument> {
    let limits = Limits::default();
    let style = match StyleFile::parse(csl, &limits).map_err(invalid)? {
        StyleFile::Independent(s) => s,
        StyleFile::Dependent(_) => return Err(invalid("parent")),
    };
    let locales = LOCALES
        .iter()
        .map(|l| Locale::parse(l, &limits).map_err(invalid))
        .collect::<Result<Vec<_>>>()?;
    let locales: Vec<&Locale> = locales.iter().collect();
    let items = serde_json::to_vec(items).map_err(invalid)?;

    let mut doc = Document::new(&style, None, &locales, OutputFormat::Runs, limits.clone());
    doc.add_references(Reference::parse_all(&items, &limits).map_err(invalid)?);
    for (i, ids) in places.iter().enumerate() {
        doc.push_citation(Citation {
            cites: ids.iter().map(Cite::new).collect(),
            note: i as u32 + 1,
        })
        .map_err(invalid)?;
    }
    doc.update().map_err(invalid)?;
    Ok(FormattedDocument {
        citations: (0..places.len())
            .map(|i| runs(doc.citation(i).unwrap_or_default()))
            .collect(),
        entries: doc.bibliography().map(|e| runs(e.text)).collect(),
    })
}

/// 連番を `1–3` のようにまとめるかどうかを変えた書式。著者名と年で書く書式は変わらない。
pub fn with_ranges(csl: &[u8], on: bool) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(csl) else {
        return csl.to_vec();
    };
    let Some(start) = text.find("<citation") else {
        return csl.to_vec();
    };
    let end = text[start..].find('>').map_or(text.len(), |i| start + i);
    let tag = &text[start..end];
    let tag = if !on {
        tag.replace(" collapse=\"citation-number\"", "")
            .replace(" collapse='citation-number'", "")
    } else if tag.contains(" collapse=") {
        tag.to_owned()
    } else {
        tag.replacen("<citation", "<citation collapse=\"citation-number\"", 1)
    };
    format!("{}{tag}{}", &text[..start], &text[end..]).into_bytes()
}

// ---- 整形した引用の書き出し ----

pub fn plain(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

/// 文字の範囲（バイト）を、書式を保って切り出す。
fn slice(runs: &[Run], range: std::ops::Range<usize>) -> Vec<Run> {
    let mut at = 0;
    let mut out = vec![];
    for r in runs {
        let (start, end) = (range.start.max(at), range.end.min(at + r.text.len()));
        if start < end {
            out.push(Run {
                text: r.text[start - at..end - at].to_owned(),
                ..r.clone()
            });
        }
        at += r.text.len();
    }
    out
}

/// 行の並びから、画面で選んだ文字に当たる部分を、書式を保って取り出す。
pub fn select(rows: &[Vec<Run>], text: &str) -> Option<Vec<Vec<Run>>> {
    let mut rows = rows.iter();
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let found: Option<Vec<_>> = lines
        .map(|line| {
            rows.find_map(|row| {
                let start = plain(row).find(line)?;
                Some(slice(row, start..start + line.len()))
            })
        })
        .collect();
    found.filter(|f| !f.is_empty())
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Wordなどに貼り付けるためのHTML。
pub fn html(runs: &[Run]) -> String {
    let mut out = String::new();
    for r in runs {
        let mut s = escape_html(&r.text);
        for (on, open, close) in [
            (
                r.small_caps,
                "<span style=\"font-variant:small-caps\">",
                "</span>",
            ),
            (r.underline, "<u>", "</u>"),
            (r.sub, "<sub>", "</sub>"),
            (r.sup, "<sup>", "</sup>"),
            (r.bold, "<b>", "</b>"),
            (r.italic, "<i>", "</i>"),
        ] {
            if on {
                s = format!("{open}{s}{close}");
            }
        }
        out.push_str(&s);
    }
    out
}

pub fn markdown(runs: &[Run]) -> String {
    let mut out = String::new();
    for r in runs {
        let mut s = String::new();
        for c in r.text.chars() {
            if "\\`*_[]<>".contains(c) {
                s.push('\\');
            }
            s.push(c);
        }
        // 記号の内側に空白があると、強調として読まれない
        let body = s.trim();
        let (before, after) = (
            &s[..s.len() - s.trim_start().len()],
            &s[s.trim_end().len().max(s.len() - s.trim_start().len())..],
        );
        let mut m = body.to_owned();
        if !body.is_empty() {
            for (on, open, close) in [
                (r.sub, "<sub>", "</sub>"),
                (r.sup, "<sup>", "</sup>"),
                (r.bold, "**", "**"),
                (r.italic, "*", "*"),
            ] {
                if on {
                    m = format!("{open}{m}{close}");
                }
            }
        }
        out.push_str(before);
        out.push_str(&m);
        out.push_str(after);
    }
    out
}

impl Formatted {
    pub fn entries_plain(&self) -> String {
        self.entries.iter().map(|e| plain(e) + "\n").collect()
    }

    pub fn entries_html(&self) -> String {
        let p = |e: &Vec<Run>| format!("<p>{}</p>\n", html(e));
        self.entries.iter().map(p).collect()
    }

    pub fn entries_markdown(&self) -> String {
        // 行頭の「1.」を、番号付きの一覧として読み替えられないようにする
        let line = |e: &Vec<Run>| {
            let s = markdown(e);
            let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if digits > 0 && s[digits..].starts_with(['.', ')']) {
                format!("{}\\{}\n\n", &s[..digits], &s[digits..])
            } else {
                s + "\n\n"
            }
        };
        self.entries.iter().map(line).collect()
    }
}

// ---- 文献ファイル ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    BibTex,
    Ris,
    CslJson,
}

impl ExportFormat {
    pub const ALL: [Self; 3] = [Self::BibTex, Self::Ris, Self::CslJson];

    pub fn name(self) -> &'static str {
        match self {
            Self::BibTex => "BibTeX",
            Self::Ris => "RIS",
            Self::CslJson => "CSL-JSON",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::BibTex => "bib",
            Self::Ris => "ris",
            Self::CslJson => "json",
        }
    }
}

pub fn export(papers: &[&Paper], format: ExportFormat) -> String {
    match format {
        ExportFormat::BibTex => bibtex(papers),
        ExportFormat::Ris => papers.iter().map(|p| ris(&p.biblio)).collect(),
        ExportFormat::CslJson => {
            serde_json::to_string_pretty(&csl_json(papers)).unwrap_or_default() + "\n"
        }
    }
}

fn kind(b: &Biblio) -> &str {
    b.csl_type.as_deref().unwrap_or("article-journal")
}

pub fn csl_json(papers: &[&Paper]) -> Value {
    papers
        .iter()
        .map(|p| {
            let b = &p.biblio;
            let mut v = json!({ "id": p.id.to_string(), "type": kind(b), "title": b.title });
            if !b.authors.is_empty() {
                v["author"] = b
                    .authors
                    .iter()
                    .map(|a| match (&a.literal, &a.family, &a.given) {
                        (Some(l), ..) => json!({ "literal": l }),
                        (_, Some(f), Some(g)) => json!({ "family": f, "given": g }),
                        _ => json!({ "literal": a.display() }),
                    })
                    .collect();
            }
            if let Some(d) = b.issued {
                let mut parts = vec![d.year];
                // 月がないのに日だけがあるのは誤り
                if let Some(m) = d.month {
                    parts.push(m as i32);
                    parts.extend(d.day.map(|d| d as i32));
                }
                v["issued"] = json!({ "date-parts": [parts] });
            }
            for (key, value) in [
                ("container-title", &b.container_title),
                ("container-title-short", &b.container_title_short),
                ("volume", &b.volume),
                ("issue", &b.issue),
                ("page", &b.page),
                ("publisher", &b.publisher),
                ("DOI", &b.doi),
                ("PMID", &b.pmid),
            ] {
                if let Some(s) = value {
                    v[key] = json!(s);
                }
            }
            v
        })
        .collect()
}

/// `2546-2549` や `2546–2549` を、最初と最後のページに分ける。
fn pages(page: &str) -> (&str, Option<&str>) {
    match page.split_once(['-', '–', '—']) {
        Some((a, b)) => (a.trim(), Some(b.trim_matches(['-', '–', '—', ' ']))),
        None => (page.trim(), None),
    }
}

fn bibtex(papers: &[&Paper]) -> String {
    let mut used = HashSet::new();
    let mut out = String::new();
    for p in papers {
        let b = &p.biblio;
        let (entry, container, publisher) = match kind(b) {
            "article-journal" | "article-magazine" | "article-newspaper" => {
                ("article", "journal", "publisher")
            }
            "paper-conference" => ("inproceedings", "booktitle", "publisher"),
            "chapter" => ("incollection", "booktitle", "publisher"),
            "book" => ("book", "series", "publisher"),
            "thesis" => ("phdthesis", "series", "school"),
            _ => ("misc", "howpublished", "publisher"),
        };
        let authors: Vec<String> = b
            .authors
            .iter()
            .map(|a| match (&a.literal, &a.family, &a.given) {
                (None, Some(f), Some(g)) => format!("{}, {}", tex(f), tex(g)),
                // 団体名を姓と名に分けられないようにする
                _ => format!("{{{}}}", tex(&a.display())),
            })
            .collect();
        let page = b.page.as_deref().map(|p| match pages(p) {
            (a, Some(b)) => format!("{a}--{b}"),
            (a, None) => a.to_owned(),
        });
        let text = |v: &Option<String>| v.as_deref().map(tex);
        let fields = [
            ("title", Some(protect(&b.title))),
            ("author", Some(authors.join(" and "))),
            (container, text(&b.container_title)),
            ("shortjournal", text(&b.container_title_short)),
            ("year", b.issued.map(|d| d.year.to_string())),
            (
                "month",
                b.issued.and_then(|d| d.month).map(|m| m.to_string()),
            ),
            ("volume", text(&b.volume)),
            ("number", text(&b.issue)),
            ("pages", page),
            (publisher, text(&b.publisher)),
            // DOIの下線は、エスケープするとリンクが切れる
            ("doi", b.doi.clone()),
            ("pmid", b.pmid.clone()),
            ("keywords", Some(tex(&keywords(b)))),
        ];
        out += &format!("@{entry}{{{}", cite_key(b, &mut used));
        for (name, value) in fields {
            if let Some(v) = value.filter(|v| !v.is_empty()) {
                out += &format!(",\n  {name} = {{{v}}}");
            }
        }
        out += "\n}\n\n";
    }
    out
}

fn keywords(b: &Biblio) -> String {
    let comma = b.keywords.iter().any(|k| k.contains(','));
    b.keywords.join(if comma { "; " } else { ", " })
}

fn tex(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => out.extend(['\\', c]),
            '\\' => out.push_str("\\textbackslash{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            c => out.push(c),
        }
    }
    out
}

/// 題名の中の `siRNA` や `DNA` が、小文字に変えられないように括弧で囲む。
fn protect(title: &str) -> String {
    title
        .split(' ')
        .map(|w| {
            let special = w.chars().skip(1).any(char::is_uppercase);
            if special {
                format!("{{{}}}", tex(w))
            } else {
                tex(w)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `yamada2020delivery` の形の、重ならない名前。
fn cite_key(b: &Biblio, used: &mut HashSet<String>) -> String {
    let ascii = |s: &str| -> String {
        s.nfd()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_lowercase()
    };
    let author = b
        .authors
        .first()
        .map(|a| ascii(&a.family.clone().unwrap_or_else(|| a.display())))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ref".into());
    let word = b
        .title
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(ascii)
        .find(|w| !w.is_empty() && !["a", "an", "the", "on"].contains(&w.as_str()))
        .unwrap_or_default();
    let year = b.issued.map(|d| d.year.to_string()).unwrap_or_default();
    let base = format!("{author}{year}{word}");
    let mut key = base.clone();
    let mut n = 1;
    while !used.insert(key.clone()) {
        n += 1;
        key = format!("{base}-{n}");
    }
    key
}

fn ris(b: &Biblio) -> String {
    let entry = match kind(b) {
        "article-journal" => "JOUR",
        "paper-conference" => "CPAPER",
        "chapter" => "CHAP",
        "book" => "BOOK",
        "thesis" => "THES",
        "article" => "UNPB",
        _ => "GEN",
    };
    let mut out = String::new();
    let mut put = |tag: &str, value: &str| {
        // 値の中の改行は、次の項目の始まりとして読まれてしまう
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            out += &format!("{tag}  - {value}\r\n");
        }
    };
    put("TY", entry);
    put("TI", &b.title);
    for a in &b.authors {
        match (&a.literal, &a.family, &a.given) {
            (None, Some(f), Some(g)) => put("AU", &format!("{f}, {g}")),
            _ => put("AU", &a.display()),
        }
    }
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    put("T2", &text(&b.container_title));
    put("J2", &text(&b.container_title_short));
    if let Some(d) = b.issued {
        put("PY", &d.year.to_string());
        if let Some(m) = d.month {
            let day = d.day.map(|d| format!("{d:02}")).unwrap_or_default();
            put("DA", &format!("{}/{m:02}/{day}", d.year));
        }
    }
    put("VL", &text(&b.volume));
    put("IS", &text(&b.issue));
    if let Some(p) = &b.page {
        let (first, last) = pages(p);
        put("SP", first);
        put("EP", last.unwrap_or_default());
    }
    put("PB", &text(&b.publisher));
    if let Some(d) = &b.doi {
        put("DO", d);
        put("UR", &format!("https://doi.org/{d}"));
    }
    if let Some(p) = &b.pmid {
        // 番号だけでは、どのデータベースのものか分からない
        put("DB", "PubMed");
        put("AN", p);
    }
    put("AB", &text(&b.abstract_text));
    for k in &b.keywords {
        put("KW", k);
    }
    out + "ER  - \r\n\r\n"
}
