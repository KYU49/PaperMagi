use crate::{PdfError, TextChar, ViewRect};
use futures_channel::oneshot;
use papermagi_core::model::Rect;
use pdfium_render::prelude::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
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

/// ページの大きさ（pt）と、表示用の座標への変換。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    /// PDFの座標 (x, y) を、表示用の (a x + b y + c, d x + e y + f) にする。回転と切り取りを含む。
    to_view: [f32; 6],
}

impl PageSize {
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
    pub fn start() -> Result<Self, PdfError> {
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
        let page = b
            .destination()
            .and_then(|x| x.page_index().ok())
            .map(|i| i as usize);
        outline.push(OutlineItem {
            title: b.title().unwrap_or_default(),
            page,
            depth,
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
    PageSize {
        width,
        height,
        to_view,
    }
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

/// 改行をそろえ、ハイフンで分けた単語をつなぐ。
fn plain_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace("\u{2}\n", "")
        .replace("\u{fffe}\n", "")
        .replace(['\u{2}', '\u{fffe}', '\u{ad}'], "")
        .replace('\u{c}', "\n")
}
