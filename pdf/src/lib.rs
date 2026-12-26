//! pdfiumによるPDFの描画・テキスト抽出・文書内検索。
//!
//! pdfiumはスレッドをまたいで使えないので、専用の1スレッドに閉じ込め、[`PdfEngine`] から
//! メッセージで依頼する。UIのスレッドを止めない。
//!
//! Web版では、pdfiumをJavaScriptから動かすので `engine` を無効にし、検索や選択だけを使う。

#[cfg(feature = "engine")]
mod engine;
mod page;
pub mod paragraphs;
pub mod quote;
pub mod references;
pub mod search;
pub mod select;

#[cfg(feature = "engine")]
pub use engine::{Bitmap, DocumentInfo, OpenDocument, PdfEngine};
pub use page::{OutlineItem, PageSize, plain_text};

use papermagi_core::model::Rect;
use rust_i18n::t;
use thiserror::Error;

rust_i18n::i18n!("../locales", fallback = "en");

#[derive(Clone, Debug, Error)]
pub enum PdfError {
    LibraryNotFound(String),
    /// パスワードがないと開けない。
    Locked,
    Pdfium(String),
    Stopped,
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Self::LibraryNotFound(m) => t!("error.pdfium_not_found", detail = m),
            Self::Locked => t!("error.pdf_locked"),
            Self::Pdfium(m) => t!("error.pdf", detail = m),
            Self::Stopped => t!("error.pdf_stopped"),
        })
    }
}

/// 表示用の座標での矩形。単位はpt、ページの左上が原点。ページの回転や余白の切り取りは反映済み。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ViewRect {
    fn union(self, o: Self) -> Self {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        let right = (self.x + self.width).max(o.x + o.width);
        let bottom = (self.y + self.height).max(o.y + o.height);
        Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextChar {
    pub ch: char,
    /// 改行など、位置のない文字では `None`。
    pub rect: Option<ViewRect>,
}

/// 1文字ずつの枠を、PDFの座標にしたもの。
pub fn letters(size: &PageSize, chars: &[TextChar]) -> Vec<Rect> {
    let rects = chars.iter().filter_map(|c| c.rect);
    rects.map(|r| size.rect_to_pdf(&r)).collect()
}
