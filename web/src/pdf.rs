//! TypeScriptから動かすpdfium（`web/app/src/worker/pdfium.ts`）。
//!
//! 描画はTypeScriptだけで行う。文字の選択と検索は、デスクトップ版と同じ処理を使う。

use crate::fs::message;
use async_trait::async_trait;
use js_sys::{Array, Float32Array, Uint32Array};
use papermagi_app::{PageValues, PdfReader, page_size};
use papermagi_core::{Error, Result, model::Rect, pdf::TextExtractor};
use papermagi_pdf::{PdfError, TextChar, ViewRect, letters, plain_text};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[derive(Clone)]
    pub type Pdfium;

    /// 開いたPDFの番号。パスワードが必要なら `"locked"` を投げる。
    #[wasm_bindgen(method, catch)]
    fn open(this: &Pdfium, data: &[u8]) -> std::result::Result<u32, JsValue>;
    #[wasm_bindgen(method)]
    fn close(this: &Pdfium, doc: u32);
    /// ページごとに、幅、高さ、表示用の座標への変換（6つ）。
    #[wasm_bindgen(method)]
    fn sizes(this: &Pdfium, doc: u32) -> Float32Array;
    /// `[文字の番号, 位置]`。位置は1文字につき4つ（x, y, 幅, 高さ）で、なければNaN。
    #[wasm_bindgen(method, catch)]
    fn chars(this: &Pdfium, doc: u32, page: u32) -> std::result::Result<Array, JsValue>;
    /// 全ページの文章。
    #[wasm_bindgen(method, catch)]
    fn plain(this: &Pdfium, data: &[u8]) -> std::result::Result<Array, JsValue>;
}

fn error(e: JsValue) -> Error {
    let text = message(&e);
    Error::Invalid(if text == "locked" {
        PdfError::Locked.to_string()
    } else {
        PdfError::Pdfium(text).to_string()
    })
}

fn chars(pdfium: &Pdfium, handle: u32, page: u32) -> std::result::Result<Vec<TextChar>, JsValue> {
    let result = pdfium.chars(handle, page)?;
    let codes = Uint32Array::new(&result.get(0)).to_vec();
    let rects = Float32Array::new(&result.get(1)).to_vec();
    let chars = codes.iter().zip(rects.as_chunks::<4>().0);
    let chars = chars.filter_map(|(code, r)| {
        let ch = char::from_u32(*code)?;
        let visible = !r[0].is_nan() && !ch.is_whitespace() && !ch.is_control();
        let rect = visible.then_some(ViewRect {
            x: r[0],
            y: r[1],
            width: r[2],
            height: r[3],
        });
        Some(TextChar { ch, rect })
    });
    Ok(chars.collect())
}

pub struct Extractor(pub Pdfium);

#[async_trait(?Send)]
impl TextExtractor for Extractor {
    async fn extract(&self, data: &[u8]) -> Option<Vec<String>> {
        // 内蔵の処理は想定外のPDFでpanicすることがあり、wasmでは復帰できない。
        // 取り出せなくても `None` を返さず、そちらに進まないようにする
        let pages = self.0.plain(data).unwrap_or_default();
        let text = |p: JsValue| plain_text(&p.as_string().unwrap_or_default());
        Some(pages.iter().map(text).collect())
    }

    async fn letters(&self, data: &[u8], pages: &[u32]) -> Option<Vec<Vec<Rect>>> {
        let doc = self.0.open(data).ok()?;
        let sizes = self.0.sizes(doc).to_vec();
        let page = |page: &u32| {
            let i = page.checked_sub(1)?;
            let size = page_size(sizes.as_chunks::<8>().0.get(i as usize)?);
            Some(letters(&size, &chars(&self.0, doc, i).ok()?))
        };
        let out = pages.iter().map(page).collect();
        self.0.close(doc);
        out
    }
}

pub struct Reader(pub Pdfium);

#[async_trait(?Send)]
impl PdfReader for Reader {
    async fn open(&self, data: &[u8]) -> Result<(u32, Vec<PageValues>)> {
        let handle = self.0.open(data).map_err(error)?;
        let sizes = self.0.sizes(handle).to_vec();
        Ok((handle, sizes.as_chunks::<8>().0.to_vec()))
    }

    fn close(&self, handle: u32) {
        self.0.close(handle);
    }

    async fn chars(&self, handle: u32, page: usize) -> Result<Vec<TextChar>> {
        chars(&self.0, handle, page as u32).map_err(error)
    }
}
