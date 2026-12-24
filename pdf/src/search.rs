//! 開いているPDFの中の検索。

use crate::{TextChar, ViewRect};
use regex::{Regex, RegexBuilder};
use rust_i18n::t;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
}

/// 検索語を正規表現にする。正規表現として正しくなければ、利用者に見せる説明を返す。
pub fn compile(query: &str, options: SearchOptions) -> Result<Regex, String> {
    let pattern = if options.regex {
        query.to_owned()
    } else {
        // 行の折り返しは空白として扱うので、空白の数の違いは無視する
        query
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+")
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => t!("error.regex_too_big").into_owned(),
            _ => t!("error.regex").into_owned(),
        })
}

/// 検索しやすい形にした1ページ分の文字。
pub struct SearchText {
    text: String,
    /// `text` の各文字の開始位置と、画面上の位置。
    chars: Vec<(usize, Option<ViewRect>)>,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3005..=0x3007 | 0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff)
}

impl SearchText {
    /// 改行は空白にする。ただし、日本語の途中とハイフンで分けた単語の途中ではつなげる。
    pub fn new(chars: &[TextChar]) -> Self {
        let mut out = Self {
            text: String::new(),
            chars: vec![],
        };
        let mut push = |c: char, r| {
            out.chars.push((out.text.len(), r));
            out.text.push(c);
        };
        let mut i = 0;
        let mut last = ' ';
        while i < chars.len() {
            let TextChar { ch, rect } = chars[i];
            // pdfiumは、行末で単語を分けるハイフンをこの2つの文字で返す
            let soft_hyphen = matches!(ch, '\u{2}' | '\u{fffe}' | '\u{ad}');
            if soft_hyphen || ch.is_whitespace() || ch.is_control() {
                let next = chars[i..].iter().position(|c| {
                    !c.ch.is_whitespace()
                        && !c.ch.is_control()
                        && c.ch != '\u{fffe}'
                        && c.ch != '\u{ad}'
                });
                let Some(next) = next.map(|n| i + n) else {
                    break;
                };
                let line_break = chars[i..next].iter().any(|c| matches!(c.ch, '\r' | '\n'));
                let joined = soft_hyphen || (line_break && is_cjk(last) && is_cjk(chars[next].ch));
                if !joined {
                    push(' ', None);
                    last = ' ';
                }
                i = next;
                continue;
            }
            push(ch, rect);
            last = ch;
            i += 1;
        }
        out
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 該当箇所ごとの矩形。行をまたぐ箇所は、行ごとに分かれる。
    pub fn find(&self, pattern: &Regex) -> Vec<Vec<ViewRect>> {
        pattern
            .find_iter(&self.text)
            .filter(|m| !m.is_empty())
            .map(|m| {
                let start = self.chars.partition_point(|(at, _)| *at < m.start());
                let end = self.chars.partition_point(|(at, _)| *at < m.end());
                merge_lines(self.chars[start..end].iter().filter_map(|(_, r)| *r))
            })
            .filter(|rects| !rects.is_empty())
            .collect()
    }
}

/// 文字が縦に並んでいるか（縦書きや、横倒しの表）。
pub(crate) fn is_vertical(rects: &[ViewRect]) -> bool {
    let (mut across, mut down) = (0, 0);
    for w in rects.windows(2) {
        let (dx, dy) = (
            (w[0].x + w[0].width / 2.0 - w[1].x - w[1].width / 2.0).abs(),
            (w[0].y + w[0].height / 2.0 - w[1].y - w[1].height / 2.0).abs(),
        );
        if dx > dy {
            across += 1;
        } else {
            down += 1;
        }
    }
    down > across
}

fn transpose(r: ViewRect) -> ViewRect {
    ViewRect {
        x: r.y,
        y: r.x,
        width: r.height,
        height: r.width,
    }
}

/// 文字の矩形を、行ごとにまとめる。
pub(crate) fn merge_lines(rects: impl Iterator<Item = ViewRect>) -> Vec<ViewRect> {
    let rects: Vec<ViewRect> = rects.collect();
    let vertical = is_vertical(&rects);
    let turn = |r: ViewRect| if vertical { transpose(r) } else { r };
    let mut out: Vec<ViewRect> = vec![];
    for r in rects.into_iter().map(turn) {
        let same_line = |l: &ViewRect| {
            let height = l.height.max(r.height);
            // 前の文字との隙間。横倒しの文字は、逆向きに並ぶこともある
            let gap = (r.x - l.x - l.width).max(l.x - r.x - r.width);
            (l.y + l.height / 2.0 - r.y - r.height / 2.0).abs() < height / 2.0
                // 段組みの隣の段とはつなげない
                && gap < height * 3.0
        };
        match out.last_mut() {
            Some(l) if same_line(l) => *l = l.union(r),
            _ => out.push(r),
        }
    }
    out.into_iter().map(turn).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `\n` で行を変えながら、1文字10ptで並べる。
    fn page(s: &str) -> SearchText {
        let (mut x, mut y) = (0.0, 0.0);
        let chars: Vec<TextChar> = s
            .chars()
            .map(|ch| {
                if ch == '\n' {
                    (x, y) = (0.0, y + 20.0);
                    return TextChar { ch, rect: None };
                }
                x += 10.0;
                TextChar {
                    ch,
                    rect: Some(ViewRect {
                        x: x - 10.0,
                        y,
                        width: 10.0,
                        height: 12.0,
                    }),
                }
            })
            .collect();
        SearchText::new(&chars)
    }

    fn count(text: &str, q: &str, case_sensitive: bool, regex: bool) -> usize {
        page(text)
            .find(
                &compile(
                    q,
                    SearchOptions {
                        case_sensitive,
                        regex,
                    },
                )
                .unwrap(),
            )
            .len()
    }

    #[test]
    fn options() {
        assert_eq!(count("DNA dna Dna", "dna", false, false), 3);
        assert_eq!(count("DNA dna Dna", "dna", true, false), 1);
        assert_eq!(count("a.c abc", "a.c", false, false), 1);
        assert_eq!(count("a.c abc", "a.c", false, true), 2);
        assert_eq!(count("abc", "x*", false, true), 0);
        assert!(
            compile(
                "(",
                SearchOptions {
                    regex: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(compile("(", SearchOptions::default()).is_ok());
    }

    #[test]
    fn matches_across_lines() {
        let hit = page("gene\ntherapy").find(&compile("gene therapy", Default::default()).unwrap());
        assert_eq!(hit[0].len(), 2);
        assert_eq!(
            hit[0][0],
            ViewRect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 12.0
            }
        );
        assert_eq!(count("遺伝\n子", "遺伝子", false, false), 1);
        assert_eq!(count("expres\u{fffe}\nsion", "expression", false, false), 1);
    }
}
