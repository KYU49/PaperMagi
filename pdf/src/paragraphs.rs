//! 本文を段落に分ける。翻訳する単位と、訳文を重ねる位置を決めるのに使う。
//!
//! PDFには段落の情報がないので、行の並び、文字の大きさ、字下げから推し量る。
//! 図の中の文字、数式、柱やページ番号、参考文献は、訳しても読みやすくならないので除く。

use crate::{PageSize, TextChar, ViewRect, search::SearchText};
use papermagi_core::translate::{Paragraph, Part};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

#[derive(Clone)]
pub(crate) struct Line {
    pub chars: Range<usize>,
    pub rect: ViewRect,
    pub size: f32,
    pub text: String,
}

struct Block {
    page: usize,
    lines: Vec<Line>,
    rect: ViewRect,
    size: f32,
    text: String,
}

/// 行の途中で、これより離れていたら別の行とみなす（文字の大きさに対する比）。
const COLUMN_GAP: f32 = 1.5;

fn right(r: &ViewRect) -> f32 {
    r.x + r.width
}

pub(crate) fn bottom(r: &ViewRect) -> f32 {
    r.y + r.height
}

pub(crate) fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

pub(crate) fn lines(chars: &[TextChar]) -> Vec<Line> {
    let mut starts: Vec<usize> = vec![];
    // 行の高さの基準にする文字（上付きや下付きではないもの）と、直前の文字
    let mut current: Option<(ViewRect, ViewRect)> = None;
    for (i, c) in chars.iter().enumerate() {
        let Some(r) = c.rect.filter(|r| r.height > 0.0) else {
            continue;
        };
        let same = current.is_some_and(|(base, last)| {
            let overlap = bottom(&base).min(bottom(&r)) - base.y.max(r.y);
            let size = base.height.max(r.height);
            overlap > 0.3 * base.height.min(r.height)
                && r.x > last.x - 0.5 * size
                && r.x < right(&last) + COLUMN_GAP * size
        });
        if !same {
            starts.push(i);
        }
        let base = match current {
            Some((base, _)) if same && base.height >= r.height => base,
            _ => r,
        };
        current = Some((base, r));
    }
    let ends = starts.iter().skip(1).copied().chain([chars.len()]);
    let ranges = starts.iter().copied().zip(ends).map(|(a, b)| a..b);
    ranges
        .filter_map(|range| {
            let rects = || chars[range.clone()].iter().filter_map(|c| c.rect);
            let size = median(rects().map(|r| r.height).collect());
            // 段落の頭の大きな飾り文字で、行の高さが変わらないようにする
            let rect = rects()
                .filter(|r| r.height <= 1.5 * size)
                .reduce(ViewRect::union)?;
            Some(Line {
                rect,
                size,
                text: SearchText::new(&chars[range.clone()])
                    .text()
                    .trim()
                    .to_owned(),
                chars: range,
            })
        })
        .collect()
}

/// 文の終わりか。後ろに付いた引用番号や括弧は除いて調べる。
fn ends_sentence(text: &str) -> bool {
    let noise = |c: char| c.is_ascii_digit() || c.is_whitespace() || "–−-,‡†*§)]\"”’'»".contains(c);
    let end = |c: char| ".!?:;。．！？".contains(c);
    if text.trim_end_matches(noise).ends_with(end) {
        return true;
    }
    // 「cells.5k,9」のような、文字の混ざった引用番号
    let Some((before, number)) = text.rsplit_once('.') else {
        return false;
    };
    let digit = |c: char| c.is_ascii_digit();
    !before.ends_with(digit)
        && number.starts_with(digit)
        && number.len() <= 16
        && number.chars().all(|c| noise(c) || c.is_ascii_lowercase())
        && !number.contains(' ')
}

fn starts_lowercase(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_lowercase)
}

/// 番号と記号を除いて、小文字にした見出し。
fn heading_key(text: &str) -> String {
    let t = text.trim_start_matches(|c: char| !c.is_alphabetic());
    // 「I. INTRODUCTION」のローマ数字
    let t = match t.split_once(". ") {
        Some((n, rest)) if n.chars().all(|c| "IVX".contains(c)) => rest,
        _ => t,
    };
    t.trim_end_matches(|c: char| !c.is_alphabetic())
        .to_lowercase()
}

pub(crate) fn is_heading(text: &str) -> bool {
    const WORDS: [&str; 24] = [
        "abstract",
        "summary",
        "introduction",
        "background",
        "results",
        "discussion",
        "results and discussion",
        "method",
        "methods",
        "materials and methods",
        "methods and materials",
        "experimental",
        "experimental section",
        "experimental procedures",
        "experimental details",
        "conclusion",
        "conclusions",
        "related work",
        "limitations",
        "evaluation",
        "experiments",
        "appendix",
        "supplementary material",
        "supporting information",
    ];
    WORDS.contains(&heading_key(text).as_str()) || is_references(text)
}

pub(crate) fn is_references(text: &str) -> bool {
    const WORDS: [&str; 7] = [
        "references",
        "references and notes",
        "notes and references",
        "bibliography",
        "literature cited",
        "works cited",
        "参考文献",
    ];
    text.chars().count() < 40 && WORDS.contains(&heading_key(text).as_str())
}

impl Block {
    fn new(page: usize, line: Line) -> Self {
        Self {
            page,
            rect: line.rect,
            size: line.size,
            lines: vec![line],
            text: String::new(),
        }
    }

    /// `line` が、同じ段落の次の行か。
    fn accepts(&self, line: &Line) -> bool {
        let last = &self.lines[self.lines.len() - 1];
        let size = self.size;
        let ratio = line.size / size;
        if !(0.88..=1.14).contains(&ratio) || is_heading(&last.text) || is_heading(&line.text) {
            return false;
        }
        let step = |a: &Line, b: &Line| bottom(&b.rect) - bottom(&a.rect);
        let down = step(last, line);
        let usual = match &self.lines[..] {
            [.., a, b] => step(a, b) * 1.25,
            _ => size * 1.8,
        };
        if down < 0.4 * size || down > usual.max(size) {
            return false;
        }
        let (a, b) = (self.rect, line.rect);
        let overlap = right(&a).min(right(&b)) - a.x.max(b.x);
        if overlap < 0.5 * a.width.min(b.width) {
            return false;
        }
        let centered = |a: &ViewRect, b: &ViewRect| {
            (a.x + a.width / 2.0 - b.x - b.width / 2.0).abs() < 0.3 * size
        };
        let indent = b.x - a.x;
        if self.lines.len() == 1 {
            // 2行目から下げる書き方（箇条書きなど）では、1行目が右端まで続いている
            return indent < 0.7 * size || right(&a) > right(&b) - size || centered(&a, &b);
        }
        let short = right(&last.rect) < right(&a) - 2.0 * size;
        if short && ends_sentence(&last.text) {
            return false;
        }
        // 字下げは新しい段落の始まり。2行目から下げている段落では、2行目と比べる
        let body = self.lines[1].rect.x;
        b.x - body < 0.7 * size || centered(&last.rect, &b)
    }

    fn push(&mut self, line: Line) {
        self.rect = self.rect.union(line.rect);
        self.lines.push(line);
    }

    /// 次の段やページにある `next` に、文が続いているか。
    fn continues(&self, next: &Self) -> bool {
        if ends_sentence(&self.text) || !(0.93..=1.07).contains(&(next.size / self.size)) {
            return false;
        }
        if starts_lowercase(&next.text) {
            return true;
        }
        let full = |b: &Self| {
            b.lines.len() >= 2
                && right(&b.lines[b.lines.len() - 1].rect) > right(&b.rect) - 1.5 * b.size
        };
        let indented = next.lines.len() < 2 || next.lines[0].rect.x > next.rect.x + 0.5 * next.size;
        full(self) && !indented
    }
}

/// ページの上下で繰り返される、雑誌名や著者名など。
fn running(blocks: &[Block], pages: &[(PageSize, Vec<TextChar>)]) -> HashSet<usize> {
    let key = |b: &Block| -> String {
        let letters = b.text.chars().filter(|c| c.is_alphabetic());
        letters.flat_map(char::to_lowercase).collect()
    };
    let edge = |b: &Block| {
        let h = pages[b.page].0.height;
        b.lines.len() <= 2 && (bottom(&b.rect) < h * 0.1 || b.rect.y > h * 0.9)
    };
    let mut seen: HashMap<String, HashSet<usize>> = HashMap::new();
    for b in blocks.iter().filter(|b| edge(b)) {
        seen.entry(key(b)).or_default().insert(b.page);
    }
    let repeated = |b: &Block| seen.get(&key(b)).is_some_and(|p| p.len() > 1);
    let hits = blocks.iter().enumerate();
    hits.filter(|(_, b)| edge(b) && repeated(b))
        .map(|(i, _)| i)
        .collect()
}

/// [`running`] に当たる行。
pub(crate) fn running_lines(
    lines: &[(usize, Line)],
    pages: &[(PageSize, Vec<TextChar>)],
) -> HashSet<usize> {
    let blocks: Vec<Block> = lines
        .iter()
        .map(|(page, l)| {
            let mut b = Block::new(*page, l.clone());
            b.text = l.text.clone();
            b
        })
        .collect();
    running(&blocks, pages)
}

/// 著者名や所属の並びか。訳すと、読み方の分からない名前に勝手な漢字が当たる。
fn is_names(text: &str, first_page: bool) -> bool {
    let words = text.split_whitespace().filter_map(|w| {
        let mut letters = w.chars().filter(|c| c.is_alphabetic());
        let first = letters.next()?;
        letters.next().map(|_| first.is_uppercase())
    });
    let (mut capital, mut total) = (0, 0);
    for upper in words {
        capital += usize::from(upper);
        total += 1;
    }
    let listed = text.contains([',', '*', '†', '‡', '§', '¶'])
        || (first_page && (text.contains(" and ") || text.contains(" & ")));
    // 「3.2 Synthesis, Purification」のような見出し
    let numbered = text
        .split_once(' ')
        .is_some_and(|(n, _)| n.contains('.') && n.starts_with(|c: char| c.is_ascii_digit()));
    let prose = text.ends_with('.') && text.matches(',').count() < 3;
    listed && !numbered && !prose && capital * 10 > total * 7
}

/// 雑誌の飾りや、投稿の日付と連絡先か。
fn is_boilerplate(text: &str) -> bool {
    const STARTS: [&str; 10] = [
        "received",
        "accepted",
        "published online",
        "cite this",
        "view article online",
        "check for updates",
        "open access",
        "downloaded",
        "e-mail",
        "email",
    ];
    let text = text.trim_start_matches(|c: char| !c.is_alphabetic());
    let text = text.to_lowercase();
    // 「Received wisdom says ...」のような本文は残す
    let short = text.len() < 120 || text.contains('@');
    short && !text.ends_with('.') && STARTS.iter().any(|s| text.starts_with(s))
}

/// 訳す意味のある文か。
fn worth(text: &str, size: f32, body: f32) -> bool {
    let count = |f: fn(char) -> bool| text.chars().filter(|c| f(*c)).count();
    let total = count(|c| !c.is_whitespace()).max(1);
    let letters = count(char::is_alphabetic);
    let kana = count(|c| matches!(c, 'ぁ'..='ヿ'));
    let han = count(|c| matches!(c, '一'..='鿿'));
    // もともと日本語の文
    if kana * 10 >= total {
        return false;
    }
    if han >= 10 {
        return true;
    }
    if is_heading(text) {
        return !is_references(text);
    }
    if letters * 10 < total * 6 || is_boilerplate(text) {
        return false;
    }
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .collect();
    if size > body * 1.15 {
        // 1語だけなら、「COMMUNICATION」のような記事の種類が多い
        let numbered = text.starts_with(|c: char| c.is_ascii_digit());
        return words.len() >= 2 || (numbered && letters >= 4);
    }
    words.len() >= 3
}

/// 全ページの文字から、訳す段落を取り出す。
pub fn paragraphs(pages: &[(PageSize, Vec<TextChar>)]) -> Vec<Paragraph> {
    let mut blocks: Vec<Block> = vec![];
    for (page, (_, chars)) in pages.iter().enumerate() {
        for line in lines(chars) {
            match blocks.last_mut() {
                Some(b) if b.page == page && b.accepts(&line) => b.push(line),
                _ => blocks.push(Block::new(page, line)),
            }
        }
    }
    for b in &mut blocks {
        b.text = join(&pages[b.page].1, &b.lines);
    }
    // いちばん多くの文字に使われている大きさを、本文の大きさとする
    let mut sizes: HashMap<i32, usize> = HashMap::new();
    for l in blocks.iter().flat_map(|b| &b.lines) {
        *sizes.entry((l.size * 2.0).round() as i32).or_default() += l.chars.len();
    }
    let body = sizes.iter().max_by_key(|(s, n)| (**n, **s));
    let body = body.map_or(10.0, |(s, _)| *s as f32 / 2.0);

    let skip = running(&blocks, pages);
    // 最初のページでいちばん大きい文字は題名
    let first = blocks.iter().filter(|b| b.page == 0);
    let title = first.map(|b| b.size).fold(0.0, f32::max) * 0.92;
    let mut out: Vec<Vec<Block>> = vec![];
    // 文が続いているかを調べる、直前の本文の段落
    let mut open: Option<usize> = None;
    let mut references = false;
    for (i, b) in blocks.into_iter().enumerate() {
        if skip.contains(&i) {
            continue;
        }
        if is_heading(&b.text) {
            references = is_references(&b.text);
        }
        let is_title = b.page == 0 && b.size >= title;
        if references || (!is_title && !is_heading(&b.text) && is_names(&b.text, b.page == 0)) {
            continue;
        }
        let is_body = (0.92..=1.08).contains(&(b.size / body))
            && (b.lines.len() > 1 || b.text.chars().count() >= 30);
        if is_body
            && let Some(o) = open
            && let Some(last) = out[o].last()
            && b.page <= last.page + 1
            && last.continues(&b)
        {
            out[o].push(b);
            continue;
        }
        if worth(&b.text, b.size, body) {
            if is_body {
                open = Some(out.len());
            }
            out.push(vec![b]);
        }
    }
    out.into_iter()
        .map(|blocks| Paragraph {
            size: (blocks[0].size * 10.0).round() / 10.0,
            source: join_blocks(pages, &blocks),
            parts: blocks
                .iter()
                .map(|b| Part {
                    page: b.page as u32 + 1,
                    rect: pages[b.page].0.rect_to_pdf(&b.rect),
                    chars: b.text.chars().count() as u32,
                })
                .collect(),
            text: String::new(),
        })
        .collect()
}

const BREAK: TextChar = TextChar {
    ch: '\n',
    rect: None,
};

/// 行をつなげて1つの文にする。ハイフンで分けた単語もつなぐ。
fn join(chars: &[TextChar], lines: &[Line]) -> String {
    joined(lines.iter().map(|l| &chars[l.chars.clone()]))
}

fn join_blocks(pages: &[(PageSize, Vec<TextChar>)], blocks: &[Block]) -> String {
    joined(blocks.iter().flat_map(|b| {
        let chars = &pages[b.page].1;
        b.lines.iter().map(|l| &chars[l.chars.clone()])
    }))
}

pub(crate) fn joined<'a>(lines: impl Iterator<Item = &'a [TextChar]>) -> String {
    let mut all = vec![];
    for l in lines {
        all.extend_from_slice(l);
        all.push(BREAK);
    }
    SearchText::new(&all).text().trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: f32 = 10.0;

    /// 文字の幅が高さの半分の、1行。
    fn line(out: &mut Vec<TextChar>, x: f32, y: f32, size: f32, text: &str) {
        for (i, ch) in text.chars().enumerate() {
            let rect = (ch != ' ').then_some(ViewRect {
                x: x + size / 2.0 * i as f32,
                y,
                width: size / 2.0,
                height: size,
            });
            out.push(TextChar { ch, rect });
        }
    }

    /// 40文字（200pt）で折り返した段落。最初の行は字下げする。次の行の高さを返す。
    fn body(out: &mut Vec<TextChar>, x: f32, mut y: f32, indent: bool, text: &str) -> f32 {
        let mut rest = text;
        let mut left = if indent { x + SIZE } else { x };
        while !rest.is_empty() {
            let max = if left > x { 38 } else { 40 };
            let cut = if rest.len() <= max {
                rest.len()
            } else {
                rest[..=max].rfind(' ').unwrap()
            };
            line(out, left, y, SIZE, &rest[..cut]);
            rest = rest[cut..].trim_start();
            (left, y) = (x, y + 12.0);
        }
        y
    }

    fn sources(pages: Vec<Vec<TextChar>>) -> Vec<String> {
        let size = PageSize::upright(600.0, 800.0);
        let pages: Vec<_> = pages.into_iter().map(|p| (size, p)).collect();
        paragraphs(&pages).into_iter().map(|p| p.source).collect()
    }

    const A: &str = "The cells were washed twice with cold buffer and then incubated for one hour at room temperature.";
    const B: &str = "After that the samples were analyzed by gel electrophoresis and the bands were quantified.";

    #[test]
    fn indents_separate_paragraphs() {
        let mut p = vec![];
        let y = body(&mut p, 50.0, 100.0, true, A);
        body(&mut p, 50.0, y, true, B);
        assert_eq!(sources(vec![p]), [A, B]);
    }

    #[test]
    fn sentences_continue_across_columns_and_pages() {
        let text = format!("{A} {B} {A}");
        let words: Vec<&str> = text.split(' ').collect();
        let (first, rest) = words.split_at(10);
        let (second, third) = rest.split_at(18);
        let mut one = vec![];
        body(&mut one, 50.0, 700.0, false, &first.join(" "));
        body(&mut one, 320.0, 100.0, false, &second.join(" "));
        // 間に図の説明があっても続ける
        line(
            &mut one,
            320.0,
            400.0,
            7.0,
            "Fig. 1 Results of the binding assay in cells.",
        );
        let mut two = vec![];
        body(&mut two, 50.0, 100.0, false, &third.join(" "));
        let size = PageSize::upright(600.0, 800.0);
        let list = paragraphs(&[(size, one), (size, two)]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].source, text);
        let pages: Vec<u32> = list[0].parts.iter().map(|p| p.page).collect();
        assert_eq!(pages, [1, 1, 2]);
        // PDFの座標は左下が原点
        assert_eq!(list[0].parts[2].rect.y1, 700.0);
    }

    #[test]
    fn leaves_out_what_is_not_prose() {
        let page = |n: usize| {
            let mut p = vec![];
            line(
                &mut p,
                50.0,
                20.0,
                8.0,
                &format!("{n} Journal of Tests of Things"),
            );
            p
        };
        let mut one = page(1);
        line(
            &mut one,
            50.0,
            60.0,
            18.0,
            "Delivery of Oligonucleotides, Part One",
        );
        line(&mut one, 50.0, 90.0, 11.0, "Taro Yamada * and Jane Doe");
        line(&mut one, 400.0, 40.0, 15.0, "COMMUNICATION");
        line(
            &mut one,
            400.0,
            100.0,
            7.0,
            "Received 8th January 2020, Accepted 31st March 2020",
        );
        line(
            &mut one,
            400.0,
            120.0,
            7.0,
            "Department of Tests, University of Things, Nagoya, Japan.",
        );
        let y = body(&mut one, 50.0, 130.0, true, A);
        line(&mut one, 50.0, y + 40.0, SIZE, "x = 1.25 + 3 (4)");
        line(&mut one, 300.0, y + 40.0, SIZE, "Time (h)");
        let mut two = page(2);
        line(&mut two, 50.0, 80.0, SIZE, "Results and Discussion");
        body(&mut two, 50.0, 92.0, true, B);
        line(&mut two, 50.0, 300.0, SIZE, "References");
        body(
            &mut two,
            50.0,
            312.0,
            false,
            "1. Smith and others wrote about this before us in some journal.",
        );
        assert_eq!(
            sources(vec![one, two]),
            [
                "Delivery of Oligonucleotides, Part One",
                A,
                "Results and Discussion",
                B
            ]
        );
    }

    #[test]
    fn japanese_is_not_translated() {
        let mut p = vec![];
        line(
            &mut p,
            50.0,
            100.0,
            SIZE,
            "細胞に導入した核酸の量を測定した結果を示す。",
        );
        assert!(sources(vec![p]).is_empty());
    }

    #[test]
    fn sentence_ends() {
        for t in [
            "done.",
            "in cells.12",
            "cells.5k,9",
            "(see Fig. 1).",
            "した。",
        ] {
            assert!(ends_sentence(t), "{t}");
        }
        for t in ["the", "in 2020", "recognition of"] {
            assert!(!ends_sentence(t), "{t}");
        }
    }
}
