//! 画面のある版（Web、Android、デスクトップ）が共用する部分。
//!
//! - `ops`: 画面からの操作。引数も結果もJSON。Web版とAndroid版が使う。
//! - `drive`: Google Driveへのログインと通信。デスクトップ版とAndroid版が使う。

#[cfg(feature = "native")]
pub mod drive;
#[cfg(feature = "native")]
mod engine;
pub mod ops;
#[cfg(feature = "native")]
pub mod pdf_store;
#[cfg(feature = "native")]
pub mod secrets;

#[cfg(feature = "native")]
pub use engine::EngineReader;

use async_trait::async_trait;
use papermagi_core::{
    Error, Result,
    library::{ImportCandidate, KnownReference, Library},
    metadata::HttpClient,
    storage::MaybeSendSync,
};
use papermagi_pdf::{PageSize, TextChar, search::SearchText};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

// 文言は、どのクレートも同じ `locales/` を使う。
rust_i18n::i18n!("../locales", fallback = "en");

/// `[幅, 高さ, a, b, c, d, e, f]`。画面で、注釈の位置を計算するのに使う（[`PageSize::new`]）。
pub type PageValues = [f32; 8];

/// pdfiumの動かし方。Web版はJavaScriptから、ほかはRustから動かす。
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait PdfReader: MaybeSendSync {
    /// 開いたPDFの番号と、ページの大きさ。番号は、描画するときにも使う。
    async fn open(&self, data: &[u8]) -> Result<(u32, Vec<PageValues>)>;
    fn close(&self, handle: u32);
    async fn chars(&self, handle: u32, page: usize) -> Result<Vec<TextChar>>;
}

/// 開いている同期フォルダ。
pub struct App {
    pub library: Library,
    http: Arc<dyn HttpClient>,
    reader: Arc<dyn PdfReader>,
    state: Mutex<State>,
}

/// 開いているPDFと、利用者の返事を待っている取り込み。番号で指定する。
#[derive(Default)]
struct State {
    next: u32,
    docs: HashMap<u32, Doc>,
    duplicates: HashMap<u32, ImportCandidate>,
    fillable: HashMap<u32, Vec<KnownReference>>,
}

impl State {
    fn number(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
}

/// 開いているPDF。
struct Doc {
    handle: u32,
    paper: Uuid,
    file: Uuid,
    pages: Vec<PageValues>,
    chars: HashMap<usize, Arc<Vec<TextChar>>>,
    texts: HashMap<usize, Arc<SearchText>>,
}

pub fn page_size(v: &PageValues) -> PageSize {
    PageSize::new(v[0], v[1], [v[2], v[3], v[4], v[5], v[6], v[7]])
}

impl App {
    pub fn new(library: Library, http: Arc<dyn HttpClient>, reader: Arc<dyn PdfReader>) -> Self {
        Self {
            library,
            http,
            reader,
            state: Mutex::default(),
        }
    }

    /// 途中の同期をやめる。閉じる前に呼ぶ。
    pub fn stop(&self) {
        self.library.stop();
    }

    /// 画面からの操作。引数も結果もJSON。形は [`ops::Op`] を参照。
    pub async fn run(&self, op: &str) -> Result<String> {
        let op = serde_json::from_str(op).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(self.perform(op).await?.to_string())
    }

    /// PDFか文献ファイルを1つ取り込む。結果はJSON。
    pub async fn import(&self, name: &str, data: Vec<u8>) -> Result<String> {
        Ok(self.import_file(name, data).await?.to_string())
    }

    /// 論文にファイルを追加する。同じものがすでにあれば `false`。
    pub async fn add_file(&self, paper: Uuid, name: &str, data: Vec<u8>) -> Result<bool> {
        self.library.add_file(paper, name, data).await
    }

    /// PDF以外のファイルの中身。
    pub async fn attachment(&self, paper: Uuid, file: Uuid) -> Result<Vec<u8>> {
        let paper = self.library.repository().paper(paper).await?;
        let found = paper.active_attachments().find(|a| a.id == file);
        let found = found.ok_or_else(|| Error::NotFound(file.to_string()))?;
        self.library.read_attachment(found).await
    }

    /// 引用の書式（`.csl`）を追加する。結果はJSON。
    pub async fn add_style(&self, csl: &[u8]) -> Result<String> {
        let added = self.library.add_style(csl, Some(&*self.http)).await?;
        serde_json::to_string(&added).map_err(|e| Error::Invalid(e.to_string()))
    }

    /// 待つ処理（`await`）をまたいで持たないこと。
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn doc<T>(&self, doc: u32, f: impl FnOnce(&mut Doc) -> T) -> Result<T> {
        let mut state = self.state();
        let d = state.docs.get_mut(&doc);
        Ok(f(d.ok_or_else(|| Error::NotFound(doc.to_string()))?))
    }

    async fn chars(&self, doc: u32, page: usize) -> Result<Arc<Vec<TextChar>>> {
        let (handle, known) = self.doc(doc, |d| (d.handle, d.chars.get(&page).cloned()))?;
        if let Some(c) = known {
            return Ok(c);
        }
        let chars = Arc::new(self.reader.chars(handle, page).await?);
        self.doc(doc, |d| d.chars.insert(page, chars.clone()))?;
        Ok(chars)
    }

    async fn text(&self, doc: u32, page: usize) -> Result<Arc<SearchText>> {
        if let Some(t) = self.doc(doc, |d| d.texts.get(&page).cloned())? {
            return Ok(t);
        }
        let text = Arc::new(SearchText::new(&self.chars(doc, page).await?));
        self.doc(doc, |d| d.texts.insert(page, text.clone()))?;
        Ok(text)
    }

    fn close(&self, doc: u32) {
        let closed = self.state().docs.remove(&doc);
        if let Some(d) = closed {
            self.reader.close(d.handle);
        }
    }
}
