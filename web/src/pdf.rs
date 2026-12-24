//! TypeScriptから動かすpdfium（`web/app/src/worker/pdfium.ts`）と、開いているPDF。
//!
//! 描画はTypeScriptだけで行う。文字の選択と検索は、デスクトップ版と同じ処理を使う。

use crate::fs::message;
use async_trait::async_trait;
use js_sys::{Array, Float32Array, Uint32Array};
use papermagi_core::{Error, Result, pdf::TextExtractor};
use papermagi_pdf::{PageSize, PdfError, TextChar, ViewRect, plain_text, search::SearchText};
use std::{collections::HashMap, rc::Rc};
use uuid::Uuid;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[derive(Clone)]
    pub type Pdfium;

    /// 開いたPDFの番号。パスワードが必要なら `"locked"` を投げる。
    #[wasm_bindgen(method, catch)]
    fn open(this: &Pdfium, data: &[u8]) -> std::result::Result<u32, JsValue>;
    #[wasm_bindgen(method)]
    pub fn close(this: &Pdfium, doc: u32);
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
}

/// 開いているPDF。
pub struct Doc {
    /// pdfium側の番号。
    pub handle: u32,
    pub paper: Uuid,
    pub file: Uuid,
    pub pages: Vec<PageSize>,
    /// [`Pdfium::sizes`] の値。画面でも、注釈の位置を計算するのに使う。
    pub sizes: Vec<f32>,
    chars: HashMap<usize, Rc<Vec<TextChar>>>,
    texts: HashMap<usize, Rc<SearchText>>,
}

impl Doc {
    pub fn open(pdfium: &Pdfium, paper: Uuid, file: Uuid, data: &[u8]) -> Result<Self> {
        let handle = pdfium.open(data).map_err(error)?;
        let sizes = pdfium.sizes(handle).to_vec();
        let pages = sizes.as_chunks::<8>().0.iter();
        let pages = pages.map(|p| PageSize::new(p[0], p[1], [p[2], p[3], p[4], p[5], p[6], p[7]]));
        Ok(Self {
            handle,
            paper,
            file,
            pages: pages.collect(),
            sizes,
            chars: HashMap::new(),
            texts: HashMap::new(),
        })
    }

    pub fn chars(&mut self, pdfium: &Pdfium, page: usize) -> Result<Rc<Vec<TextChar>>> {
        if let Some(c) = self.chars.get(&page) {
            return Ok(c.clone());
        }
        let result = pdfium.chars(self.handle, page as u32).map_err(error)?;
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
        let chars = Rc::new(chars.collect::<Vec<_>>());
        self.chars.insert(page, chars.clone());
        Ok(chars)
    }

    pub fn text(&mut self, pdfium: &Pdfium, page: usize) -> Result<Rc<SearchText>> {
        if let Some(t) = self.texts.get(&page) {
            return Ok(t.clone());
        }
        let text = Rc::new(SearchText::new(&self.chars(pdfium, page)?));
        self.texts.insert(page, text.clone());
        Ok(text)
    }
}
