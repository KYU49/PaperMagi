//! pdfiumによるPDFの描画・テキスト抽出・文書内検索。
//!
//! pdfiumはスレッドをまたいで使えないので、専用の1スレッドに閉じ込め、[`PdfEngine`] から
//! メッセージで依頼する。UIのスレッドを止めない。

mod engine;
pub mod search;

pub use engine::{Bitmap, DocumentInfo, OpenDocument, OutlineItem, PageSize, PdfEngine};

use thiserror::Error;

#[derive(Clone, Debug, Error)]
pub enum PdfError {
    #[error(
        "pdfiumが見つかりません。python tools/fetch_pdfium.py を実行するか、環境変数 PAPERMAGI_PDFIUM に場所を指定してください（{0}）"
    )]
    LibraryNotFound(String),
    #[error("このPDFはパスワードで保護されていて開けません")]
    Locked,
    #[error("PDFを処理できません: {0}")]
    Pdfium(String),
    #[error("PDFの処理が止まっています")]
    Stopped,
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
