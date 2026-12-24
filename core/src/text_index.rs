//! FTS5に渡す前のテキスト加工と、検索語の組み立て。
//!
//! FTS5の標準トークナイザは日本語の文を区切れず、trigramは「RNA」で「jouRNAl」まで拾う。
//! そこで日本語・中国語・韓国語の並びは2文字ずつに分け、英数字は単語のまま標準トークナイザに渡す。
//! 比較の結果は `docs/decisions/0004-full-text-search.md`。
//!
//! 方式を変えるときはこのファイルを直し、[`INDEX_VERSION`] を上げる。
//! 次の起動時にキャッシュが作り直されるので、同期フォルダのデータは移行しなくてよい。

use unicode_normalization::UnicodeNormalization;

pub const INDEX_VERSION: u32 = 1;

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3005..=0x3007 | 0x3040..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff
        | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
}

/// 全角英数字や合字（ﬁ など）をそろえ、行末のハイフンと日本語の途中の改行をつなぐ。
fn normalize(text: &str) -> Vec<char> {
    let src: Vec<char> = text.nfkc().filter(|c| *c != '\u{ad}').collect();
    let mut out: Vec<char> = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if matches!(src[i], '\n' | '\r') {
            let next = src[i..]
                .iter()
                .position(|c| !c.is_whitespace())
                .map(|n| i + n);
            if let (Some(&last), Some(n)) = (out.last(), next) {
                if is_cjk(last) && is_cjk(src[n]) {
                    i = n;
                    continue;
                }
                let hyphenated = last == '-' && out.len() > 1 && out[out.len() - 2].is_lowercase();
                if hyphenated && src[n].is_lowercase() {
                    out.pop();
                    i = n;
                    continue;
                }
            }
        }
        out.push(src[i]);
        i += 1;
    }
    out
}

/// 索引に入れるテキストを作る。
pub fn index_text(text: &str) -> String {
    let cs = normalize(text);
    let mut out = String::with_capacity(text.len() * 2);
    for (i, &c) in cs.iter().enumerate() {
        if is_cjk(c) {
            out.push(' ');
            out.push(c);
            if let Some(&n) = cs.get(i + 1).filter(|n| is_cjk(**n)) {
                out.push(n);
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// 入力をFTS5の検索式に変える。空白区切りはAND、`"..."` は語順どおりの一致。
/// 入力途中でも絞り込めるように、英数字の末尾の語は前方一致にする。
pub fn match_expressions(query: &str) -> Vec<String> {
    let mut terms: Vec<(String, bool)> = vec![];
    for (i, part) in query.split('"').enumerate() {
        if i % 2 == 1 {
            terms.push((part.to_owned(), true));
        } else {
            terms.extend(part.split_whitespace().map(|w| (w.to_owned(), false)));
        }
    }
    terms
        .iter()
        .filter_map(|(t, quoted)| expression(t, *quoted))
        .collect()
}

fn expression(term: &str, quoted: bool) -> Option<String> {
    let spaced: String = index_text(term)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || is_cjk(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut tokens: Vec<&str> = spaced.split_whitespace().collect();
    let last = *tokens.last()?;
    let last_is_cjk = last.chars().all(is_cjk);
    let mut prefix = !quoted;
    if last_is_cjk {
        // 日本語の並びの末尾は1文字だけのトークンになる。直前の2文字トークンに含まれるなら不要で、
        // 1文字だけの検索なら、その文字で始まる2文字トークンも拾えるように前方一致にする。
        let covered = tokens.len() > 1
            && tokens[tokens.len() - 2].chars().count() == 2
            && tokens[tokens.len() - 2].ends_with(last);
        if covered {
            tokens.pop();
        }
        prefix = !covered;
    }
    Some(format!(
        "\"{}\"{}",
        tokens.join(" "),
        if prefix { " *" } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_cjk_into_bigrams_and_keeps_words() {
        let t = index_text("siRNAの送達");
        assert_eq!(
            t.split_whitespace().collect::<Vec<_>>(),
            ["siRNA", "の送", "送達", "達"]
        );
    }

    #[test]
    fn joins_broken_lines() {
        assert_eq!(index_text("expres-\nsion ﬁeld"), "expression field");
        assert!(index_text("遺伝\n子").contains("伝子"));
        assert_eq!(index_text("IL-\n6"), "IL-\n6");
    }

    #[test]
    fn builds_expressions() {
        assert_eq!(match_expressions("遺伝子"), ["\"遺伝 伝子\""]);
        assert_eq!(match_expressions("癌"), ["\"癌\" *"]);
        assert_eq!(match_expressions("siRNA 送達"), ["\"siRNA\" *", "\"送達\""]);
        assert_eq!(match_expressions("\"gene therapy\""), ["\"gene therapy\""]);
        assert!(match_expressions(" \" * ( ").is_empty());
    }
}
