//! 1つの論文のPDF表示。連続スクロールで、見えているページの前後だけを描画する。

mod annotate;
mod cited;
mod translated;

pub use annotate::{PdfEvent, Tool, add_unseen, place};

use crate::{ime, locale, session::Session, theme, ui, workspace::Workspace};
use annotate::{Annotating, Overlay};
use cited::Citations;
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, ElementExt as _,
    input::{Textarea, TextareaState},
    scroll::{ScrollableElement as _, ScrollbarAxis},
};
use papermagi_core::{
    model::{Annotation, AnnotationKind, AnnotationStorage, FileRole, Paper, PaperFile},
    pdf::sha256_hex,
};
use papermagi_pdf::{
    OpenDocument, OutlineItem, PageSize, TextChar, ViewRect,
    references::{self, Reference},
    search::{SearchOptions, SearchText, compile},
};
use rust_i18n::t;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::Duration,
};
use translated::Translated;
use uuid::Uuid;

actions!(pdf, [CopySelection, Undo, ClearSelection]);

const GAP: f32 = 14.0;
/// 論文全体へのコメントの高さを覚えておく名前。
const MEMO: &str = "memo";
/// ページと右の欄の間の、注釈の引き出し線を通すすき間。
/// 右の欄を切り替えてもページが動かないように、注釈を出していなくても空けておく。
const GUTTER: f32 = 24.0;
/// 倍率1.0で、1ptを何論理ピクセルにするか。
const PX_PER_PT: f32 = 96.0 / 72.0;
/// 移動先を点滅させる時間と回数。
const FLASH: Duration = Duration::from_millis(1800);
const FLASHES: f32 = 3.0;
/// 見えているページの前後に残しておく、描画済みのページ数。
const KEEP_PAGES: usize = 4;

/// 読んでいる位置。`y` はページ上端からの距離（pt）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Position {
    page: usize,
    y: f32,
    zoom: f32,
}

/// 横に並べたページの1段（論理ピクセル）。
struct Row {
    pages: Range<usize>,
    top: f32,
    height: f32,
}

/// 左に出す欄の中身。
#[derive(Clone, Copy, Default, PartialEq)]
enum Contents {
    #[default]
    Outline,
    References,
}

/// 点滅させる場所。
struct Flash {
    page: usize,
    rects: Vec<ViewRect>,
    /// 続けて押したときも、点滅をはじめからやり直すための番号。
    id: usize,
    _task: Task<()>,
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub options: SearchOptions,
    pub error: Option<String>,
    /// 該当箇所（ページ番号と、行ごとの矩形）。
    hits: Vec<(usize, Vec<ViewRect>)>,
    current: usize,
    pub running: bool,
    task: Option<Task<()>>,
}

impl Search {
    /// 「現在位置 / 件数」。
    pub fn counter(&self) -> (usize, usize) {
        (
            if self.hits.is_empty() {
                0
            } else {
                self.current + 1
            },
            self.hits.len(),
        )
    }
}

#[derive(Clone, PartialEq)]
struct ImageKey {
    /// 幅（画素）。
    width: u32,
    revision: usize,
    overlay: Overlay,
}

pub struct PdfView {
    session: Arc<Session>,
    workspace: WeakEntity<Workspace>,
    pub paper_id: Uuid,
    pub files: Vec<PaperFile>,
    pub file: usize,
    doc: Option<Arc<OpenDocument>>,
    error: Option<SharedString>,
    pub zoom: f32,
    scroll: ScrollHandle,
    /// 描画済みのページと、そのときの条件。条件が変わったら描き直す。
    images: HashMap<usize, (ImageKey, Arc<RenderImage>)>,
    pending: HashSet<usize>,
    /// 文字とその位置。選択に使う。
    chars: HashMap<usize, Arc<Vec<TextChar>>>,
    /// `doc` を新しいPDFに差し替えるたびに増やす。
    revision: usize,
    texts: HashMap<usize, Arc<SearchText>>,
    /// 次に描画するときに移動する位置。
    jump: Option<Position>,
    saved: Option<Position>,
    save_task: Option<Task<()>>,
    pub show_outline: bool,
    contents: Contents,
    /// 引用文献の一覧。読み取るまでは `None`。
    references: Option<Arc<Vec<Reference>>>,
    reading_references: Option<Task<()>>,
    cited: Citations,
    /// 目次と引用文献の一覧の、スクロールした位置。
    contents_scroll: [ScrollHandle; 2],
    flash: Option<Flash>,
    ann: Annotating,
    focus: FocusHandle,
    show_notes: bool,
    /// 注釈の欄の幅。
    notes_width: f32,
    /// 注釈の一番上に出す、論文全体へのコメントの入力欄。
    memo: Option<Entity<TextareaState>>,
    /// 注釈の表示の高さ。描画してみないと分からないので、描画のたびに記録する。
    note_heights: HashMap<String, f32>,
    /// 初めて開いたPDFを、描画したときに幅に合わせる。
    fit_on_open: bool,
    /// 2ページずつ並べて表示するか。
    spread: bool,
    /// 見開きにしたので、描画したときに幅に合わせる。
    fit_spread: bool,
    /// 見開きをやめたときに戻す倍率。
    single_zoom: f32,
    /// 今表示しているPDFのハッシュと、最後に確かめたときの更新の印。
    digest: String,
    checked: Option<String>,
    checking: bool,
    pub search: Search,
    translated: Option<Translated>,
    /// 開き直すたびに増やし、古い読み込みの結果を捨てるのに使う。
    generation: usize,
    /// タブを選ぶまでは、PDFを読み込まない。
    awake: bool,
}

impl PdfView {
    /// `file` は最初に表示するPDF。`None` なら本文。
    pub fn new(
        session: Arc<Session>,
        workspace: WeakEntity<Workspace>,
        paper: &Paper,
        file: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut files: Vec<PaperFile> = paper.active_files().cloned().collect();
        files.sort_by_key(|f| f.role != FileRole::Main);
        let first = files.iter().position(|f| Some(f.id) == file);
        let this = Self {
            session,
            workspace,
            paper_id: paper.id,
            files,
            file: first.unwrap_or(0),
            doc: None,
            error: None,
            zoom: 1.0,
            scroll: ScrollHandle::new(),
            images: HashMap::new(),
            pending: HashSet::new(),
            chars: HashMap::new(),
            revision: 0,
            texts: HashMap::new(),
            jump: None,
            saved: None,
            save_task: None,
            show_outline: false,
            contents: Contents::Outline,
            references: None,
            reading_references: None,
            cited: Citations::default(),
            contents_scroll: Default::default(),
            flash: None,
            ann: Annotating::default(),
            focus: cx.focus_handle(),
            show_notes: true,
            notes_width: ui::DETAIL_WIDTH,
            memo: None,
            note_heights: HashMap::new(),
            fit_on_open: false,
            spread: false,
            fit_spread: false,
            single_zoom: 1.0,
            digest: String::new(),
            checked: None,
            checking: false,
            search: Search::default(),
            translated: None,
            generation: 0,
            awake: false,
        };
        // ウィンドウを閉じたときも、書き込んでから終わる
        cx.on_release(|this, _| this.flush(true)).detach();
        this
    }

    /// 初めて見るときに読み込む。
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.awake, true) {
            self.load(cx);
            self.load_translation(false, cx);
        }
    }

    /// PDFの役割が変わったとき。見ているPDFは変えない。
    pub fn set_roles(&mut self, paper: &Paper, cx: &mut Context<Self>) {
        let shown = self.files.get(self.file).map(|f| f.id);
        let mut files: Vec<PaperFile> = paper.active_files().cloned().collect();
        files.sort_by_key(|f| f.role != FileRole::Main);
        self.file = files.iter().position(|f| Some(f.id) == shown).unwrap_or(0);
        self.files = files;
        self.drop_translation(cx);
        self.load_translation(false, cx);
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.release_images(cx);
        self.generation += 1;
        self.doc = None;
        self.error = None;
        self.checked = None;
        self.checking = false;
        self.texts.clear();
        self.chars.clear();
        self.ann.reset();
        (self.references, self.reading_references, self.flash) = (None, None, None);
        self.cited = Citations::default();
        self.contents_scroll = Default::default();
        self.saved = None;
        self.search.hits.clear();
        let Some(file) = self.files.get(self.file).cloned() else {
            self.error = Some(tr!("reader.no_pdf"));
            return;
        };
        let (session, paper_id, generation) =
            (self.session.clone(), self.paper_id, self.generation);
        let task = self.session.spawn(async move {
            let (data, _) = session
                .library
                .read_pdf(&file)
                .await
                .map_err(|e| e.to_string())?;
            let engine = session
                .pdf
                .clone()
                .ok_or_else(|| t!("reader.no_pdfium").into_owned())?;
            let doc = engine.open(data.clone()).await.map_err(|e| e.to_string())?;
            let notes = annotate::open(&session, paper_id, file.id, &data, &doc).await;
            let state = session
                .library
                .repository()
                .reading_state(paper_id)
                .await
                .ok()
                .flatten();
            let position =
                state.and_then(|s| s.positions.into_iter().find(|p| p.file_id == file.id));
            Ok::<_, String>((doc, sha256_hex(&data), position, notes))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((doc, digest, position, notes)) => {
                        this.fit_on_open = position.is_none();
                        let last = doc.info.pages.len() - 1;
                        let p = position.map_or(
                            // 最初のページの上のすき間も見せる
                            Position {
                                page: 0,
                                y: -100.0,
                                zoom: 1.0,
                            },
                            |p| Position {
                                page: (p.page.max(1) as usize - 1).min(last),
                                y: p.y,
                                zoom: p.zoom.clamp(0.25, 5.0),
                            },
                        );
                        this.zoom = p.zoom;
                        this.single_zoom = p.zoom;
                        this.fit_spread = this.spread;
                        this.digest = digest;
                        this.saved = Some(p);
                        this.jump = Some(p);
                        this.doc = Some(doc);
                        this.opened(notes, cx);
                        this.fill_contents(cx);
                        if !this.search.query.is_empty() {
                            this.run_search(cx);
                        }
                    }
                    Err(e) => this.error = Some(e.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 他のアプリや端末がPDFを変えていたら、読んでいる位置のまま新しい内容に差し替える。
    pub fn check_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(self.file).cloned() else {
            return;
        };
        if self.doc.is_none() || self.checking || self.ann.busy() {
            return;
        }
        self.checking = true;
        let (session, paper, generation) = (self.session.clone(), self.paper_id, self.generation);
        let (checked, digest) = (self.checked.clone(), self.digest.clone());
        let task = self.session.spawn(async move {
            let revision = session.library.pdf_revision(&file).await.ok()?;
            if revision.is_none() || revision == checked {
                return None;
            }
            let (data, _) = session.library.read_pdf(&file).await.ok()?;
            let new = sha256_hex(&data);
            if new == digest {
                return Some((revision, new, None));
            }
            // 書き込みや同期の途中なら開けない。次に確かめるときにやり直す
            let doc = session.pdf.as_ref()?.open(data.clone()).await.ok()?;
            let notes = annotate::open(&session, paper, file.id, &data, &doc).await;
            Some((revision, new, Some((doc, notes))))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.checking = false;
                let Some((revision, digest, new)) = result else {
                    return;
                };
                if let Some((doc, notes)) = new {
                    // 待っている間に注釈を変えたら、次に確かめるときにやり直す
                    if this.ann.busy() {
                        return;
                    }
                    this.replace(doc, notes, cx);
                }
                (this.checked, this.digest) = (revision, digest);
            });
        })
        .detach();
    }

    fn replace(
        &mut self,
        doc: Arc<OpenDocument>,
        notes: Option<annotate::Opened>,
        cx: &mut Context<Self>,
    ) {
        let mut p = self.jump.unwrap_or_else(|| self.position());
        p.page = p.page.min(doc.info.pages.len() - 1);
        self.jump = Some(p);
        self.generation += 1;
        // 描いてある画像は、新しいものができるまで残しておく
        self.revision += 1;
        self.pending.clear();
        self.texts.clear();
        self.chars.clear();
        self.clear_selection(cx);
        self.doc = Some(doc);
        self.opened(notes, cx);
        self.run_search(cx);
    }

    fn release_images(&mut self, cx: &mut Context<Self>) {
        for (_, (_, image)) in self.images.drain() {
            cx.drop_image(image, None);
        }
        self.pending.clear();
    }

    /// タブを閉じるときに呼ぶ。
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.save_position_now();
        self.flush(false);
        self.release_images(cx);
        self.generation += 1;
        self.doc = None;
    }

    // ---- 配置 ----

    fn scale(&self) -> f32 {
        self.zoom * PX_PER_PT
    }

    /// 横に並べるページの数。
    fn columns(&self) -> usize {
        let many = self.doc.as_ref().is_some_and(|d| d.info.pages.len() > 1);
        if self.spread && many { 2 } else { 1 }
    }

    /// 上から順に、ページの段。
    fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        let (n, s) = (self.columns(), self.scale());
        let pages = self.doc.as_ref().map_or(&[][..], |d| &d.info.pages);
        let mut top = GAP;
        pages.chunks(n).enumerate().map(move |(i, row)| {
            let height = row.iter().map(|p| p.height).fold(0.0, f32::max) * s;
            let row = Row {
                pages: i * n..i * n + row.len(),
                top,
                height,
            };
            top += height + GAP;
            row
        })
    }

    /// 段の幅（pt）。最後に1ページだけ残ったときは、左に寄せるために2ページ分とする。
    fn row_width(&self, row: &[PageSize]) -> f32 {
        let width: f32 = row.iter().map(|p| p.width).sum();
        width * self.columns() as f32 / row.len() as f32
    }

    /// 各ページの上端（論理ピクセル）。
    fn page_top(&self, page: usize) -> f32 {
        let row = self.rows().nth(page / self.columns());
        row.map_or(0.0, |r| r.top)
    }

    fn position(&self) -> Position {
        let top = -f32::from(self.scroll.offset().y);
        let (mut page, mut start) = (0, GAP);
        for r in self.rows() {
            (page, start) = (r.pages.start, r.top);
            if top < r.top + r.height + GAP {
                break;
            }
        }
        Position {
            page,
            y: (top - start) / self.scale(),
            zoom: self.zoom,
        }
    }

    fn go_to(&self, p: Position) {
        let y = (self.page_top(p.page) + p.y * self.scale()).max(0.0);
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(-y)));
    }

    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let p = Position {
            zoom: zoom.clamp(0.25, 5.0),
            ..self.position()
        };
        self.zoom = p.zoom;
        self.jump = Some(p);
        cx.notify();
    }

    /// ページと注釈の両方が、横に収まる倍率にする。
    pub fn fit_width(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.fitting_zoom(), cx);
    }

    fn fitting_zoom(&self) -> f32 {
        let view = f32::from(self.scroll.bounds().size.width);
        let available = view - self.beside_pages() - self.gaps() - 8.0;
        available / (self.widest() * PX_PER_PT)
    }

    /// いちばん広い段の幅（pt）。ページの間のすき間は含まない。
    fn widest(&self) -> f32 {
        let rows = self.doc.iter().flat_map(|d| {
            let rows = d.info.pages.chunks(self.columns());
            rows.map(|r| self.row_width(r))
        });
        rows.fold(1.0, f32::max)
    }

    /// 横方向の、ページの間と両端のすき間の合計。倍率では変わらない。
    fn gaps(&self) -> f32 {
        GAP * (self.columns() + 1) as f32
    }

    /// 見開きにするか、1ページずつに戻す。読んでいる位置は変えない。
    pub fn set_spread(&mut self, spread: bool, cx: &mut Context<Self>) {
        if self.spread == spread {
            return;
        }
        if self.doc.is_some() && !self.fit_on_open {
            let p = self.jump.unwrap_or_else(|| self.position());
            if spread {
                self.single_zoom = p.zoom;
                self.fit_spread = true;
            } else {
                self.zoom = self.single_zoom;
                self.fit_spread = false;
            }
            self.jump = Some(Position {
                zoom: self.zoom,
                ..p
            });
        }
        self.spread = spread;
        cx.notify();
    }

    /// 注釈の欄の幅。出していなければ0。
    fn panel_width(&self) -> f32 {
        if self.show_notes {
            self.notes_width
        } else {
            0.0
        }
    }

    /// ページの右に空ける幅。
    fn beside_pages(&self) -> f32 {
        GUTTER + self.panel_width()
    }

    /// 中身の左端から見た、注釈の欄の左端。横に動かしても、いつも画面の右端に置く。
    fn panel_left(&self) -> f32 {
        let (view, content) = (
            f32::from(self.scroll.bounds().size.width),
            self.content_width(),
        );
        let moved = -f32::from(self.scroll.offset().x);
        view + moved.clamp(0.0, (content - view).max(0.0)) - self.margin() - self.panel_width()
    }

    /// ページと注釈を合わせた、中身全体の幅。
    fn content_width(&self) -> f32 {
        self.widest() * self.scale() + self.gaps() + self.beside_pages()
    }

    fn content_height(&self) -> f32 {
        self.rows().last().map_or(0.0, |r| r.top + r.height + GAP)
    }

    // ---- 画面の帯からの操作 ----

    pub fn toggle_outline(&mut self, cx: &mut Context<Self>) {
        self.show_outline ^= true;
        self.fill_contents(cx);
        cx.notify();
    }

    fn show_contents(&mut self, contents: Contents, cx: &mut Context<Self>) {
        self.contents = contents;
        self.fill_contents(cx);
        cx.notify();
    }

    /// 左の欄に出すものを用意する。
    fn fill_contents(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone().filter(|_| self.show_outline) else {
            return;
        };
        if doc.info.outline.is_empty() {
            self.contents = Contents::References;
        }
        let waiting = self.references.is_some() || self.reading_references.is_some();
        if self.contents == Contents::Outline || waiting {
            return;
        }
        let task = self.session.spawn(async move {
            let mut pages = vec![];
            for (i, size) in doc.info.pages.iter().enumerate() {
                pages.push((*size, doc.text(i).await.unwrap_or_default()));
            }
            references::references(&pages)
        });
        self.reading_references = Some(cx.spawn(async move |this, cx| {
            let found = task.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.references = Some(Arc::new(found));
                this.reading_references = None;
                cx.notify();
            });
        }));
    }

    /// 目次の見出しへ移動して、点滅させる。
    fn go_to_heading(&mut self, item: OutlineItem, cx: &mut Context<Self>) {
        let (Some(doc), Some(page)) = (self.doc.clone(), item.page) else {
            return;
        };
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let chars = doc.text(page).await.unwrap_or_default();
            let found = references::heading(&chars, &item);
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    let y = item.y.unwrap_or(0.0);
                    this.flash_at(page, found.into_iter().collect(), y, cx);
                }
            });
        })
        .detach();
    }

    /// `rects` が見えるところへ移動して、点滅させる。なければ `y` の高さへ移動する。
    fn flash_at(&mut self, page: usize, rects: Vec<ViewRect>, y: f32, cx: &mut Context<Self>) {
        let view = f32::from(self.scroll.bounds().size.height);
        let top = rects.iter().map(|r| r.y).reduce(f32::min).unwrap_or(y);
        // 前の行も少し見せる
        let above = (view * 0.15).min(100.0) / self.scale();
        self.go_to(Position {
            page,
            y: top - above,
            zoom: self.zoom,
        });
        let id = self.flash.as_ref().map_or(0, |f| f.id + 1);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |this, cx| {
                this.flash = None;
                cx.notify();
            });
        });
        self.flash = Some(Flash {
            page,
            rects,
            id,
            _task: task,
        });
        cx.notify();
    }

    /// ページに重ねる点滅。
    fn render_flash(&self, page: usize, cx: &App) -> Option<impl IntoElement + use<>> {
        let f = self.flash.as_ref().filter(|f| f.page == page)?;
        let (s, color) = (self.scale(), cx.theme().drag_border);
        let marks = f.rects.iter().map(move |r| {
            div()
                .absolute()
                .left(px(r.x * s - 4.0))
                .top(px(r.y * s - 2.0))
                .w(px(r.width * s + 8.0))
                .h(px(r.height * s + 4.0))
                .rounded_sm()
                .bg(color)
        });
        let marks = div().absolute().inset_0().children(marks);
        Some(
            marks.with_animation(("flash", f.id), Animation::new(FLASH), |d, t| {
                let wave = (t * FLASHES * std::f32::consts::TAU).cos();
                d.opacity(0.35 * (1.0 - wave) / 2.0)
            }),
        )
    }

    /// 今のページと、全体のページ数。
    pub fn page(&self) -> (usize, usize) {
        self.doc
            .as_ref()
            .map_or((0, 0), |d| (self.position().page + 1, d.info.pages.len()))
    }

    pub fn select_file(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.file != i {
            self.save_position_now();
            self.flush(false);
            self.file = i;
            self.load(cx);
            cx.notify();
        }
    }

    /// 論文のPDFを表示する。開いた後に追加されたPDFでもよい。
    pub fn show_file(&mut self, file: &PaperFile, cx: &mut Context<Self>) {
        let i = self.files.iter().position(|f| f.id == file.id);
        let i = i.unwrap_or_else(|| {
            self.files.push(file.clone());
            self.files.len() - 1
        });
        self.select_file(i, cx);
    }

    /// 開いた後に追加されたPDFを、選べるようにする。
    pub fn add_files(&mut self, paper: &Paper, cx: &mut Context<Self>) {
        for f in paper.active_files() {
            if !self.files.iter().any(|x| x.id == f.id) {
                self.files.push(f.clone());
            }
        }
        cx.notify();
    }

    /// 削除したPDFを外す。表示していたら、残っている最初のPDFに切り替える。
    pub fn forget_file(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(i) = self.files.iter().position(|f| f.id == id) else {
            return;
        };
        self.files.remove(i);
        if self.file == i {
            self.save_task = None;
            self.file = 0;
            self.load(cx);
        } else if self.file > i {
            self.file -= 1;
        }
        cx.notify();
    }

    /// `memo` があれば、ページの横に注釈と並べて出す。
    pub fn set_notes_panel(
        &mut self,
        memo: Option<Entity<TextareaState>>,
        width: f32,
        cx: &mut Context<Self>,
    ) {
        if self.memo != memo || self.notes_width != width {
            self.notes_width = width;
            self.show_notes = memo.is_some();
            self.memo = memo;
            cx.notify();
        }
    }

    /// 表示する幅に余裕があるときの、中身の左の余白。
    fn margin(&self) -> f32 {
        ((f32::from(self.scroll.bounds().size.width) - self.content_width()) / 2.0).max(0.0)
    }

    /// 中身の左端から見た、ページの左端。
    fn page_left(&self, page: usize) -> f32 {
        let Some(doc) = &self.doc else { return GAP };
        let (pages, n) = (&doc.info.pages, self.columns());
        let start = page / n * n;
        let row = &pages[start..(start + n).min(pages.len())];
        let before = pages[start..page].iter();
        GAP + (self.widest() - self.row_width(row)) / 2.0 * self.scale()
            + before.map(|p| p.width * self.scale() + GAP).sum::<f32>()
    }

    // ---- 位置の保存 ----

    fn save_position_now(&mut self) {
        self.save_task = None;
        let Some(file) = self.files.get(self.file).filter(|_| self.doc.is_some()) else {
            return;
        };
        let p = self.jump.unwrap_or_else(|| self.position());
        self.saved = Some(p);
        // 見開きの倍率は、1ページずつ表示するときには小さすぎる
        let zoom = if self.spread {
            self.single_zoom
        } else {
            p.zoom
        };
        let (session, paper_id, file_id) = (self.session.clone(), self.paper_id, file.id);
        self.session.spawn(async move {
            let _ = session
                .library
                .save_position(paper_id, file_id, p.page as u32 + 1, p.y, zoom)
                .await;
        });
    }

    /// 読む手が止まったら保存する。スクロールのたびに書くと、同期の負担が大きい。
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, _| this.save_position_now());
        }));
    }

    // ---- 検索 ----

    pub fn set_search(&mut self, query: String, options: SearchOptions, cx: &mut Context<Self>) {
        if self.search.query != query || self.search.options != options {
            self.search.query = query;
            self.search.options = options;
            self.run_search(cx);
        }
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.search;
        s.hits.clear();
        s.current = 0;
        s.error = None;
        s.running = false;
        s.task = None;
        cx.notify();
        if s.query.trim().is_empty() {
            return;
        }
        let pattern = match compile(&s.query, s.options) {
            Ok(p) => p,
            Err(e) => {
                s.error = Some(e);
                return;
            }
        };
        let Some(doc) = self.doc.clone() else { return };
        self.search.running = true;
        let origin = self.position().page;
        self.search.task = Some(cx.spawn(async move |this, cx| {
            let mut jumped = false;
            for page in 0..doc.info.pages.len() {
                let Ok(cached) = this.read_with(cx, |this, _| this.texts.get(&page).cloned())
                else {
                    return;
                };
                let text = match cached {
                    Some(t) => t,
                    None => {
                        let Ok(chars) = doc.text(page).await else {
                            continue;
                        };
                        Arc::new(SearchText::new(&chars))
                    }
                };
                let hits = text.find(&pattern);
                let ok = this.update(cx, |this, cx| {
                    this.texts.insert(page, text);
                    if hits.is_empty() {
                        return;
                    }
                    let first = this.search.hits.len();
                    this.search.hits.extend(hits.into_iter().map(|r| (page, r)));
                    // 今読んでいるページ以降で、最初に見つかった箇所へ移動する
                    if !jumped && page >= origin {
                        jumped = true;
                        this.search.current = first;
                        this.show_current_hit();
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.search.running = false;
                if !jumped && !this.search.hits.is_empty() {
                    this.show_current_hit();
                }
                cx.notify();
            });
        }));
    }

    pub fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.search.hits.len();
        if n > 0 {
            self.search.current = (self.search.current + if forward { 1 } else { n - 1 }) % n;
            self.show_current_hit();
            cx.notify();
        }
    }

    fn show_current_hit(&mut self) {
        let Some((page, rects)) = self.search.hits.get(self.search.current) else {
            return;
        };
        let (page, r) = (*page, rects[0]);
        let s = self.scale();
        let view = self.scroll.bounds().size;
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let content = self.content_width().max(view_w);
        // 注釈の欄に隠れるところは、見えていないものとする
        let shown = view_w - self.panel_width();
        let left = self.margin() + self.page_left(page) + r.x * s;
        let top = self.page_top(page) + r.y * s;

        // すでに見えていれば動かさない
        let mut offset = self.scroll.offset();
        let y = -f32::from(offset.y);
        if top < y + 20.0 || top + r.height * s > y + view_h - 20.0 {
            offset.y = px(-(top - view_h / 3.0).max(0.0));
        }
        let x = -f32::from(offset.x);
        if left < x + 10.0 || left + r.width * s > x + shown - 20.0 {
            let max = (content - view_w).max(0.0);
            offset.x = px(-(left - shown / 2.0).clamp(0.0, max));
        }
        self.scroll.set_offset(offset);
    }

    // ---- 描画 ----

    /// 見えているページと、その少し先のページ。
    fn near_pages(&self) -> Range<usize> {
        let height = f32::from(self.scroll.bounds().size.height).max(600.0);
        let top = -f32::from(self.scroll.offset().y);
        let near = self
            .rows()
            .filter(|r| r.top + r.height > top - height * 0.5 && r.top < top + height * 1.5);
        near.map(|r| r.pages)
            .reduce(|a, b| a.start..b.end)
            .unwrap_or(0..0)
    }

    /// 見えているページの画像を用意し、離れたページの画像を捨てる。
    fn update_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let near = self.near_pages();
        if near.is_empty() {
            return;
        }
        let (first, last) = (near.start, near.end - 1);
        let far: Vec<usize> = self
            .images
            .keys()
            .copied()
            .filter(|i| *i + KEEP_PAGES < first || *i > last + KEEP_PAGES)
            .collect();
        for i in far {
            if let Some((_, image)) = self.images.remove(&i) {
                cx.drop_image(image, Some(window));
            }
        }
        for page in first..=last {
            let width =
                (doc.info.pages[page].width * self.scale() * window.scale_factor()).round() as u32;
            let width = width.clamp(1, 6000);
            let key = ImageKey {
                width,
                revision: self.revision,
                overlay: self.overlay(page),
            };
            if self.images.get(&page).is_some_and(|(k, _)| *k == key) || !self.pending.insert(page)
            {
                continue;
            }
            let (doc, generation) = (doc.clone(), self.generation);
            let need_chars = !self.chars.contains_key(&page);
            cx.spawn(async move |this, cx| {
                let result = doc.render(page, width).await;
                let chars = match need_chars {
                    true => doc.text(page).await.ok(),
                    false => None,
                };
                let _ = this.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    this.pending.remove(&page);
                    if let Some(c) = chars {
                        this.chars.insert(page, Arc::new(c));
                    }
                    let page_width = doc.info.pages[page].width;
                    let image = result.ok().and_then(|mut b| {
                        annotate::paint(&mut b.bgra, b.width, page_width, &key.overlay);
                        image::RgbaImage::from_raw(b.width, b.height, b.bgra)
                    });
                    // GPUIの画像は青・緑・赤の順。pdfiumの出力と同じなので、そのまま渡せる
                    if let Some(image) = image {
                        let image = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
                        if let Some((_, old)) = this.images.insert(page, (key, image)) {
                            cx.drop_image(old, None);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// `near` は、表示している範囲の近くにあるか。
    fn render_page(&self, page: usize, near: bool, cx: &App) -> Div {
        let Some(doc) = &self.doc else { return div() };
        let s = self.scale();
        let size = doc.info.pages[page];
        let mut el = div()
            .absolute()
            .left(px(self.page_left(page)))
            .top(px(self.page_top(page)))
            .w(px(size.width * s))
            .h(px(size.height * s))
            .bg(white())
            .shadow_sm();
        if let Some((_, image)) = self.images.get(&page) {
            el = el.child(img(image.clone()).absolute().size_full());
        } else {
            el = el.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{}", page + 1)),
            );
        }
        if near {
            el = el.children(self.render_translation(page, cx));
        }
        el = el.children(self.render_marks(page, cx));
        el = el.children(self.render_flash(page, cx));
        for (i, (_, rects)) in self
            .search
            .hits
            .iter()
            .enumerate()
            .filter(|(_, (p, _))| *p == page)
        {
            let color = if i == self.search.current {
                rgba(0xff8c0080)
            } else {
                rgba(0xffe60066)
            };
            for r in rects {
                el = el.child(
                    div()
                        .absolute()
                        .left(px(r.x * s - 1.0))
                        .top(px(r.y * s))
                        .w(px(r.width * s + 2.0))
                        .h(px(r.height * s))
                        .rounded_sm()
                        .bg(color),
                );
            }
        }
        el
    }

    /// ページの右に注釈を並べ、該当する行の高さから細い線でつなぐ。本文に重ならないように、
    /// 線はページ（見開きなら右のページ）の右端から始める。近い注釈どうしは、重ならないように下へずらす。
    fn render_notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(doc) = &self.doc else { return vec![] };
        let s = self.scale();
        let mut notes: Vec<_> = self
            .current_notes()
            .filter(|a| self.is_listed(a))
            .filter_map(|a| {
                let page = (a.page.max(1) - 1) as usize;
                let size = doc.info.pages.get(page)?;
                let y = self.page_top(page) + anchor(size, &a.kind)? * s;
                let right = self.page_left(page) + size.width * s;
                let n = self.columns();
                let end = ((page / n + 1) * n).min(doc.info.pages.len()) - 1;
                let edge = self.page_left(end) + doc.info.pages[end].width * s;
                Some((y, right, edge, a))
            })
            .collect();
        notes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let panel_left = self.panel_left();
        let left = panel_left + ui::DETAIL_PADDING;
        let (mut leaders, mut out) = (vec![], vec![]);
        let mut floor = 0.0_f32;
        if let Some(memo) = &self.memo {
            let content = div()
                .occlude()
                .child(ui::field_title(tr!("paper.memo")).pt_0())
                .child(ime::field(memo, Textarea::new(memo)));
            out.push(self.beside_page(MEMO.into(), left, GAP, content, cx));
            floor = GAP + self.note_heights.get(MEMO).copied().unwrap_or(80.0) + 14.0;
        }
        let height = |a: &Annotation| self.note_heights.get(&a.id).copied().unwrap_or(44.0);
        let mut tops = vec![];
        let start = floor;
        for (y, .., a) in &notes {
            let top = (y - 11.0).max(floor);
            tops.push(top);
            floor = top + height(a) + 14.0;
        }
        let active = self.ann.active();
        let picked = notes.iter().position(|n| Some(n.3.id.as_str()) == active);
        // 押した注釈が、並べきれずに画面の下へ外れていたら、印の横に来るように前の注釈を上へずらす
        let end = f32::from(self.scroll.bounds().size.height - self.scroll.offset().y);
        let hidden = |i: usize| tops[i] > notes[i].0 && tops[i] + height(notes[i].3) > end;
        if let Some(i) = picked.filter(|i| hidden(*i) && notes[*i].0 < end) {
            let mut moved = tops.clone();
            moved[i] = (notes[i].0 - 11.0).max(start);
            for j in (0..i).rev() {
                moved[j] = moved[j].min(moved[j + 1] - height(notes[j].3) - 14.0);
            }
            for j in i + 1..notes.len() {
                let after = moved[j - 1] + height(notes[j - 1].3) + 14.0;
                moved[j] = (notes[j].0 - 11.0).max(after);
            }
            tops = moved;
        }
        for (i, (y, right, edge, a)) in notes.into_iter().enumerate() {
            let top = tops[i];
            let on = picked == Some(i);
            // 上へずらしたものが、論文全体へのコメントに重なるなら出さない
            let text_y = (top >= start).then_some(top + 11.0);
            // ページの端が欄に隠れているときは、欄の端から出す
            let (right, edge) = (right.min(panel_left - 5.0), edge.min(panel_left - GAP));
            leaders.push((y, right, edge, text_y, theme::parse(&a.color), on));
            if text_y.is_none() {
                continue;
            }
            let note = self.render_note(a, cx);
            out.push(self.beside_page(a.id.clone(), left, top, note, cx));
        }
        let accent = cx.theme().drag_border;
        let lines = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                let gray = theme::color(theme::LEADER);
                for (y, right, edge, text_y, color, on) in leaders {
                    let tab = Bounds::new(at(right, y - 7.0), size(px(5.), px(14.)));
                    window.paint_quad(fill(tab, color));
                    let Some(text_y) = text_y else { continue };
                    let mut line = PathBuilder::stroke(px(if on { 2. } else { 1. }));
                    line.move_to(at(edge + 5.0, y));
                    line.line_to(at(edge + 14.0, y));
                    line.line_to(at(left - 18.0, text_y));
                    line.line_to(at(left - 6.0, text_y));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, if on { accent } else { gray });
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let height = px(self.content_height()).max(self.scroll.bounds().size.height);
        let view = cx.entity();
        let panel = div()
            .absolute()
            .top_0()
            .left(px(panel_left))
            .w(px(self.notes_width))
            .h(height)
            .bg(cx.theme().group_box)
            .on_prepaint(move |_, window, cx| {
                // 表示する広さが変わった直後は、前の広さで置いているので、描き直す
                if (view.read(cx).panel_left() - panel_left).abs() > 0.5 {
                    window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            });
        out.insert(0, panel.into_any_element());
        out.insert(1, lines.into_any_element());
        out
    }

    /// ページの右に置くもの。次のものを重ならないように並べるため、高さを覚えておく。
    fn beside_page(
        &self,
        id: String,
        left: f32,
        top: f32,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(self.notes_width - ui::DETAIL_PADDING * 2.0))
            .child(content)
            .on_prepaint(move |bounds, window, cx| {
                let h = f32::from(bounds.size.height);
                let known = view.read(cx).note_heights.get(&id).copied();
                if known.is_none_or(|k| (k - h).abs() > 0.5) {
                    // 描画の途中では変更できないので、次の描画で反映する
                    window.on_next_frame(move |_, cx| {
                        view.update(cx, |v, cx| {
                            v.note_heights.insert(id, h);
                            cx.notify();
                        });
                    });
                }
            })
            .into_any_element()
    }

    fn render_outline(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let doc = self.doc.as_ref().filter(|_| self.show_outline)?;
        let muted = cx.theme().muted_foreground;
        let tab = |id: &'static str, label, contents, cx: &mut Context<Self>| {
            ui::switch(id, label, self.contents == contents, cx)
                .flex_none()
                .on_click(cx.listener(move |this, _, _, cx| this.show_contents(contents, cx)))
        };
        let tabs = div()
            .flex()
            .flex_none()
            .px_1()
            .when(!doc.info.outline.is_empty(), |d| {
                let name = tr!("reader.outline");
                d.child(tab("contents-outline", name, Contents::Outline, cx))
            })
            .child(tab(
                "contents-references",
                tr!("reader.references"),
                Contents::References,
                cx,
            ));
        let list: Vec<AnyElement> = match (self.contents, &self.references) {
            (Contents::Outline, _) => {
                let items = doc.info.outline.iter().enumerate();
                let row =
                    |(i, item): (usize, &OutlineItem)| {
                        let target = item.clone();
                        ui::choice_row(i, false, cx)
                            .pl(px(8.0 + 14.0 * item.depth.min(6) as f32))
                            .pr_2()
                            .child(div().truncate().child(item.title.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.go_to_heading(target.clone(), cx)
                            }))
                            .into_any_element()
                    };
                items.map(row).collect()
            }
            (Contents::References, Some(found)) if !found.is_empty() => {
                let row = |(i, r): (usize, &Reference)| {
                    let open = self.render_cited(i, &r.text, cx);
                    ui::choice_row(("reference", i), open.is_some(), cx)
                        .relative()
                        .font_weight(FontWeight::NORMAL)
                        .h_auto()
                        .items_start()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .when(!r.label.is_empty(), |d| {
                            let number = div().w(px(30.)).flex_none().text_color(muted);
                            d.child(number.child(r.label.clone()))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .line_clamp(3)
                                .text_ellipsis()
                                .child(r.text.clone()),
                        )
                        .children(open)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_cited(i, cx)))
                        .into_any_element()
                };
                found.iter().enumerate().map(row).collect()
            }
            (Contents::References, found) => {
                let text = match found {
                    Some(_) => tr!("reader.no_references"),
                    None => tr!("reader.loading"),
                };
                vec![div().p_2().text_color(muted).child(text).into_any_element()]
            }
        };
        let scroll = &self.contents_scroll[self.contents as usize];
        Some(
            div()
                .flex_none()
                .w(px(280.))
                .h_full()
                .flex()
                .flex_col()
                .border_r_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .child(tabs)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id(("outline-panel", self.contents as usize))
                                .size_full()
                                .px_2()
                                .pb_2()
                                .overflow_y_scroll()
                                .track_scroll(scroll)
                                .children(list),
                        )
                        .scrollbar(scroll, ScrollbarAxis::Vertical),
                ),
        )
    }
}

/// 注釈の線をつなぐ高さ（表示用の座標、pt）。
fn anchor(size: &PageSize, kind: &AnnotationKind) -> Option<f32> {
    Some(match kind {
        AnnotationKind::Highlight { quads, .. } => {
            let r = size.rect_to_view(quads.first()?);
            r.y + r.height / 2.0
        }
        AnnotationKind::Area { rect } => size.rect_to_view(rect).y,
        AnnotationKind::Pin { x, y } => size.point_to_view(*x, *y).1,
    })
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (self.fit_on_open || self.fit_spread) && self.doc.is_some() {
            // 表示する広さは、1回描画してからでないと分からない
            if self.scroll.bounds().size.width > px(0.) {
                let p = self.jump.unwrap_or_else(|| self.position());
                let fitted = self.fitting_zoom().clamp(0.25, 1.6);
                if std::mem::take(&mut self.fit_on_open) {
                    let spread = std::mem::take(&mut self.spread);
                    self.single_zoom = self.fitting_zoom().clamp(0.25, 1.6);
                    self.spread = spread;
                }
                self.fit_spread = false;
                self.zoom = fitted;
                self.jump = Some(Position { zoom: fitted, ..p });
            } else {
                let view = cx.entity();
                window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
            }
        }
        if let Some(p) = self.jump.take_if(|_| self.doc.is_some()) {
            self.go_to(p);
        } else if self.doc.is_some() && self.saved != Some(self.position()) {
            self.saved = Some(self.position());
            self.schedule_save(cx);
        }
        self.update_images(window, cx);

        let muted = cx.theme().muted_foreground;
        let body = match (&self.doc, &self.error) {
            (_, Some(e)) => div()
                .m_auto()
                .text_color(muted)
                .child(e.clone())
                .into_any_element(),
            (None, None) => div()
                .m_auto()
                .text_color(muted)
                .child(tr!("reader.loading"))
                .into_any_element(),
            (Some(doc), None) => {
                let notes = if self.show_notes {
                    self.render_notes(cx)
                } else {
                    vec![]
                };
                let near = self.near_pages();
                let pages = 0..doc.info.pages.len();
                let pages = pages.map(|i| self.render_page(i, near.contains(&i), cx));
                div()
                    .id("pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .cursor(self.cursor())
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_move(cx.listener(|this, e, _, cx| this.mouse_move(e, cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseUpEvent, window, cx| {
                            this.mouse_up(Some(e.position), cx);
                            this.place(e.position, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_center()
                            .min_w_full()
                            .w(px(self.content_width()))
                            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                                if e.modifiers.secondary(cx) {
                                    let d = f32::from(e.delta.pixel_delta(window.line_height()).y);
                                    this.set_zoom(this.zoom * (d / 200.0).exp(), cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .w(px(self.content_width()))
                                    .h(px(self.content_height()))
                                    .children(pages)
                                    .children(notes)
                                    .children(self.render_paragraph_menu(cx))
                                    .children(self.render_menu(cx)),
                            ),
                    )
                    .into_any_element()
            }
        };
        div()
            .key_context("PdfView")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| this.clear_selection(cx)))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(self.render_outline(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .bg(cx.theme().muted)
                            .child(body)
                            .scrollbar(&self.scroll, ScrollbarAxis::Both),
                    ),
            )
    }
}
