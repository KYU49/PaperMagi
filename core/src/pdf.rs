//! PDFの解析（テキスト抽出と、注釈に影響されないハッシュ）。
//!
//! 表示と、より正確なテキスト抽出は `papermagi-pdf`（pdfium）が受け持つ。

use crate::{
    model::{Protection, Rect},
    storage::MaybeSendSync,
};
use async_trait::async_trait;
use lopdf::{Dictionary, Document, Object};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    panic::{AssertUnwindSafe, catch_unwind},
};

#[derive(Clone, Debug, PartialEq)]
pub struct PdfAnalysis {
    pub sha256: String,
    pub content_fingerprint: Option<String>,
    pub page_count: Option<u32>,
    pub protection: Protection,
    /// ページごとのテキスト。抽出できなければ空。
    pub pages: Vec<String>,
}

/// PDFかどうかを先頭の印で判定する。仕様に従い、先頭1024バイト以内にあればよい。
pub fn looks_like_pdf(data: &[u8]) -> bool {
    data[..data.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(Sha256::digest(data).as_slice())
}

/// ほかのソフトの記録と比べるためのもの。PaperMagiの記録には使わない。
pub fn sha1_hex(data: &[u8]) -> String {
    hex(sha1::Sha1::digest(data).as_slice())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// PDFからページごとのテキストを取り出す。
///
/// デスクトップ版はpdfium（`papermagi-pdf`）を使う。指定しなければ、対応範囲の狭い内蔵の処理を使う。
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait TextExtractor: MaybeSendSync {
    /// 取り出せなければ `None`。
    async fn extract(&self, data: &[u8]) -> Option<Vec<String>>;

    /// 指定したページ（1から）の、1文字ずつの枠。PDFの座標。調べられなければ `None`。
    async fn letters(&self, _data: &[u8], _pages: &[u32]) -> Option<Vec<Vec<Rect>>> {
        None
    }
}

/// 壊れたPDFでもエラーにせず、分かった範囲を返す。取り込み自体は止めない。
pub fn analyze(data: &[u8]) -> PdfAnalysis {
    let mut a = analyze_structure(data);
    a.pages = extract_builtin(data, a.protection);
    a
}

/// テキスト以外を調べる。
pub fn analyze_structure(data: &[u8]) -> PdfAnalysis {
    let (doc, protection) = open(data);
    let content_fingerprint = doc.as_ref().and_then(|d| {
        catch_unwind(AssertUnwindSafe(|| fingerprint(d)))
            .ok()
            .flatten()
    });
    PdfAnalysis {
        sha256: sha256_hex(data),
        content_fingerprint,
        page_count: doc
            .as_ref()
            .map(|d| d.get_pages().len() as u32)
            .filter(|n| *n > 0),
        protection,
        pages: vec![],
    }
}

/// 指定された処理を優先し、だめなら内蔵の処理でテキストを取り出す。
pub async fn extract_text(
    data: &[u8],
    protection: Protection,
    extractor: Option<&dyn TextExtractor>,
) -> Vec<String> {
    if let Some(x) = extractor
        && let Some(pages) = x.extract(data).await
    {
        return pages;
    }
    extract_builtin(data, protection)
}

fn extract_builtin(data: &[u8], protection: Protection) -> Vec<String> {
    if protection == Protection::Locked {
        vec![]
    } else {
        extract_pages(data)
    }
}

/// ページごとの、用紙の範囲（`MediaBox`）と回転。開けなければ `None`。
pub fn page_boxes(data: &[u8]) -> Option<Vec<[i64; 5]>> {
    let doc = open(data).0?;
    let read = || {
        let inherited = |page, key: &[u8]| {
            let mut id = Some(page);
            for _ in 0..32 {
                let d = id.and_then(|id| doc.get_dictionary(id).ok())?;
                if let Ok(o) = d.get(key) {
                    return doc.dereference(o).ok().map(|(_, o)| o.clone());
                }
                id = d.get(b"Parent").and_then(Object::as_reference).ok();
            }
            None
        };
        doc.get_pages()
            .into_values()
            .map(|page| {
                let mut out = [0; 5];
                if let Some(Object::Array(a)) = inherited(page, b"MediaBox") {
                    for (x, o) in out.iter_mut().zip(a.iter().take(4)) {
                        let o = doc.dereference(o).map_or(o, |(_, o)| o);
                        *x = o.as_float().unwrap_or_default().round() as i64;
                    }
                }
                let turn = inherited(page, b"Rotate").and_then(|o| o.as_i64().ok());
                out[4] = turn.unwrap_or_default().rem_euclid(360);
                out
            })
            .collect()
    };
    catch_unwind(AssertUnwindSafe(read)).ok()
}

/// 注釈を除いたページ内容のハッシュだけを求める。
pub fn content_fingerprint(data: &[u8]) -> Option<String> {
    let doc = open(data).0?;
    catch_unwind(AssertUnwindSafe(|| fingerprint(&doc)))
        .ok()
        .flatten()
}

fn open(data: &[u8]) -> (Option<Document>, Protection) {
    // lopdfは暗号化されたPDFに対し、読み込み時に空パスワードを試す
    match catch_unwind(AssertUnwindSafe(|| Document::load_mem(data))) {
        Ok(Ok(mut doc)) => {
            if doc.is_encrypted() && doc.decrypt("").is_err() {
                return (None, Protection::Locked);
            }
            let p = if doc.was_encrypted() {
                Protection::EmptyPassword
            } else {
                Protection::None
            };
            (Some(doc), p)
        }
        Ok(Err(lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_))) => {
            (None, Protection::Locked)
        }
        _ => (None, Protection::None),
    }
}

/// 既知の制限: pdf-extractは、日本語PDFの一部（`UniJIS-UCS2-H` などの定義済みCMapを使うもの）を
/// 読めない。pdfiumを使える環境では [`TextExtractor`] で置き換える。
fn extract_pages(data: &[u8]) -> Vec<String> {
    // pdf-extractは想定外のPDFでpanicすることがある
    match catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(data)) {
        // ページ区切りに使う改ページ文字を本文から除く
        Ok(Ok(pages)) => pages
            .into_iter()
            .map(|p| p.replace('\u{c}', "\n"))
            .collect(),
        _ => vec![],
    }
}

/// ページの描画命令と、そこから参照される画像などをハッシュにする。
///
/// 注釈（`/Annots`）は含めないので、どのアプリで注釈を付けても同じ値になる。
/// 描画命令だけだと、スキャンしただけの別々のPDFが同じ値になるので、画像も含める。
fn fingerprint(doc: &Document) -> Option<String> {
    let pages = doc.get_pages();
    if pages.is_empty() {
        return None;
    }
    let mut h = Sha256::new();
    for id in pages.values() {
        h.update(b"page");
        let content = doc.get_page_content(*id).ok()?;
        // 保存し直したときの改行の違いを無視する
        for word in content
            .split(|b| b.is_ascii_whitespace())
            .filter(|w| !w.is_empty())
        {
            h.update(word);
            h.update(b" ");
        }
        let (direct, inherited) = doc.get_page_resources(*id).ok()?;
        let mut seen = BTreeSet::new();
        for res in direct.into_iter().chain(
            inherited
                .iter()
                .filter_map(|id| doc.get_dictionary(*id).ok()),
        ) {
            hash_xobjects(doc, res, &mut h, &mut seen, 0);
        }
    }
    Some(hex(h.finalize().as_slice()))
}

fn hash_xobjects(
    doc: &Document,
    res: &Dictionary,
    h: &mut Sha256,
    seen: &mut BTreeSet<Vec<u8>>,
    depth: u8,
) {
    let Some(xobjects) = res
        .get(b"XObject")
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok())
    else {
        return;
    };
    let mut entries: Vec<_> = xobjects.iter().collect();
    entries.sort_by_key(|(name, _)| *name);
    for (_, obj) in entries {
        let Ok((_, Object::Stream(s))) = doc.dereference(obj) else {
            continue;
        };
        let data = s
            .decompressed_content()
            .unwrap_or_else(|_| s.content.clone());
        let digest = Sha256::digest(&data).to_vec();
        if !seen.insert(digest.clone()) {
            continue;
        }
        h.update(&digest);
        if depth < 4
            && let Ok((_, Object::Dictionary(inner))) =
                s.dict.get(b"Resources").and_then(|o| doc.dereference(o))
        {
            hash_xobjects(doc, inner, h, seen, depth + 1);
        }
    }
}
