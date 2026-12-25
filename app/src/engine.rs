//! Rustから動かすpdfiumを、[`PdfReader`] につなぐ。

use crate::{PageValues, PdfReader};
use async_trait::async_trait;
use papermagi_core::{Error, Result};
use papermagi_pdf::{Bitmap, OpenDocument, OutlineItem, PdfEngine, PdfError, TextChar};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

fn error(e: PdfError) -> Error {
    Error::Invalid(e.to_string())
}

pub struct EngineReader {
    /// pdfiumがなければ `None`。一覧や書誌の整理はできるようにする。
    engine: Option<PdfEngine>,
    open: Mutex<(u32, HashMap<u32, Arc<OpenDocument>>)>,
}

impl EngineReader {
    pub fn new(engine: Option<PdfEngine>) -> Self {
        Self {
            engine,
            open: Mutex::default(),
        }
    }

    fn document(&self, handle: u32) -> Result<Arc<OpenDocument>> {
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let found = open.1.get(&handle).cloned();
        found.ok_or_else(|| Error::NotFound(handle.to_string()))
    }

    pub async fn render(&self, handle: u32, page: usize, width: u32) -> Result<Bitmap> {
        let doc = self.document(handle)?;
        doc.render(page, width).await.map_err(error)
    }

    pub fn outline(&self, handle: u32) -> Result<Vec<OutlineItem>> {
        Ok(self.document(handle)?.info.outline.clone())
    }
}

#[async_trait]
impl PdfReader for EngineReader {
    async fn open(&self, data: &[u8]) -> Result<(u32, Vec<PageValues>)> {
        let missing = || error(PdfError::LibraryNotFound(String::new()));
        let engine = self.engine.as_ref().ok_or_else(missing)?;
        let doc = engine.open(data.to_vec()).await.map_err(error)?;
        let pages = doc.info.pages.iter().map(|p| p.values()).collect();
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.0 += 1;
        let handle = open.0;
        open.1.insert(handle, doc);
        Ok((handle, pages))
    }

    fn close(&self, handle: u32) {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.1.remove(&handle);
    }

    async fn chars(&self, handle: u32, page: usize) -> Result<Vec<TextChar>> {
        self.document(handle)?.text(page).await.map_err(error)
    }
}
