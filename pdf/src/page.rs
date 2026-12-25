//! ページの大きさと座標の変換。pdfiumの動かし方によらない部分で、Web版でも使う。

use crate::ViewRect;
use papermagi_core::model::Rect;

/// ページの大きさ（pt）と、表示用の座標への変換。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    /// PDFの座標 (x, y) を、表示用の (a x + b y + c, d x + e y + f) にする。回転と切り取りを含む。
    to_view: [f32; 6],
}

impl PageSize {
    pub fn new(width: f32, height: f32, to_view: [f32; 6]) -> Self {
        Self {
            width,
            height,
            to_view,
        }
    }

    /// [`Self::new`] に渡す値を並べたもの。
    pub fn values(&self) -> [f32; 8] {
        let [a, b, c, d, e, f] = self.to_view;
        [self.width, self.height, a, b, c, d, e, f]
    }

    /// 回転も切り取りもないページ。
    #[cfg(test)]
    pub(crate) fn upright(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            to_view: [1.0, 0.0, 0.0, 0.0, -1.0, height],
        }
    }

    /// PDFの座標の点を、表示用の座標（左上が原点）にする。
    pub fn point_to_view(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.to_view;
        (a * x + b * y + c, d * x + e * y + f)
    }

    /// 表示用の座標の点を、PDFの座標にする。
    pub fn point_to_pdf(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.to_view;
        let det = a * e - b * d;
        let (x, y) = (x - c, y - f);
        ((e * x - b * y) / det, (a * y - d * x) / det)
    }

    pub fn rect_to_view(&self, r: &Rect) -> ViewRect {
        let (a, b) = (
            self.point_to_view(r.x0, r.y0),
            self.point_to_view(r.x1, r.y1),
        );
        ViewRect {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            width: (a.0 - b.0).abs(),
            height: (a.1 - b.1).abs(),
        }
    }

    pub fn rect_to_pdf(&self, r: &ViewRect) -> Rect {
        let (a, b) = (
            self.point_to_pdf(r.x, r.y),
            self.point_to_pdf(r.x + r.width, r.y + r.height),
        );
        let round = |v: f32| (v * 100.0).round() / 100.0;
        Rect {
            x0: round(a.0.min(b.0)),
            y0: round(a.1.min(b.1)),
            x1: round(a.0.max(b.0)),
            y1: round(a.1.max(b.1)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    /// 0から始まるページ番号。
    pub page: Option<usize>,
    pub depth: usize,
    /// ページの中での高さ（表示用の座標）。目次に書いてあるときだけ。
    pub y: Option<f32>,
}

/// 改行をそろえ、ハイフンで分けた単語をつなぐ。
pub fn plain_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace("\u{2}\n", "")
        .replace("\u{fffe}\n", "")
        .replace(['\u{2}', '\u{fffe}', '\u{ad}'], "")
        .replace('\u{c}', "\n")
}
