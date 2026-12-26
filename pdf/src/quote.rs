//! AIが写した本文を、PDFの中から探す。
//!
//! 写した文は、改行やハイフン、合字、記号の書き方がPDFと違うので、文字と数字だけを比べる。

use crate::TextChar;
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

/// 少し違う文を同じとみなす、違う文字の割合（1/8）と、そのために必要な長さ。
const TOLERANCE: usize = 8;
const LONG: usize = 24;
/// ページや図をまたぐ文を分けるときの、1つの部分の最短の長さ。
const PIECE: usize = 12;
const PIECES: usize = 4;

/// 見つけた場所。`ranges` は、そのページの文字の添字。
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub page: usize,
    pub ranges: Vec<Range<usize>>,
}

struct Page<'a> {
    chars: &'a [TextChar],
    letters: Vec<char>,
    /// `letters` の各文字の、`chars` での位置。
    at: Vec<usize>,
}

/// 1つの論文の、全部のページ。
pub struct Quotes<'a> {
    pages: Vec<Page<'a>>,
    /// すでに見つけた場所。同じ文をもう一度探したら、次の場所を返す。
    used: Vec<(usize, usize)>,
}

fn letters(c: char) -> impl Iterator<Item = char> {
    c.nfkd()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
}

/// 文の前後に付いている記号の数。
fn marks(text: impl Iterator<Item = char>) -> usize {
    text.take_while(|c| !c.is_alphanumeric())
        .filter(|c| !c.is_whitespace())
        .count()
}

impl<'a> Quotes<'a> {
    pub fn new(pages: &'a [Vec<TextChar>]) -> Self {
        let page = |chars: &'a Vec<TextChar>| {
            let all = chars.iter().enumerate();
            let (letters, at) = all
                .flat_map(|(i, c)| letters(c.ch).map(move |l| (l, i)))
                .unzip();
            Page { chars, letters, at }
        };
        Self {
            pages: pages.iter().map(page).collect(),
            used: vec![],
        }
    }

    /// `quote` のある場所。ページをまたぐ文は、ページごとに分ける。`hint` は、ありそうなページ。
    pub fn find(&mut self, quote: &str, hint: Option<usize>) -> Vec<Found> {
        let q: Vec<char> = quote.chars().flat_map(letters).collect();
        if q.is_empty() || self.pages.is_empty() {
            return vec![];
        }
        let hint = hint.unwrap_or(0).min(self.pages.len() - 1);
        let mut order: Vec<usize> = (0..self.pages.len()).collect();
        order.sort_by_key(|p| p.abs_diff(hint));
        // 単語の途中から始まる場所は、ほかのページにもなければ使う
        let exact = |used: &[(usize, usize)]| {
            let all = order.iter().filter_map(|p| {
                let (part, r) = self.exact(*p, &q, 0, used)?;
                Some((part, vec![(*p, r)]))
            });
            all.min_by_key(|(part, _)| *part).map(|(_, found)| found)
        };
        let mut parts = exact(&self.used).or_else(|| exact(&[]));
        if parts.is_none() && q.len() >= LONG {
            let similar = |p: &usize| Some((*p, self.similar(*p, &q)?));
            let best = order.iter().filter_map(similar);
            parts = best
                .min_by_key(|(_, (distance, _))| *distance)
                .map(|(p, (_, r))| vec![(p, r)])
                .or_else(|| order.iter().find_map(|p| self.split(*p, &q)));
        }
        let Some(parts) = parts else { return vec![] };
        self.used.push((parts[0].0, parts[0].1.start));

        let (first, last) = (0, parts.len() - 1);
        let mut out: Vec<Found> = vec![];
        for (i, (page, r)) in parts.into_iter().enumerate() {
            let p = &self.pages[page];
            let mut range = p.at[r.start]..p.at[r.end - 1] + 1;
            let mark = |c: &&TextChar| !c.ch.is_alphanumeric() && c.rect.is_some();
            if i == first {
                let n = marks(quote.chars());
                let before = p.chars[..range.start].iter().rev();
                range.start -= before.take(n).take_while(mark).count();
            }
            if i == last {
                let n = marks(quote.chars().rev());
                let after = p.chars[range.end..].iter();
                range.end += after.take(n).take_while(mark).count();
            }
            match out.last_mut().filter(|f| f.page == page) {
                Some(f) => f.ranges.push(range),
                None => out.push(Found {
                    page,
                    ranges: vec![range],
                }),
            }
        }
        out
    }

    /// 同じ文字の並び。真なら、単語の途中から始まるか、途中で終わる。
    fn exact(
        &self,
        page: usize,
        q: &[char],
        from: usize,
        used: &[(usize, usize)],
    ) -> Option<(bool, Range<usize>)> {
        let p = &self.pages[page];
        let whole = |s: usize, e: usize| {
            let joined = |a: usize, b: usize| {
                let (a, b) = (p.at[a], p.at[b]);
                let latin =
                    |i: usize| p.chars[i].ch.is_alphanumeric() && (p.chars[i].ch as u32) < 0x2e80;
                b == a + 1 && latin(a) && latin(b)
            };
            !(s > 0 && joined(s - 1, s)) && !(e < p.at.len() && joined(e - 1, e))
        };
        let mut part = None;
        for s in from..(p.letters.len() + 1).saturating_sub(q.len()) {
            if p.letters[s..s + q.len()] != *q || used.contains(&(page, s)) {
                continue;
            }
            if whole(s, s + q.len()) {
                return Some((false, s..s + q.len()));
            }
            part.get_or_insert((true, s..s + q.len()));
        }
        part
    }

    /// 引用の番号が抜けているなど、少しだけ違う並び。違う文字の数も返す。
    fn similar(&self, page: usize, q: &[char]) -> Option<(usize, Range<usize>)> {
        let text = &self.pages[page].letters;
        // `q` の先頭からの、違う文字の数と、始まりの位置。始まりはどこでもよい
        let mut row: Vec<(usize, usize)> = (0..=q.len()).map(|i| (i, 0)).collect();
        let mut best: Option<(usize, Range<usize>)> = None;
        for (j, c) in text.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = (0, j + 1);
            for i in 1..=q.len() {
                let change = (diagonal.0 + usize::from(q[i - 1] != *c), diagonal.1);
                let extra = (row[i].0 + 1, row[i].1);
                let lack = (row[i - 1].0 + 1, row[i - 1].1);
                diagonal = row[i];
                row[i] = change.min(extra).min(lack);
            }
            let (distance, start) = row[q.len()];
            let better = best.as_ref().is_none_or(|(d, _)| distance < *d);
            if distance <= q.len() / TOLERANCE && better {
                best = Some((distance, start..j + 1));
            }
        }
        best
    }

    /// 改ページや図で分かれている文。
    fn split(&self, page: usize, q: &[char]) -> Option<Vec<(usize, Range<usize>)>> {
        let (mut out, mut rest, mut page, mut from) = (vec![], q, page, 0);
        while !rest.is_empty() {
            if out.len() == PIECES {
                return None;
            }
            // いちばん長く一致するところまでを、1つの部分にする
            let piece = |page: usize, from: usize| {
                let (mut ok, mut ng) = (PIECE.min(rest.len()), rest.len() + 1);
                let mut found = self.exact(page, &rest[..ok], from, &[])?.1;
                while ok + 1 < ng {
                    let middle = (ok + ng) / 2;
                    match self.exact(page, &rest[..middle], from, &[]) {
                        Some((_, r)) => (ok, found) = (middle, r),
                        None => ng = middle,
                    }
                }
                Some(found)
            };
            let here = piece(page, from).map(|r| (page, r));
            let next = (!out.is_empty() && page + 1 < self.pages.len())
                .then(|| piece(page + 1, 0))
                .flatten()
                .map(|r| (page + 1, r));
            let (p, r) = here.into_iter().chain(next).max_by_key(|(_, r)| r.len())?;
            rest = &rest[r.len()..];
            (page, from) = (p, r.end);
            out.push((p, r));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ViewRect, select::select};

    fn page(s: &str) -> Vec<TextChar> {
        let rect = ViewRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let char = |ch: char| TextChar {
            ch,
            rect: (!ch.is_whitespace()).then_some(rect),
        };
        s.chars().map(char).collect()
    }

    /// 見つけた文。ページの番号を前に付ける。
    fn find(pages: &[&str], quotes: &[(&str, usize)]) -> Vec<String> {
        let pages: Vec<_> = pages.iter().map(|p| page(p)).collect();
        let mut q = Quotes::new(&pages);
        let mut out = vec![];
        for (quote, hint) in quotes {
            for f in q.find(quote, Some(*hint)) {
                for r in f.ranges {
                    out.push(format!("{}:{}", f.page, select(&pages[f.page], r).text));
                }
            }
        }
        out
    }

    #[test]
    fn ignores_line_breaks_and_symbols() {
        let p = ["We show the e\u{fb03}cient de\u{fffe}\nlivery of “siRNA” – in vivo. Next"];
        let q = "the efficient delivery of \"siRNA\" - in vivo.";
        assert_eq!(
            find(&p, &[(q, 0)]),
            ["0:the e\u{fb03}cient delivery of “siRNA” – in vivo."]
        );
        assert_eq!(
            find(&["遺伝子\nの発現。次"], &[("遺伝子の発現。", 0)]),
            ["0:遺伝子の発現。"]
        );
    }

    #[test]
    fn prefers_the_page_and_whole_words() {
        let p = ["DNA one", "cDNA and DNA", "none"];
        assert_eq!(find(&p, &[("DNA", 1)]), ["1:DNA"]);
        // ページが違っていても探す
        assert_eq!(find(&p, &[("one", 2)]), ["0:one"]);
        // 同じ文を続けて頼まれたら、次の場所にする
        assert_eq!(
            find(&["a gene, a gene"], &[("gene", 0), ("gene", 0)]).len(),
            2
        );
        assert!(find(&p, &[("RNA", 1), ("", 0), ("…", 0)]).is_empty());
    }

    #[test]
    fn allows_small_differences() {
        let p = ["The silencing effect lasted for two weeks,12,13 which was longer than expected."];
        let q = "The silencing effect lasted for two weeks, which was longer than expected.";
        assert_eq!(find(&p, &[(q, 0)])[0], format!("0:{}", p[0]));
        // 似ていない文は、近いところにも付けない
        let other = "The toxicity of the carrier was not studied in this work at all.";
        assert!(find(&p, &[(other, 0)]).is_empty());
    }

    #[test]
    fn follows_page_breaks() {
        let p = [
            "Start. This sentence is long enough to be divided",
            "Journal of Tests 12, 2020 by the end of the page. Next",
        ];
        let q = "This sentence is long enough to be divided by the end of the page.";
        assert_eq!(
            find(&p, &[(q, 0)]),
            [
                "0:This sentence is long enough to be divided",
                "1:by the end of the page."
            ]
        );
    }
}
