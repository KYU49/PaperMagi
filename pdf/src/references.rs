//! 引用文献の一覧の読み取りと、見出しの場所探し。
//!
//! PDFには「ここから引用文献」という情報がないので、見出しと、番号の並びか字下げから推し量る。

use crate::{
    OutlineItem, PageSize, TextChar, ViewRect,
    paragraphs::{Line, bottom, is_heading, is_references, joined, lines, median, running_lines},
};
use regex::Regex;
use std::sync::LazyLock;

/// 引用文献の1件。
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    /// 本文での番号（`3` や `3a`）。番号を付けない書き方なら空。
    pub label: String,
    pub text: String,
}

type Page = (PageSize, Vec<TextChar>);

struct Row {
    page: usize,
    line: Line,
}

/// 番号の書き方。1つの論文の中ではそろっている。
#[derive(Clone, Copy, PartialEq)]
enum Style {
    Square,
    Round,
    Dot,
    Bare,
}

struct Label {
    row: usize,
    style: Style,
    number: u32,
}

/// 行の頭の番号と、その長さ（バイト）。
fn label(text: &str) -> Option<(Style, u32, usize)> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:\[(\d{1,3})\]|[(（](\d{1,3})[)）]|(\d{1,3})[.)．]|(\d{1,3}))(\s*)")
            .expect("固定の式")
    });
    let found = LABEL.captures(text)?;
    let styles = [Style::Square, Style::Round, Style::Dot, Style::Bare];
    let (i, style) = (1..=4).zip(styles).find(|(i, _)| found.get(*i).is_some())?;
    let end = found.get(0)?.end();
    let next = text[end..].chars().next();
    // 「3D printing」のような、番号ではない数字。「3(a)」は番号
    let apart =
        style != Style::Bare || !found[5].is_empty() || next.is_none_or(|c| "([".contains(c));
    // 「12, 345–350」のような、巻やページの続きではない
    let starts = apart && next.is_none_or(|c| c.is_alphabetic() || "([“\"‘'†‡*".contains(c));
    starts.then_some((style, found[i].parse().ok()?, end))
}

/// 番号が順に増えていく並びのうち、いちばん長いもの。
///
/// 行の頭にたまたま来た数字があるので、書き方と位置のそろったものだけをつなぐ。
fn chain(rows: &[Row]) -> Vec<Label> {
    const BACK: usize = 400;
    let list: Vec<Label> = rows
        .iter()
        .enumerate()
        .filter_map(|(row, r)| {
            let (style, number, _) = label(&r.line.text)?;
            Some(Label { row, style, number })
        })
        .collect();
    let mut best: Vec<(f32, Option<usize>)> = vec![];
    for (i, b) in list.iter().enumerate() {
        // 1から始まるはず。読み落としがあっても、途中から拾えるようにする
        let mut top = (
            1.0 - (b.number.saturating_sub(1) as f32 * 0.5).min(5.0),
            None,
        );
        for (j, a) in list[..i].iter().enumerate().rev().take(BACK) {
            let step = b
                .number
                .checked_sub(a.number)
                .filter(|s| (1..=3).contains(s));
            let Some(step) = step.filter(|_| a.style == b.style) else {
                continue;
            };
            let (x, y) = (&rows[a.row], &rows[b.row]);
            let shift = (x.line.rect.x - y.line.rect.x).abs();
            // 桁が増えると番号の分だけずれる。大きく離れていれば、次の段かページ
            let same_place = shift < 1.2 * x.line.size || shift > 8.0 * x.line.size;
            let size = (0.85..=1.18).contains(&(x.line.size / y.line.size));
            let odd = f32::from(u8::from(!same_place) + u8::from(!size)) * 0.6;
            let score = best[j].0 + 1.0 - (step - 1) as f32 * 0.6 - odd;
            if score > top.0 {
                top = (score, Some(j));
            }
        }
        best.push(top);
    }
    let end = (0..list.len()).max_by(|a, b| best[*a].0.total_cmp(&best[*b].0));
    let mut keep = vec![false; list.len()];
    let mut at = end;
    while let Some(i) = at {
        keep[i] = true;
        at = best[i].1;
    }
    let kept = list.into_iter().zip(keep);
    kept.filter(|(_, k)| *k).map(|(l, _)| l).collect()
}

/// 上から下へ続いている行の範囲。段やページが変わるところで分ける。
fn runs(rows: &[Row]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = vec![];
    for i in 0..rows.len() {
        let joins = i > 0 && {
            let (a, b) = (&rows[i - 1], &rows[i]);
            a.page == b.page && b.line.rect.y > a.line.rect.y - 0.5 * a.line.size
        };
        match out.last_mut() {
            Some(r) if joins => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

fn has_year(text: &str) -> bool {
    static YEAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(1[89]|20)\d\d[a-z]?\b").expect("固定の式"));
    YEAR.is_match(text)
}

/// 番号のない一覧で、1件の始まりになる行。2行目からの字下げか、行の間隔で見分ける。
fn unnumbered(rows: &[Row]) -> Vec<usize> {
    let runs = runs(rows);
    let left = |r: &std::ops::Range<usize>| {
        let x = rows[r.clone()].iter().map(|r| r.line.rect.x);
        x.fold(f32::MAX, f32::min)
    };
    let indent = |i: usize, left: f32| rows[i].line.rect.x - left > 0.6 * rows[i].line.size;
    let mut indented = 0;
    for r in &runs {
        let l = left(r);
        indented += r.clone().filter(|i| indent(*i, l)).count();
    }
    if indented * 10 > rows.len() * 3 {
        let starts = runs.iter().flat_map(|r| {
            let l = left(r);
            r.clone().filter(move |i| !indent(*i, l))
        });
        return starts.collect();
    }
    let step = |i: usize| rows[i].line.rect.y - rows[i - 1].line.rect.y;
    let steps = runs.iter().flat_map(|r| r.clone().skip(1)).map(step);
    let mut steps: Vec<f32> = steps.collect();
    steps.sort_by(f32::total_cmp);
    // 1件が1〜2行だと、件の間のすき間のほうが多いこともある
    let usual = steps.get(steps.len() / 4).copied().unwrap_or(0.0);
    let gap = |i: usize| step(i) > usual * 1.25;
    let any = runs.iter().flat_map(|r| r.clone().skip(1)).any(gap);
    let mut out = vec![];
    for r in &runs {
        let width = r.clone().map(|i| rows[i].line.rect.width);
        let width = width.fold(0.0, f32::max);
        for i in r.clone() {
            let ended = i == 0 || {
                let last = &rows[i - 1].line;
                last.text.ends_with(['.', '。', '．']) && (last.rect.width < width * 0.9)
            };
            if (i > r.start && any && gap(i)) || (i == r.start || !any) && ended {
                out.push(i);
            }
        }
    }
    out
}

/// 「(a) …; (b) …」のように、1つの番号にまとめた論文を分ける。まとめていなければ空。
fn parts(text: &str) -> Vec<(char, &str)> {
    let mut starts = vec![];
    let mut from = 0;
    for letter in 'a'..='z' {
        let mark = format!("({letter})");
        let after = |at: &usize| {
            let before = text[..*at].trim_end();
            before.is_empty() || before.ends_with([';', '.', ',']) || before.ends_with(" and")
        };
        let found = text[from..].match_indices(&mark).map(|(i, _)| from + i);
        let Some(at) = found.filter(|i| letter != 'a' || *i == 0).find(after) else {
            break;
        };
        from = at + mark.len();
        starts.push((letter, at, from));
    }
    if starts.len() < 2 {
        return vec![];
    }
    let ends = starts.iter().skip(1).map(|s| s.1);
    let ends: Vec<usize> = ends.chain([text.len()]).collect();
    let part = |(s, end): (&(char, usize, usize), usize)| {
        let part = text[s.2..end].trim();
        let part = part.strip_suffix(" and").unwrap_or(part);
        (s.0, part.trim_end_matches([';', ',', ' ']))
    };
    starts.iter().zip(ends).map(part).collect()
}

/// `starts` の行から次の始まりまでを1件にする。
fn entries(pages: &[Page], rows: &[Row], starts: &[(usize, String, usize)]) -> Vec<Reference> {
    let lengths = starts.windows(2).map(|w| (w[1].0 - w[0].0) as f32);
    let usual = median(lengths.collect()).max(2.0) as usize;
    let step = |i: usize| rows[i].line.rect.y - rows[i - 1].line.rect.y;
    let within = |w: &[(usize, String, usize)]| w[0].0 + 1..w[1].0;
    let steps = starts.windows(2).flat_map(within).map(step);
    let spacing = median(steps.filter(|s| *s > 0.0).collect());
    let mut out = vec![];
    for (n, (start, label, skip)) in starts.iter().enumerate() {
        let mut end = match starts.get(n + 1) {
            Some(next) => next.0,
            // 最後の1件。後ろに続く、一覧ではない文を入れない
            None => {
                let near = |i: &usize| {
                    let (a, b) = (&rows[*i - 1], &rows[*i]);
                    let down = b.line.rect.y - a.line.rect.y;
                    a.page == b.page && down > -0.5 * a.line.size && down < 1.8 * a.line.size
                };
                let more = (*start + 1..rows.len()).take_while(near).count();
                *start + 1 + more.min(usual * 2)
            }
        };
        // 図の説明などが挟まったとき
        end = end.min(*start + (usual * 12).max(30));
        // 最後の1件の後に、出版社の注記などが続くとき
        if spacing > 0.0 {
            let gap = |i: &usize| step(*i) > spacing * 1.7;
            end = (*start + 1..end).find(gap).unwrap_or(end);
        }
        let part = &rows[*start..end];
        let chars = |r: &Row| &pages[r.page].1[r.line.chars.clone()];
        let text = joined(part.iter().map(chars));
        let text = text.get(*skip..).unwrap_or(&text).trim().to_owned();
        if text.chars().filter(|c| c.is_alphabetic()).count() < 8 {
            continue;
        }
        let parts = parts(&text);
        out.extend(parts.iter().map(|(letter, text)| Reference {
            label: format!("{label}{letter}"),
            text: (*text).to_owned(),
        }));
        if parts.is_empty() {
            let label = label.clone();
            out.push(Reference { label, text });
        }
    }
    out
}

/// 見出しの後の行から読み取る。
fn read(pages: &[Page], mut rows: Vec<Row>) -> Vec<Reference> {
    // ページの端に縦書きした文字は、1文字ずつの行になる。文字の数で重みを付ける
    let sizes = rows
        .iter()
        .flat_map(|r| std::iter::repeat_n(r.line.size, r.line.chars.len()));
    let size = median(sizes.collect());
    rows.retain(|r| (0.75..=1.3).contains(&(r.line.size / size)));
    let labels = chain(&rows);
    let starts: Vec<(usize, String, usize)> = if labels.len() >= 3 {
        let label = |l: &Label| {
            let skip = label(&rows[l.row].line.text).map_or(0, |x| x.2);
            (l.row, l.number.to_string(), skip)
        };
        labels.iter().map(label).collect()
    } else {
        let starts = unnumbered(&rows);
        starts.into_iter().map(|i| (i, String::new(), 0)).collect()
    };
    let list = entries(pages, &rows, &starts);
    // 番号がないと、ただの文章も拾ってしまう。年のないものが多ければ、一覧ではない
    let dated = list.iter().filter(|r| has_year(&r.text)).count();
    if labels.len() >= 3 || dated * 10 >= list.len() * 6 {
        list
    } else {
        vec![]
    }
}

/// 全ページの文字から、引用文献の一覧を読み取る。見つからなければ空。
pub fn references(pages: &[Page]) -> Vec<Reference> {
    let all: Vec<(usize, Line)> = pages
        .iter()
        .enumerate()
        .flat_map(|(page, (_, chars))| lines(chars).into_iter().map(move |l| (page, l)))
        .collect();
    let skip = running_lines(&all, pages);
    let rows: Vec<Row> = all
        .into_iter()
        .enumerate()
        .filter(|(i, (_, l))| !skip.contains(i) && !l.text.is_empty())
        .map(|(_, (page, line))| Row { page, line })
        .collect();
    let headings: Vec<usize> = (0..rows.len())
        .filter(|i| is_references(&rows[*i].line.text))
        .collect();
    let mut rows: Vec<Option<Row>> = rows.into_iter().map(Some).collect();
    let mut best = vec![];
    // 補足資料にも一覧があることがあるので、いちばん多く読み取れたものを使う
    for (n, start) in headings.iter().enumerate() {
        let end = headings.get(n + 1).copied().unwrap_or(rows.len());
        let part = rows[start + 1..end].iter_mut();
        let part = part.map_while(|r| r.take_if(|r| !is_heading(&r.line.text)));
        let found = read(pages, part.collect());
        if found.len() > best.len() {
            best = found;
        }
    }
    if !headings.is_empty() || best.len() >= 3 {
        return best;
    }
    // 見出しのない雑誌では、後ろの半分にある番号の並びを探す
    let half = pages.len() / 2;
    let tail: Vec<Row> = rows
        .into_iter()
        .flatten()
        .filter(|r| r.page >= half)
        .collect();
    let labels = chain(&tail);
    if labels.len() < 8 {
        return vec![];
    }
    let found = read(pages, tail);
    let dated = found.iter().filter(|r| has_year(&r.text)).count();
    if dated * 10 >= found.len() * 6 {
        found
    } else {
        vec![]
    }
}

/// 目次の項目の見出しがある場所。見つからなければ、目次に書いてある高さの行。
pub fn heading(chars: &[TextChar], item: &OutlineItem) -> Option<ViewRect> {
    let key = |s: &str| -> String {
        let letters = s.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let title = key(&item.title);
    let lines = lines(chars);
    let distance = |l: &Line| (l.rect.y - item.y.unwrap_or(0.0)).abs();
    let mut found: Option<(usize, usize, f32)> = None;
    for i in 0..lines.len() {
        let mut text = String::new();
        // 折り返した見出し
        for (n, l) in lines[i..].iter().take(4).enumerate() {
            text.push_str(&key(&l.text));
            // 番号は、目次か本文の片方にしか付いていないことがある
            let bare = |s: &str| s.trim_start_matches(|c: char| c.is_numeric()).to_owned();
            let same = !title.is_empty() && (text == title || bare(&text) == bare(&title));
            // 「Methods. We used ...」のような、本文に続く見出し
            let leads = n == 0 && title.chars().count() >= 6 && text.starts_with(&title);
            if same || leads {
                let rank = distance(&lines[i]) + if same { 0.0 } else { 1000.0 };
                if found.is_none_or(|f| rank < f.2) {
                    found = Some((i, i + n, rank));
                }
                break;
            }
            if !title.starts_with(&text) && !bare(&title).starts_with(&bare(&text)) {
                break;
            }
        }
    }
    if let Some((a, b, _)) = found {
        let rects = lines[a..=b].iter().map(|l| l.rect);
        return rects.reduce(ViewRect::union);
    }
    let y = item.y?;
    let below = lines.iter().filter(|l| bottom(&l.rect) > y + 2.0);
    let nearest = below.min_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
    nearest.map(|l| l.rect).filter(|r| r.y < y + 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(out: &mut Vec<TextChar>, x: f32, y: f32, text: &str) {
        for (i, ch) in text.chars().enumerate() {
            let rect = (ch != ' ').then_some(ViewRect {
                x: x + 4.0 * i as f32,
                y,
                width: 4.0,
                height: 8.0,
            });
            out.push(TextChar { ch, rect });
        }
    }

    fn page(rows: &[(f32, f32, &str)]) -> Page {
        let mut chars = vec![];
        rows.iter()
            .for_each(|(x, y, t)| line(&mut chars, *x, *y, t));
        (PageSize::upright(600.0, 800.0), chars)
    }

    fn read(pages: &[Page]) -> Vec<(String, String)> {
        let list = references(pages).into_iter();
        list.map(|r| (r.label, r.text)).collect()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.into(), b.into())
    }

    #[test]
    fn numbered_across_columns_and_pages() {
        let one = page(&[
            (50., 100., "We see this in cells.1,2"),
            (50., 600., "References"),
            (50., 620., "1 A. Smith and B. Jones, J. Test.,"),
            (58., 630., "2001, 12, 345."),
            (50., 640., "2 C. Brown, Nat. Test., 2002, 3,"),
            // 次に来るはずの番号と同じ数字で始まる、続きの行
            (58., 650., "3, 45-50. doi: 10.1000/xyz.12."),
            (320., 100., "3 D. Green, Test Lett., 2003, 5, 1."),
        ]);
        let two = page(&[
            (50., 100., "4 (a) E. White, 2004; (b) F. Black,"),
            (58., 110., "Tests, 2005, 1, 2."),
            (50., 300., "Acknowledgements are not a reference at all"),
        ]);
        let all = [one, two];
        assert_eq!(
            read(&all),
            [
                pair("1", "A. Smith and B. Jones, J. Test., 2001, 12, 345."),
                pair(
                    "2",
                    "C. Brown, Nat. Test., 2002, 3, 3, 45-50. doi: 10.1000/xyz.12."
                ),
                pair("3", "D. Green, Test Lett., 2003, 5, 1."),
                pair("4a", "E. White, 2004"),
                pair("4b", "F. Black, Tests, 2005, 1, 2."),
            ]
        );
        assert!(parts("A. Smith, Synthesis of (a) and (b), 2001.").is_empty());
    }

    #[test]
    fn brackets_and_following_sections() {
        let p = page(&[
            (50., 100., "REFERENCES AND NOTES"),
            (50., 120., "[1] A. Smith, J. Test. 2001, 12, 345."),
            (50., 130., "[2] B. Jones, J. Test. 2002, 13, 346."),
            (50., 140., "[3] C. Brown, J. Test. 2003, 14, 347."),
            (50., 170., "Appendix"),
            (50., 190., "[4] is not a reference but a sentence here."),
        ]);
        let labels: Vec<_> = read(&[p]).into_iter().map(|r| r.0).collect();
        assert_eq!(labels, ["1", "2", "3"]);
    }

    #[test]
    fn author_and_year_with_hanging_indent() {
        let p = page(&[
            (50., 100., "Bibliography"),
            (50., 120., "Brown, C. (2003). A long title of the"),
            (62., 130., "first paper. Journal of Tests, 1."),
            (50., 140., "Jones, B. (2002). Another title of the"),
            (62., 150., "second paper. Journal of Tests, 2."),
            (50., 160., "Smith, A. (2001). The third title of"),
            (62., 170., "all papers. Journal of Tests, 3."),
        ]);
        let list = read(&[p]);
        assert_eq!(list.len(), 3);
        assert!(list[1].1.starts_with("Jones") && list[1].1.ends_with("Tests, 2."));
    }

    #[test]
    fn nothing_without_a_list() {
        let p = page(&[
            (50., 100., "1 Introduction to the tests"),
            (50., 120., "We did many things in this paper."),
        ]);
        assert!(references(&[p]).is_empty());
    }

    #[test]
    fn finds_headings() {
        let (_, chars) = page(&[
            (50., 100., "The results are shown below."),
            (50., 200., "2.1 Results of the binding"),
            (50., 210., "assay in cells"),
            (50., 240., "Methods. We used cells."),
        ]);
        let at = |title: &str, y| {
            let item = OutlineItem {
                title: title.into(),
                page: Some(0),
                depth: 0,
                y,
            };
            heading(&chars, &item).map(|r| (r.y, r.height))
        };
        assert_eq!(
            at("Results of the binding assay in cells", None),
            Some((200., 18.))
        );
        assert_eq!(at("Methods", None), Some((240., 8.)));
        assert_eq!(at("図の一覧", Some(195.)), Some((200., 8.)));
        assert_eq!(at("図の一覧", None), None);
    }
}
