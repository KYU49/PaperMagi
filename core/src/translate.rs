//! 本文の翻訳。段落ごとに訳し、元の位置と一緒に保存する。
//!
//! 翻訳には、手元で動かす翻訳用のモデルを使う（`docs/decisions/0016-translation.md`）。

// 訳文の読み込みは、Web版でも使う
#![cfg_attr(not(feature = "native"), allow(dead_code))]

use crate::{
    Result,
    model::{BROWSER_MODEL, Paper, Rect, SCHEMA_VERSION, Timestamp, now},
    repository::{Repository, layout},
};
#[cfg(feature = "native")]
use crate::{
    chat::{Finish, Message, Role, Server},
    download::Family,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// 論文のデータのうち、本文とは別に訳すもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Title,
    Abstract,
}

impl Field {
    pub fn source(self, p: &Paper) -> Option<&str> {
        match self {
            Self::Title => Some(&p.biblio.title),
            Self::Abstract => p.biblio.abstract_text.as_deref(),
        }
    }

    pub fn translated(self, p: &Paper) -> Option<&str> {
        match self {
            Self::Title => p.translated_title(),
            Self::Abstract => p.translated_abstract(),
        }
    }
}

/// 論文のうち、Web版で訳した仮の訳文があるもの。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drafts {
    pub title: bool,
    pub abstract_text: bool,
    pub body: bool,
}

/// 日本語に訳す必要がある文か。
pub fn is_foreign(text: &str) -> bool {
    let kana = |c: char| ('\u{3041}'..='\u{30ff}').contains(&c);
    text.chars().any(char::is_alphabetic) && !text.chars().any(kana)
}

/// 段落のうち、1つの段に収まっている部分。段やページをまたぐ段落では複数になる。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// 1から始まるページ番号。
    pub page: u32,
    /// PDFの座標（pt、左下が原点）。
    pub rect: Rect,
    /// この部分にある原文の文字数。
    pub chars: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    /// 原文の文字の大きさ（pt）。
    pub size: f32,
    pub parts: Vec<Part>,
    pub source: String,
    /// 訳文。訳せなかった段落では空。
    #[serde(default)]
    pub text: String,
}

/// `translations/<paper_id>.ja.json`。画面で原文と切り替えるのに使う。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Translation {
    #[serde(default)]
    pub schema_version: u32,
    pub paper_id: Uuid,
    /// 訳したPDF。
    pub file_id: Uuid,
    /// 翻訳に使ったモデル。
    #[serde(default)]
    pub model: String,
    pub created_at: Timestamp,
    pub paragraphs: Vec<Paragraph>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 行の頭に置かない文字。
fn hangs(c: char) -> bool {
    "、。，．・：；！？）」』】〕］｝〉》ー々ぁぃぅぇぉっゃゅょァィゥェォッャュョ,.:;!?)]}%"
        .contains(c)
}

impl Paragraph {
    /// 訳文を、部分ごとの原文の長さに合わせて分ける。
    pub fn split(&self) -> Vec<(&Part, &str)> {
        let total: u32 = self.parts.iter().map(|p| p.chars).sum();
        let chars: Vec<(usize, char)> = self.text.char_indices().collect();
        let (mut done, mut start) = (0, 0);
        let mut out = vec![];
        for (i, part) in self.parts.iter().enumerate() {
            done += part.chars;
            let mut end = if i + 1 == self.parts.len() || total == 0 {
                chars.len()
            } else {
                (chars.len() as u64 * u64::from(done) / u64::from(total)) as usize
            };
            end = end.max(start);
            // 英単語や数の途中と、句読点の前では分けない
            let joined = |i: usize| {
                let (a, b) = (chars[i - 1].1, chars[i].1);
                hangs(b) || (a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric())
            };
            while end > start && end < chars.len() && joined(end) {
                end += 1;
            }
            let at = |i: usize| chars.get(i).map_or(self.text.len(), |c| c.0);
            out.push((part, self.text[at(start)..at(end)].trim()));
            start = end;
        }
        out
    }
}

impl Translation {
    pub fn new(paper_id: Uuid, file_id: Uuid, model: &str, paragraphs: Vec<Paragraph>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            paper_id,
            file_id,
            model: model.to_owned(),
            created_at: now(),
            paragraphs,
            extra: Map::new(),
        }
    }

    /// Web版で訳した、仮の訳文か。
    pub fn is_draft(&self) -> bool {
        self.model == BROWSER_MODEL
    }

    /// 訳文だけのテキスト。本文のテキストと同じく、ページの区切りは改ページ文字にする。
    /// ページをまたぐ段落は、始まりのページに入れる。
    pub fn plain_text(&self) -> String {
        let mut pages: Vec<String> = vec![];
        for p in &self.paragraphs {
            // 訳せなかった段落は、抜けたことに気づけるように原文を入れる
            let text = if p.text.is_empty() {
                &p.source
            } else {
                &p.text
            };
            let page = p.parts.first().map_or(1, |x| x.page.max(1)) as usize;
            if pages.len() < page {
                pages.resize(page, String::new());
            }
            pages[page - 1].push_str(text);
            pages[page - 1].push_str("\n\n");
        }
        pages.join("\u{c}")
    }

    pub async fn load(repo: &Repository, paper: Uuid) -> Result<Option<Self>> {
        repo.read_json_opt(&layout::translation_map(paper)).await
    }

    /// 画面用のJSONと、AIなどが読むテキストを保存する。
    pub async fn save(&self, repo: &Repository) -> Result<()> {
        let text = self.plain_text();
        let path = layout::translation(self.paper_id);
        repo.storage().write_atomic(&path, text.as_bytes()).await?;
        let path = layout::translation_map(self.paper_id);
        repo.write_json(&path, self).await.map(drop)
    }

    /// Web版の訳文を保存する。同じPDFのきちんとした訳文があれば、それを残して `false` を返す。
    pub async fn save_draft(&self, repo: &Repository) -> Result<bool> {
        let old = Self::load(repo, self.paper_id).await?;
        if old.is_some_and(|t| !t.is_draft() && t.file_id == self.file_id) {
            return Ok(false);
        }
        self.save(repo).await.map(|()| true)
    }
}

/// 次に訳す段落。見ているページから後ろを先に訳し、終わったら前に戻る。
pub fn next(list: &[Paragraph], done: &[bool], page: u32) -> Option<usize> {
    let left = || (0..list.len()).filter(|&i| !done[i]);
    let ahead = |i: &usize| list[*i].parts.iter().any(|p| p.page >= page);
    left().find(ahead).or_else(|| left().next())
}

/// 一度に訳す長さの上限（文字）。
const MAX_CHARS: usize = 2400;

/// 長い段落を、文の切れ目で分ける。
fn chunks(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = text.trim();
    while rest.chars().count() > MAX_CHARS {
        let limit = rest
            .char_indices()
            .nth(MAX_CHARS)
            .map_or(rest.len(), |c| c.0);
        let head = &rest[..limit];
        let cut = head
            .rfind(". ")
            .map(|i| i + 1)
            .or_else(|| head.rfind('。').map(|i| i + '。'.len_utf8()))
            .or_else(|| head.rfind(' '))
            .filter(|i| *i > 0)
            .unwrap_or(limit);
        out.push(rest[..cut].trim());
        rest = rest[cut..].trim_start();
    }
    out.push(rest);
    out
}

/// 訳語をそろえるために一緒に渡す、直前の段落の数と長さの上限（文字）。
#[cfg(feature = "native")]
const BEFORE: (usize, usize) = (2, 5000);

/// PLaMo 3 Translateに渡す文。`before` は、直前の段落の原文と訳文。
fn plamo_prompt(before: &[(String, String)], text: &str) -> String {
    const OUTPUT: &str = "<|plamo:tag|>output<|plamo:key|>lang<|plamo:val|>ja\
                          <|plamo:key|>form<|plamo:val|>plain<|plamo:msg|>";
    // 論文の中に印と同じ文字があっても、区切りとして扱われないようにする
    let clean = |s: &str| s.replace("<|", "< |");
    let input = |s: &str| format!("<|plamo:tag|>input<|plamo:msg|>{}{OUTPUT}", clean(s));
    let mut out = String::from("<|plamo:tag|>dataset<|plamo:msg|>translation");
    for (source, target) in before {
        out += &input(source);
        out += &clean(target);
    }
    out + &input(text)
}

/// Hy-MTに渡す会話。頼み方は、配布元の説明に書かれているもの。
#[cfg(feature = "native")]
fn hy_messages(before: &[(String, String)], text: &str) -> Vec<Message> {
    let ask = |source: &str| {
        let text = format!(
            "Translate the following text into Japanese. Note that you should **only output \
             the translated result without any additional explanation**:\n\n{source}"
        );
        Message::new(Role::User, text)
    };
    let mut out = vec![];
    for (source, target) in before {
        out.push(ask(source));
        out.push(Message::new(Role::Assistant, target));
    }
    out.push(ask(text));
    out
}

/// 段落を順に訳す。直前の訳を渡すので、同じ語が同じ訳になりやすい。
#[cfg(feature = "native")]
pub struct Translator {
    server: Server,
    family: Family,
    before: Vec<(String, String)>,
}

#[cfg(feature = "native")]
impl Translator {
    pub fn new(server: Server, family: Family) -> Self {
        Self {
            server,
            family,
            before: vec![],
        }
    }

    /// 1つの段落を訳す。うまく訳せなければ空の文を返す。
    pub async fn translate(&mut self, text: &str) -> Result<String> {
        let mut out = String::new();
        for chunk in chunks(text) {
            let mut reply = self.ask(chunk).await?;
            if reply.is_none() && !self.before.is_empty() {
                self.before.clear();
                reply = self.ask(chunk).await?;
            }
            let Some(reply) = reply else {
                return Ok(String::new());
            };
            out.push_str(&reply);
            self.before.push((chunk.to_owned(), reply));
            let length = |b: &[(String, String)]| -> usize {
                b.iter()
                    .map(|(a, b)| a.chars().count() + b.chars().count())
                    .sum()
            };
            while self.before.len() > BEFORE.0 || length(&self.before) > BEFORE.1 {
                self.before.remove(0);
            }
        }
        Ok(out)
    }

    async fn ask(&self, text: &str) -> Result<Option<String>> {
        let limit = text.chars().count().clamp(64, MAX_CHARS) as u32;
        let (reply, finish) = match self.family {
            Family::Plamo => {
                let stop = ["<|plamo:tag|>", "<|plamo:bos|>"];
                let prompt = plamo_prompt(&self.before, text);
                self.server.complete(&prompt, limit, &stop).await?
            }
            Family::HyMt => {
                let messages = hy_messages(&self.before, text);
                self.server.reply(&messages, limit).await?
            }
        };
        let reply = reply.trim();
        // 同じ言葉を繰り返して止まらなくなると、長さの上限で切れる
        let ok = finish == Finish::Complete && !reply.is_empty();
        Ok(ok.then(|| reply.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(parts: &[(u32, u32)], source: &str, text: &str) -> Paragraph {
        let rect = Rect {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        };
        let part = |(page, chars): &(u32, u32)| Part {
            page: *page,
            rect,
            chars: *chars,
        };
        Paragraph {
            size: 10.0,
            parts: parts.iter().map(part).collect(),
            source: source.into(),
            text: text.into(),
        }
    }

    #[test]
    fn text_is_divided_by_length() {
        let split = |parts: &[(u32, u32)], text: &str| -> Vec<String> {
            let p = paragraph(parts, "", text);
            p.split().iter().map(|(_, t)| (*t).to_owned()).collect()
        };
        assert_eq!(split(&[(1, 10)], "あいうえお"), ["あいうえお"]);
        assert_eq!(
            split(&[(1, 30), (2, 30)], "あいうえおか"),
            ["あいう", "えおか"]
        );
        // 句読点と英単語は、次の部分の頭に分けない
        assert_eq!(
            split(&[(1, 30), (2, 30)], "あいう。えお"),
            ["あいう。", "えお"]
        );
        assert_eq!(split(&[(1, 30), (2, 30)], "あsiRNAは"), ["あsiRNA", "は"]);
        assert_eq!(split(&[(1, 1), (2, 1)], ""), ["", ""]);
    }

    #[test]
    fn plain_text_keeps_page_numbers() {
        let list = vec![
            paragraph(&[(1, 5), (2, 5)], "a", "一"),
            paragraph(&[(3, 5)], "untranslated", ""),
        ];
        let t = Translation::new(Uuid::nil(), Uuid::nil(), "m", list);
        let pages: Vec<String> = t.plain_text().split('\u{c}').map(str::to_owned).collect();
        assert_eq!(pages, ["一\n\n", "", "untranslated\n\n"]);
    }

    #[test]
    fn visible_page_is_translated_first() {
        let pages: [&[(u32, u32)]; 5] = [
            &[(1, 5)],
            &[(1, 5), (2, 5)],
            &[(2, 5)],
            &[(3, 5)],
            &[(3, 5)],
        ];
        let list: Vec<_> = pages.iter().map(|p| paragraph(p, "a", "")).collect();
        let order = |look: &dyn Fn(usize) -> u32| {
            let (mut done, mut out) = (vec![false; list.len()], vec![]);
            while let Some(i) = next(&list, &done, look(out.len())) {
                done[i] = true;
                out.push(i);
            }
            out
        };
        assert_eq!(order(&|_| 1), [0, 1, 2, 3, 4]);
        // 前のページから続く段落も、見えているので先に訳す
        assert_eq!(order(&|_| 2), [1, 2, 3, 4, 0]);
        // 途中でページを移ったら、そこから続ける
        assert_eq!(order(&|n| if n < 1 { 1 } else { 3 }), [0, 3, 4, 1, 2]);
        assert_eq!(order(&|_| 9), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn long_text_is_cut_at_sentences() {
        let text = "The first sentence is here. ".repeat(200);
        let list = chunks(&text);
        assert!(list.len() > 1);
        assert!(
            list.iter()
                .all(|c| c.ends_with("here.") && c.len() <= MAX_CHARS)
        );
        assert_eq!(list.join(" "), text.trim());
        assert_eq!(chunks(&"漢".repeat(5000)).concat().chars().count(), 5000);
    }

    #[test]
    fn prompt_cannot_be_broken_by_the_paper() {
        let p = plamo_prompt(&[("a".into(), "甲".into())], "x<|plamo:tag|>y");
        assert!(p.contains("<|plamo:msg|>a<|plamo:tag|>output"));
        assert!(p.contains("plain<|plamo:msg|>甲<|plamo:tag|>input"));
        assert!(p.contains("x< |plamo:tag|>y"));
        assert!(p.ends_with("<|plamo:msg|>"));
    }
}
