//! 書誌情報からPDFのファイル名を作る。
//!
//! 書式は `{title}` などの項目と、`[...]` で囲んだ省略できる部分からなる。`[...]` の中の項目が
//! 1つでも空なら、その部分を丸ごと省く（例: `[{year}_]{title}` は、年が不明なら `題名` だけになる）。
//!
//! ファイル名は見やすさのためのもので、PDFの識別には使わない。識別には `PaperFile::id` を使う。

use crate::{
    Error, Result,
    model::{Biblio, FileRole},
};
use rust_i18n::t;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub const PRESETS: &[(&str, &str)] = &[
    ("year-journal-title", "[{year}_][{journal}_]{title}"),
    ("title-year-journal", "{title}[_{year}][_{journal}]"),
    ("author-year-title", "[{author}_][{year}_]{title}"),
    (
        "author-year-journal-title",
        "[{author}_][{year}_][{journal}_]{title}",
    ),
    (
        "year-journal_short-title",
        "[{year}_][{journal_short}_]{title}",
    ),
    (
        "author-year-journal_short-title",
        "[{author}_][{year}_][{journal_short}_]{title}",
    ),
];

pub const DEFAULT_TEMPLATE: &str = PRESETS[0].1;

/// 名前の長さの上限。Windowsのパス全体の制限（260文字）と、Linuxのファイル名の制限（255バイト）に、
/// フォルダ名や拡張子、重複を避ける文字列が加わっても収まる値にする。
const MAX_CHARS: usize = 120;
const MAX_BYTES: usize = 200;

/// `{title}` に使う題名の長さ。見分けがつけばよいので、冒頭の数語だけにする。
const SHORT_TITLE_WORDS: usize = 6;
const SHORT_TITLE_CHARS: usize = 50;
/// 日本語などは語に分けられず、1文字の情報量も多いので、文字数で区切る。
const SHORT_TITLE_CJK_CHARS: usize = 25;

const FIELDS: &[&str] = &[
    "title",
    "title_full",
    "year",
    "journal",
    "journal_short",
    "author",
    "authors",
    "volume",
    "issue",
    "page",
    "doi",
    "pmid",
];

/// プリセット名なら書式に置き換え、書式として正しいか確かめる。
pub fn resolve_template(input: &str) -> Result<String> {
    let t = PRESETS
        .iter()
        .find(|(name, _)| *name == input)
        .map_or(input, |(_, t)| t);
    parse(t)?;
    Ok(t.to_owned())
}

enum Part {
    Text(String),
    Field(String),
    Optional(Vec<Part>),
}

fn parse(template: &str) -> Result<Vec<Part>> {
    let bad = |m: String| Error::Invalid(t!("error.template", detail = m).into_owned());
    let mut out = vec![];
    let mut group: Option<Vec<Part>> = None;
    let mut chars = template.chars();
    let mut has_field = false;
    while let Some(c) = chars.next() {
        let part = match c {
            '{' => {
                let name: String = chars.by_ref().take_while(|c| *c != '}').collect();
                if !FIELDS.contains(&name.as_str()) {
                    return Err(bad(t!(
                        "error.template_field",
                        name = name,
                        fields = FIELDS.join(", ")
                    )
                    .into_owned()));
                }
                has_field = true;
                Part::Field(name)
            }
            '[' if group.is_none() => {
                group = Some(vec![]);
                continue;
            }
            ']' if group.is_some() => Part::Optional(group.take().unwrap_or_default()),
            '[' | ']' | '}' => {
                return Err(bad(t!("error.template_unpaired", char = c).into_owned()));
            }
            c => Part::Text(c.to_string()),
        };
        group.as_mut().unwrap_or(&mut out).push(part);
    }
    if group.is_some() {
        return Err(bad(t!("error.template_unclosed").into_owned()));
    }
    if !has_field {
        return Err(bad(t!("error.template_no_field").into_owned()));
    }
    Ok(out)
}

fn field(name: &str, b: &Biblio, title_chars: usize) -> String {
    let opt = |s: &Option<String>| s.clone().unwrap_or_default();
    let family = |a: &crate::model::Author| a.family.clone().unwrap_or_else(|| a.display());
    let raw = match name {
        "title" | "title_full" => b.title.clone(),
        "year" => b.issued.map(|d| d.year.to_string()).unwrap_or_default(),
        "journal" => opt(&b.container_title),
        // 略誌名が分からなければ、正式な誌名を使う
        "journal_short" => opt(&b
            .container_title_short
            .clone()
            .or_else(|| b.container_title.clone())),
        "author" => b.authors.first().map(family).unwrap_or_default(),
        "authors" => match b.authors.as_slice() {
            [] => String::new(),
            [a] => family(a),
            [a, b] => format!("{}, {}", family(a), family(b)),
            [a, ..] => format!("{} et al", family(a)),
        },
        "volume" => opt(&b.volume),
        "issue" => opt(&b.issue),
        "page" => opt(&b.page),
        "doi" => opt(&b.doi),
        _ => opt(&b.pmid),
    };
    let s = sanitize(&raw);
    match name {
        "title" => cut_title(&short_title(&s), title_chars),
        "title_full" => cut_title(&s, title_chars),
        _ => cut(&s, 60),
    }
}

/// WindowsやクラウドのフォルダでOSごとに使えない文字を置き換え、空白をそろえる。
fn sanitize(s: &str) -> String {
    let s: String = s
        .nfc()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(s: &str, max: usize) -> String {
    s.chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// 題名の冒頭の数語。「… with」のように、前置詞などで終わらないようにする。
fn short_title(s: &str) -> String {
    const DANGLING: &[&str] = &[
        "a", "an", "and", "as", "at", "by", "for", "from", "in", "into", "is", "of", "on", "or",
        "the", "their", "to", "using", "via", "with",
    ];
    let cjk = s.chars().filter(|c| crate::text_index::is_cjk(*c)).count();
    if cjk * 3 > s.chars().count() {
        return cut_title(s, SHORT_TITLE_CJK_CHARS);
    }
    let words: Vec<&str> = s.split(' ').collect();
    let head = words[..words.len().min(SHORT_TITLE_WORDS)].join(" ");
    let head = cut_title(&head, SHORT_TITLE_CHARS);
    if head.len() == s.len() {
        return head;
    }
    let mut out = head.as_str();
    while let Some((rest, last)) = out.rsplit_once(' ') {
        if !DANGLING.contains(&last.to_lowercase().as_str()) {
            break;
        }
        out = rest;
    }
    out.trim_end_matches([' ', '-', ',']).to_owned()
}

/// 題名を縮める。英単語の途中では切らない。日本語は空白で区切られないので、文字数だけで切る。
fn cut_title(s: &str, max: usize) -> String {
    let short = cut(s, max);
    let next = s.chars().nth(max);
    let in_word = next.is_some_and(|c| c.is_ascii_alphanumeric())
        && short.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '-');
    let short = match short.rfind(' ') {
        // 空白がほとんどない題名では、短くなりすぎるので単語の途中でも切る
        Some(i) if in_word && i > short.len() / 2 => &short[..i],
        _ => &short,
    };
    if next.is_some() {
        short.trim_end_matches([' ', '-', ',']).to_owned()
    } else {
        short.to_owned()
    }
}

fn render(parts: &[Part], b: &Biblio, title_chars: usize) -> (String, bool) {
    let mut out = String::new();
    let mut complete = true;
    for p in parts {
        match p {
            Part::Text(t) => out.push_str(t),
            Part::Field(name) => {
                let v = field(name, b, title_chars);
                complete &= !v.is_empty();
                out.push_str(&v);
            }
            Part::Optional(inner) => {
                if let (s, true) = render(inner, b, title_chars) {
                    out.push_str(&s);
                }
            }
        }
    }
    (out, complete)
}

/// 拡張子を除いたファイル名。長すぎるときは、年や誌名が消えないように題名を縮める。
pub fn stem(template: &str, biblio: &Biblio, role: FileRole) -> Result<String> {
    let parts = parse(template)?;
    let suffix = if role == FileRole::Supporting {
        "_SI"
    } else {
        ""
    };
    let fits = |s: &str| {
        s.chars().count() + suffix.len() <= MAX_CHARS && s.len() + suffix.len() <= MAX_BYTES
    };
    let mut title_chars = MAX_CHARS;
    let mut name = render(&parts, biblio, title_chars).0;
    while !fits(&name) && title_chars > 10 {
        title_chars -= 1;
        name = render(&parts, biblio, title_chars).0;
    }
    while !fits(&name) {
        name.pop();
    }
    // 書式に直接書かれた文字も含めて、もう一度確かめる
    let name = sanitize(&name);
    let name = name
        .trim_start_matches(['.', ' ', '_'])
        .trim_end_matches(['.', ' ', '_']);
    Ok(format!("{}{suffix}", usable(name)))
}

/// OSが特別に扱う名前を避ける。
fn usable(name: &str) -> String {
    let name = if name.is_empty() { "untitled" } else { name };
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.ends_with(|c: char| c.is_ascii_digit()));
    format!("{}{name}", if reserved { "_" } else { "" })
}

/// PDF以外のファイルの名前。元の名前をなるべく残す。`id` を渡すと、ほかと重ならない名前にする。
pub fn attachment(original: &str, id: Option<Uuid>) -> String {
    let name = sanitize(original);
    // 先頭の「.」は隠しファイルになる。末尾の「.」と空白は、Windowsでは消える
    let name = usable(
        name.trim_start_matches(['.', ' '])
            .trim_end_matches(['.', ' ']),
    );
    let (stem, extension) = match name.rsplit_once('.') {
        // 長すぎるものは、拡張子ではない
        Some((s, e)) if e.len() <= 10 => (s, format!(".{e}")),
        _ => (&*name, String::new()),
    };
    let mut stem = cut(stem, MAX_CHARS);
    while stem.len() + extension.len() > MAX_BYTES {
        stem.pop();
    }
    let stem = id.map_or_else(|| stem.clone(), |id| disambiguated(&stem, id));
    format!("{stem}{extension}")
}

/// 同じ名前のPDFがあるときの名前。連番だと端末ごとに違う結果になりうるので、IDの一部を付ける。
pub fn disambiguated(stem: &str, file_id: Uuid) -> String {
    format!("{stem}_{}", &file_id.simple().to_string()[24..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Author, IssuedDate};

    fn biblio() -> Biblio {
        Biblio {
            title: "siRNA: what's next?".into(),
            authors: vec![Author {
                family: Some("山田".into()),
                ..Default::default()
            }],
            container_title: Some("Nature".into()),
            issued: Some(IssuedDate {
                year: 2024,
                month: None,
                day: None,
            }),
            ..Default::default()
        }
    }

    fn name(template: &str, b: &Biblio) -> String {
        stem(&resolve_template(template).unwrap(), b, FileRole::Main).unwrap()
    }

    #[test]
    fn renders_presets() {
        let b = biblio();
        assert_eq!(
            name("year-journal-title", &b),
            "2024_Nature_siRNA- what's next-"
        );
        assert_eq!(
            name("title-year-journal", &b),
            "siRNA- what's next-_2024_Nature"
        );
        assert_eq!(
            name("author-year-title", &b),
            "山田_2024_siRNA- what's next-"
        );
        assert_eq!(
            stem("{title}", &b, FileRole::Supporting).unwrap(),
            "siRNA- what's next-_SI"
        );
    }

    #[test]
    fn uses_short_journal_name_or_falls_back() {
        let b = Biblio {
            container_title: Some("Chemical Communications".into()),
            ..biblio()
        };
        let p = "[{year}_][{journal_short}]";
        assert_eq!(name(p, &b), "2024_Chemical Communications");
        let b = Biblio {
            container_title_short: Some("Chem. Commun.".into()),
            ..b
        };
        assert_eq!(name(p, &b), "2024_Chem. Commun");
        assert_eq!(
            name("year-journal_short-title", &b),
            "2024_Chem. Commun._siRNA- what's next-"
        );
    }

    #[test]
    fn omits_missing_parts() {
        let b = Biblio {
            title: "T".into(),
            ..Default::default()
        };
        for (preset, _) in PRESETS {
            assert_eq!(name(preset, &b), "T", "{preset}");
        }
        assert_eq!(name("{doi}", &b), "untitled");
    }

    #[test]
    fn shortens_title_but_keeps_the_rest() {
        for title in ["very long title ".repeat(30), "とても長い題名".repeat(30)] {
            let n = name(
                "{title_full}_{year}_{journal}",
                &Biblio { title, ..biblio() },
            );
            assert!(n.ends_with("_2024_Nature"), "{n}");
            assert!(n.chars().count() <= MAX_CHARS && n.len() <= MAX_BYTES);
        }
    }

    #[test]
    fn title_is_only_the_first_few_words() {
        let t = |s: &str| {
            name(
                "{title}",
                &Biblio {
                    title: s.into(),
                    ..Default::default()
                },
            )
        };
        assert_eq!(
            t("Effects of X on the stability of Y in cells"),
            "Effects of X on the stability"
        );
        assert_eq!(
            t("Synthesis and properties of modified DNA with RNA"),
            "Synthesis and properties of modified DNA"
        );
        assert_eq!(
            t("One two three four five of the seven"),
            "One two three four five"
        );
        assert_eq!(t("What is it for"), "What is it for");
        assert_eq!(t(&"遺伝子の解析".repeat(10)).chars().count(), 25);
    }

    #[test]
    fn does_not_cut_words() {
        let title = "alpha beta gamma-delta ".repeat(10);
        let n = name(
            "{title}",
            &Biblio {
                title,
                ..Default::default()
            },
        );
        assert!(
            ["alpha", "beta", "gamma-delta"]
                .iter()
                .any(|w| n.ends_with(&format!(" {w}"))),
            "{n}"
        );
        assert_eq!(cut_title("abc-def", 7), "abc-def");
        assert_eq!(cut_title("とても長い題名", 4), "とても長");
    }

    #[test]
    fn avoids_names_windows_rejects() {
        let t = |s: &str| {
            name(
                "{title}",
                &Biblio {
                    title: s.into(),
                    ..Default::default()
                },
            )
        };
        assert_eq!(t("CON"), "_CON");
        assert_eq!(t("../etc/passwd"), "-etc-passwd");
        assert_eq!(t("End of story..."), "End of story");
    }

    #[test]
    fn rejects_bad_templates() {
        for t in [
            "{foo}",
            "[{title}",
            "{title}]",
            "[[{title}]]",
            "fixed",
            "",
            "{title",
        ] {
            // 閉じていない `{title` は、末尾までを項目名として読めるので許す
            assert_eq!(resolve_template(t).is_ok(), t == "{title", "{t}");
        }
    }
}
