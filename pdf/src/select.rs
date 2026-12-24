//! マウスでの文字の選択。位置から文字を探し、選んだ範囲の文と矩形を求める。

use crate::{
    TextChar, ViewRect,
    search::{SearchText, merge_lines},
};
use std::ops::Range;

/// 選んだ文字。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selected {
    pub text: String,
    /// 行ごとの矩形。
    pub rects: Vec<ViewRect>,
}

/// 位置にいちばん近い、文字と文字の間（`chars` の添字）。同じ高さの行を優先する。
pub fn caret(chars: &[TextChar], x: f32, y: f32) -> Option<usize> {
    let (i, r) = nearest(chars, x, y)?;
    Some(if x > r.x + r.width / 2.0 { i + 1 } else { i })
}

fn nearest(chars: &[TextChar], x: f32, y: f32) -> Option<(usize, ViewRect)> {
    let away = |v: f32, from: f32, len: f32| (from - v).max(v - from - len).max(0.0);
    chars
        .iter()
        .enumerate()
        .filter_map(|(i, c)| Some((i, c.rect?)))
        .min_by(|(_, a), (_, b)| {
            let d = |r: &ViewRect| away(y, r.y, r.height) * 8.0 + away(x, r.x, r.width);
            d(a).total_cmp(&d(b))
        })
}

/// 位置が文字の上にあるか。
pub fn over_text(chars: &[TextChar], x: f32, y: f32) -> bool {
    chars
        .iter()
        .filter_map(|c| c.rect)
        .any(|r| x >= r.x - 2.0 && x <= r.x + r.width + 2.0 && y >= r.y && y <= r.y + r.height)
}

/// 位置にある単語の範囲。日本語では、同じ種類の文字が続く範囲。
pub fn word(chars: &[TextChar], x: f32, y: f32) -> Option<Range<usize>> {
    let class = |c: char| match c {
        'ぁ'..='ゟ' => 1,
        'ァ'..='ヿ' => 2,
        '々' | '一'..='鿿' => 3,
        c if c.is_alphanumeric() => 4,
        _ => 0,
    };
    let (i, _) = nearest(chars, x, y)?;
    let kind = class(chars[i].ch);
    if kind == 0 {
        return Some(i..i + 1);
    }
    let same = |c: &TextChar| c.rect.is_some() && class(c.ch) == kind;
    let start = chars[..i]
        .iter()
        .rposition(|c| !same(c))
        .map_or(0, |n| n + 1);
    let end = chars[i..]
        .iter()
        .position(|c| !same(c))
        .map_or(chars.len(), |n| i + n);
    Some(start..end)
}

pub fn select(chars: &[TextChar], range: Range<usize>) -> Selected {
    let range = range.start.min(chars.len())..range.end.min(chars.len());
    let chars = &chars[range];
    Selected {
        text: SearchText::new(chars).text().trim().to_owned(),
        rects: merge_lines(chars.iter().filter_map(|c| c.rect)),
    }
}

/// 矩形の中にある文。他のアプリで付けたハイライトの文を調べるのに使う。
pub fn text_in(chars: &[TextChar], rects: &[ViewRect]) -> String {
    let inside: Vec<TextChar> = chars
        .iter()
        .filter(|c| match c.rect {
            Some(r) => {
                let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
                rects
                    .iter()
                    .any(|q| x >= q.x && x <= q.x + q.width && y >= q.y && y <= q.y + q.height)
            }
            // 空白と改行は残す。続いた空白は1つにまとまる
            None => true,
        })
        .copied()
        .collect();
    SearchText::new(&inside).text().trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1文字10ptで、行の高さは20pt。
    fn page(s: &str) -> Vec<TextChar> {
        let (mut x, mut y) = (0.0, 0.0);
        s.chars()
            .map(|ch| {
                if ch == '\n' {
                    (x, y) = (0.0, y + 20.0);
                    return TextChar { ch, rect: None };
                }
                x += 10.0;
                let rect = (ch != ' ').then_some(ViewRect {
                    x: x - 10.0,
                    y,
                    width: 10.0,
                    height: 12.0,
                });
                TextChar { ch, rect }
            })
            .collect()
    }

    #[test]
    fn selects_across_lines() {
        let p = page("gene therapy\nin liver");
        let (a, b) = (
            caret(&p, 51.0, 5.0).unwrap(),
            caret(&p, 19.0, 25.0).unwrap(),
        );
        let s = select(&p, a..b);
        assert_eq!(s.text, "therapy in");
        assert_eq!(s.rects.len(), 2);
        // 行の右の余白から始めても、行末からになる
        assert_eq!(caret(&p, 500.0, 5.0), Some(12));
    }

    #[test]
    fn words() {
        let p = page("the siRNA, 遺伝子の発現");
        let w = |x| select(&p, word(&p, x, 5.0).unwrap()).text;
        assert_eq!(w(55.0), "siRNA");
        assert_eq!(w(125.0), "遺伝子");
        assert_eq!(w(145.0), "の");
    }

    #[test]
    fn columns_are_not_joined() {
        // 段組みで、左の段の最後と右の段の最初が同じ高さにある
        let mut p = page("left");
        for (i, ch) in "right".chars().enumerate() {
            let x = 200.0 + 10.0 * i as f32;
            p.push(TextChar {
                ch,
                rect: Some(ViewRect {
                    x,
                    y: 0.0,
                    width: 10.0,
                    height: 12.0,
                }),
            });
        }
        assert_eq!(select(&p, 0..9).rects.len(), 2);
    }

    #[test]
    fn text_inside_a_highlight() {
        let p = page("gene therapy\nin liver");
        let r = ViewRect {
            x: 48.0,
            y: 0.0,
            width: 74.0,
            height: 12.0,
        };
        assert_eq!(text_in(&p, &[r]), "therapy");
    }
}
