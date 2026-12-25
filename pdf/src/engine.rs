use crate::{OutlineItem, PageSize, PdfError, TextChar, ViewRect, page::plain_text};
use futures_channel::oneshot;
use papermagi_core::model::Rect;
use pdfium_render::prelude::{PdfDestinationViewSettings as View, *};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

/// 座標の計算に使う倍率。pdfiumは整数の画素で返すので、細かい目盛りで計算してから戻す。
const SCALE: f32 = 20.0;

type Reply<T> = oneshot::Sender<Result<T, PdfError>>;

enum Request {
    Open(Vec<u8>, Reply<(u64, DocumentInfo)>),
    Render {
        doc: u64,
        page: usize,
        width: u32,
        reply: Reply<Bitmap>,
    },
    Text {
        doc: u64,
        page: usize,
        reply: Reply<Vec<TextChar>>,
    },
    ExtractText(Vec<u8>, Reply<Vec<String>>),
    Close(u64),
}

#[derive(Clone, Debug)]
pub struct DocumentInfo {
    pub pages: Vec<PageSize>,
    pub outline: Vec<OutlineItem>,
}

/// 描画したページ。1画素は青・緑・赤・不透明度の順の4バイト。
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// pdfiumを動かすスレッドへの窓口。複製しても同じスレッドを使う。
#[derive(Clone)]
pub struct PdfEngine {
    tx: Sender<Request>,
}

/// 開いているPDF。捨てると、pdfium側も閉じる。
pub struct OpenDocument {
    id: u64,
    engine: PdfEngine,
    pub info: DocumentInfo,
}

impl Drop for OpenDocument {
    fn drop(&mut self) {
        let _ = self.engine.tx.send(Request::Close(self.id));
    }
}

fn candidates() -> Vec<PathBuf> {
    let name = Pdfium::pdfium_platform_library_name();
    let mut out: Vec<PathBuf> = std::env::var_os("PAPERMAGI_PDFIUM")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Ok(exe) = std::env::current_exe() {
        // 配布時は実行ファイルの隣、開発中はリポジトリの vendor/pdfium
        // Rust 1.100以降、テストの実行ファイルは target/debug/build/<名前>/<番号>/out/ に置かれる
        let depth = if cfg!(debug_assertions) { 8 } else { 5 };
        for dir in exe.ancestors().skip(1).take(depth) {
            out.push(dir.join(&name));
            out.push(dir.join("vendor/pdfium").join(&name));
        }
    }
    out
}

impl PdfEngine {
    /// pdfiumを読み込んで、専用のスレッドを始める。
    ///
    /// pdfiumは1つのプロセスで1回しか初期化できないので、2回目からは同じものを返す。
    /// Android版は、保存先を切り替えるたびに呼ぶ。
    pub fn start() -> Result<Self, PdfError> {
        static STARTED: Mutex<Option<PdfEngine>> = Mutex::new(None);
        let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = &*started {
            return Ok(engine.clone());
        }
        let engine = Self::spawn()?;
        *started = Some(engine.clone());
        Ok(engine)
    }

    fn spawn() -> Result<Self, PdfError> {
        let path = candidates().into_iter().find(|p| p.is_file());
        let (tx, rx) = channel();
        let (ready_tx, ready_rx) = channel();
        thread::Builder::new()
            .name("pdfium".into())
            .spawn(move || match load(path.as_deref()) {
                Ok(pdfium) => {
                    let _ = ready_tx.send(Ok(()));
                    // アプリの終了まで使うので解放しない。開いた文書がpdfiumを参照できるようにする
                    run(Box::leak(Box::new(pdfium)), rx);
                }
                Err(e) => drop(ready_tx.send(Err(e))),
            })
            .map_err(|e| PdfError::Pdfium(e.to_string()))?;
        ready_rx.recv().map_err(|_| PdfError::Stopped)??;
        Ok(Self { tx })
    }

    async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, PdfError> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(make(tx)).map_err(|_| PdfError::Stopped)?;
        rx.await.map_err(|_| PdfError::Stopped)?
    }

    pub async fn open(&self, data: Vec<u8>) -> Result<Arc<OpenDocument>, PdfError> {
        let (id, info) = self.ask(|r| Request::Open(data, r)).await?;
        Ok(Arc::new(OpenDocument {
            id,
            engine: self.clone(),
            info,
        }))
    }

    /// 全ページのテキスト。
    pub async fn extract_text(&self, data: Vec<u8>) -> Result<Vec<String>, PdfError> {
        self.ask(|r| Request::ExtractText(data, r)).await
    }
}

#[async_trait::async_trait]
impl papermagi_core::pdf::TextExtractor for PdfEngine {
    async fn extract(&self, data: &[u8]) -> Option<Vec<String>> {
        self.extract_text(data.to_vec()).await.ok()
    }

    async fn letters(&self, data: &[u8], pages: &[u32]) -> Option<Vec<Vec<Rect>>> {
        let doc = self.open(data.to_vec()).await.ok()?;
        let mut out = vec![];
        for page in pages {
            let i = page.checked_sub(1)? as usize;
            let size = doc.info.pages.get(i)?;
            out.push(crate::letters(size, &doc.text(i).await.ok()?));
        }
        Some(out)
    }
}

impl OpenDocument {
    /// 幅が `width` 画素になるように描画する。PDFにある注釈も描く。
    pub async fn render(&self, page: usize, width: u32) -> Result<Bitmap, PdfError> {
        self.engine
            .ask(|reply| Request::Render {
                doc: self.id,
                page,
                width,
                reply,
            })
            .await
    }

    pub async fn text(&self, page: usize) -> Result<Vec<TextChar>, PdfError> {
        self.engine
            .ask(|reply| Request::Text {
                doc: self.id,
                page,
                reply,
            })
            .await
    }
}

fn load(path: Option<&Path>) -> Result<Pdfium, PdfError> {
    let bindings = match path {
        Some(p) => Pdfium::bind_to_library(p),
        None => Pdfium::bind_to_system_library(),
    };
    bindings
        .map(Pdfium::new)
        .map_err(|e| PdfError::LibraryNotFound(format!("{e:?}")))
}

fn error(e: PdfiumError) -> PdfError {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            PdfError::Locked
        }
        e => PdfError::Pdfium(format!("{e:?}")),
    }
}

fn run(pdfium: &'static Pdfium, rx: Receiver<Request>) {
    let mut docs: HashMap<u64, PdfDocument<'static>> = HashMap::new();
    let mut next = 0;
    // 依頼した側が待つのをやめていれば（すでに画面の外など）、処理しない
    while let Ok(request) = rx.recv() {
        match request {
            Request::Open(data, reply) => {
                let result = pdfium
                    .load_pdf_from_byte_vec(data, None)
                    .map_err(error)
                    .and_then(|d| {
                        let info = info(&d)?;
                        next += 1;
                        docs.insert(next, d);
                        Ok((next, info))
                    });
                if let Err(Ok((id, _))) = reply.send(result) {
                    docs.remove(&id);
                }
            }
            Request::Render {
                doc,
                page,
                width,
                reply,
            } if !reply.is_canceled() => {
                let _ = reply.send(with_page(&docs, doc, page, |p| render(p, width)));
            }
            Request::Text { doc, page, reply } if !reply.is_canceled() => {
                let _ = reply.send(with_page(&docs, doc, page, text));
            }
            Request::ExtractText(data, reply) => {
                let result = pdfium
                    .load_pdf_from_byte_vec(data, None)
                    .map_err(error)
                    .and_then(|d| {
                        d.pages()
                            .iter()
                            .map(|p| Ok(plain_text(&p.text().map_err(error)?.all())))
                            .collect()
                    });
                let _ = reply.send(result);
            }
            Request::Close(id) => drop(docs.remove(&id)),
            Request::Render { .. } | Request::Text { .. } => {}
        }
    }
}

fn with_page<T>(
    docs: &HashMap<u64, PdfDocument<'static>>,
    doc: u64,
    page: usize,
    f: impl FnOnce(&PdfPage) -> Result<T, PdfError>,
) -> Result<T, PdfError> {
    let d = docs.get(&doc).ok_or(PdfError::Stopped)?;
    f(&d.pages().get(page as PdfPageIndex).map_err(error)?)
}

fn info(d: &PdfDocument) -> Result<DocumentInfo, PdfError> {
    let pages = d.pages().iter().map(|p| page_size(&p)).collect::<Vec<_>>();
    if pages.is_empty() {
        return Err(PdfError::Pdfium("no pages".into()));
    }
    let mut outline = vec![];
    let mut stack: Vec<(PdfBookmark, usize)> =
        d.bookmarks().root().map(|b| (b, 0)).into_iter().collect();
    while let Some((b, depth)) = stack.pop() {
        // 循環した目次で終わらなくなるのを防ぐ
        if outline.len() >= 5000 {
            break;
        }
        let destination = b.destination();
        let page = destination.as_ref().and_then(|x| x.page_index().ok());
        let page = page.map(|i| i as usize);
        let at = destination.and_then(|x| x.view_settings().ok());
        let y = at.and_then(|v| match v {
            View::SpecificCoordinatesAndZoom(_, y, _)
            | View::FitPageHorizontallyToWindow(y)
            | View::FitBoundsHorizontallyToWindow(y) => y,
            View::FitPageToRectangle(r) => Some(r.top()),
            _ => None,
        });
        let size = page.and_then(|p| pages.get(p));
        outline.push(OutlineItem {
            title: b.title().unwrap_or_default(),
            page,
            depth,
            y: y.zip(size).map(|(y, s)| s.point_to_view(0.0, y.value).1),
        });
        if let Some(n) = b.next_sibling() {
            stack.push((n, depth));
        }
        if let Some(c) = b.first_child() {
            stack.push((c, depth + 1));
        }
    }
    Ok(DocumentInfo { pages, outline })
}

/// 座標の変換は、離れた3点の移り先から求める。回転や切り取りの計算をpdfiumに任せるため。
fn page_size(p: &PdfPage) -> PageSize {
    const FAR: f32 = 1000.0;
    let (width, height) = (p.width().value, p.height().value);
    let config = PdfRenderConfig::new().set_target_width((width * SCALE) as Pixels);
    let at = |x, y| {
        p.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config)
            .map(|(x, y)| (x as f32 / SCALE, y as f32 / SCALE))
    };
    let to_view = match (at(0.0, 0.0), at(FAR, 0.0), at(0.0, FAR)) {
        (Ok(o), Ok(x), Ok(y)) => {
            // 90度単位の回転しかないので、係数は-1、0、1のどれか
            let k = |v: f32, o: f32| ((v - o) / FAR).round();
            [k(x.0, o.0), k(y.0, o.0), o.0, k(x.1, o.1), k(y.1, o.1), o.1]
        }
        _ => [1.0, 0.0, 0.0, 0.0, -1.0, height],
    };
    PageSize::new(width, height, to_view)
}

fn render(p: &PdfPage, width: u32) -> Result<Bitmap, PdfError> {
    let config = PdfRenderConfig::new()
        .set_target_width(width as Pixels)
        .render_annotations(true)
        .set_reverse_byte_order(false);
    let b = p.render_with_config(&config).map_err(error)?;
    let mut bgra = b.as_raw_bytes();
    // 不透明度が入っていない形式で返ることがある
    bgra.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|px| px[3] = 255);
    let (width, height) = (b.width() as u32, b.height() as u32);
    if bgra.len() != (width * height * 4) as usize {
        return Err(PdfError::Pdfium("unexpected pixel format".into()));
    }
    Ok(Bitmap {
        width,
        height,
        bgra,
    })
}

fn text(p: &PdfPage) -> Result<Vec<TextChar>, PdfError> {
    let config = PdfRenderConfig::new().set_target_width((p.width().value * SCALE) as Pixels);
    let t = p.text().map_err(error)?;
    let point = |x, y| {
        p.points_to_pixels(x, y, &config)
            .ok()
            .map(|(x, y)| (x as f32 / SCALE, y as f32 / SCALE))
    };
    Ok(t.chars()
        .iter()
        .filter_map(|c| {
            let ch = c.unicode_char()?;
            let rect = c
                .loose_bounds()
                .ok()
                .filter(|_| !ch.is_whitespace() && !ch.is_control())
                .and_then(|r| {
                    let (a, b) = (point(r.left(), r.top())?, point(r.right(), r.bottom())?);
                    Some(ViewRect {
                        x: a.0.min(b.0),
                        y: a.1.min(b.1),
                        width: (a.0 - b.0).abs(),
                        height: (a.1 - b.1).abs(),
                    })
                });
            Some(TextChar { ch, rect })
        })
        .collect())
}
