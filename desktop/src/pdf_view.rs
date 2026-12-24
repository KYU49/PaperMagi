//! 1つの論文のPDF表示。連続スクロールで、見えているページの前後だけを描画する。

use crate::{session::Session, ui::icon_button};
use gpui::{prelude::*, *};
use gpui_component::{ActiveTheme, scroll::ScrollableElement as _};
use papermagi_core::model::{FileRole, Paper, PaperFile};
use papermagi_pdf::{
    OpenDocument, ViewRect,
    search::{SearchOptions, SearchText, compile},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

const GAP: f32 = 12.0;
/// 倍率1.0で、1ptを何論理ピクセルにするか。
const PX_PER_PT: f32 = 96.0 / 72.0;
/// 見えているページの前後に残しておく、描画済みのページ数。
const KEEP_PAGES: usize = 4;

/// 読んでいる位置。`y` はページ上端からの距離（pt）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Position {
    page: usize,
    y: f32,
    zoom: f32,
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

pub struct PdfView {
    session: Arc<Session>,
    pub paper_id: Uuid,
    files: Vec<PaperFile>,
    file: usize,
    doc: Option<Arc<OpenDocument>>,
    error: Option<SharedString>,
    zoom: f32,
    scroll: ScrollHandle,
    /// 描画済みのページと、そのときの幅（画素）。
    images: HashMap<usize, (u32, Arc<RenderImage>)>,
    pending: HashSet<usize>,
    texts: HashMap<usize, Arc<SearchText>>,
    /// 次に描画するときに移動する位置。
    jump: Option<Position>,
    saved: Option<Position>,
    save_task: Option<Task<()>>,
    show_outline: bool,
    pub search: Search,
    /// 開き直すたびに増やし、古い読み込みの結果を捨てるのに使う。
    generation: usize,
}

impl PdfView {
    pub fn new(session: Arc<Session>, paper: &Paper, cx: &mut Context<Self>) -> Self {
        let mut files: Vec<PaperFile> = paper.active_files().cloned().collect();
        files.sort_by_key(|f| f.role != FileRole::Main);
        let mut this = Self {
            session,
            paper_id: paper.id,
            files,
            file: 0,
            doc: None,
            error: None,
            zoom: 1.0,
            scroll: ScrollHandle::new(),
            images: HashMap::new(),
            pending: HashSet::new(),
            texts: HashMap::new(),
            jump: None,
            saved: None,
            save_task: None,
            show_outline: false,
            search: Search::default(),
            generation: 0,
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.release_images(cx);
        self.generation += 1;
        self.doc = None;
        self.error = None;
        self.texts.clear();
        self.saved = None;
        self.search.hits.clear();
        let Some(file) = self.files.get(self.file).cloned() else {
            self.error = Some("この論文にはPDFがありません".into());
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
                .ok_or("pdfiumが見つからないため、PDFを表示できません")?;
            let doc = engine.open(data).await.map_err(|e| e.to_string())?;
            let state = session
                .library
                .repository()
                .reading_state(paper_id)
                .await
                .ok()
                .flatten();
            let position =
                state.and_then(|s| s.positions.into_iter().find(|p| p.file_id == file.id));
            Ok::<_, String>((doc, position))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((doc, position)) => {
                        let last = doc.info.pages.len() - 1;
                        let p = position.map_or(
                            Position {
                                page: 0,
                                y: 0.0,
                                zoom: 1.0,
                            },
                            |p| Position {
                                page: (p.page.max(1) as usize - 1).min(last),
                                y: p.y,
                                zoom: p.zoom.clamp(0.25, 5.0),
                            },
                        );
                        this.zoom = p.zoom;
                        this.saved = Some(p);
                        this.jump = Some(p);
                        this.doc = Some(doc);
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

    fn release_images(&mut self, cx: &mut Context<Self>) {
        for (_, (_, image)) in self.images.drain() {
            cx.drop_image(image, None);
        }
        self.pending.clear();
    }

    /// タブを閉じるときに呼ぶ。
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.save_position_now();
        self.release_images(cx);
        self.generation += 1;
        self.doc = None;
    }

    // ---- 配置 ----

    fn scale(&self) -> f32 {
        self.zoom * PX_PER_PT
    }

    /// 各ページの上端（論理ピクセル）。
    fn page_top(&self, page: usize) -> f32 {
        let Some(doc) = &self.doc else { return 0.0 };
        GAP + doc.info.pages[..page]
            .iter()
            .map(|p| p.height * self.scale() + GAP)
            .sum::<f32>()
    }

    fn position(&self) -> Position {
        let top = -f32::from(self.scroll.offset().y);
        let mut page = 0;
        let mut start = GAP;
        if let Some(doc) = &self.doc {
            for (i, p) in doc.info.pages.iter().enumerate() {
                let end = start + p.height * self.scale() + GAP;
                page = i;
                if top < end || i + 1 == doc.info.pages.len() {
                    break;
                }
                start = end;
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

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let p = Position {
            zoom: zoom.clamp(0.25, 5.0),
            ..self.position()
        };
        self.zoom = p.zoom;
        self.jump = Some(p);
        cx.notify();
    }

    fn fit_width(&mut self, cx: &mut Context<Self>) {
        if let Some(doc) = &self.doc {
            let widest = doc.info.pages.iter().map(|p| p.width).fold(1.0, f32::max);
            let available = f32::from(self.scroll.bounds().size.width) - 2.0 * GAP - 8.0;
            self.set_zoom(available / (widest * PX_PER_PT), cx);
        }
    }

    // ---- 位置の保存 ----

    fn save_position_now(&mut self) {
        self.save_task = None;
        let Some(file) = self.files.get(self.file).filter(|_| self.doc.is_some()) else {
            return;
        };
        let p = self.jump.unwrap_or_else(|| self.position());
        self.saved = Some(p);
        let (session, paper_id, file_id) = (self.session.clone(), self.paper_id, file.id);
        self.session.spawn(async move {
            let _ = session
                .library
                .save_position(paper_id, file_id, p.page as u32 + 1, p.y, p.zoom)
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
        let Some(doc) = &self.doc else { return };
        let s = self.scale();
        let view = self.scroll.bounds().size;
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let widest = doc.info.pages.iter().map(|p| p.width).fold(1.0, f32::max) * s;
        let content = (widest + 2.0 * GAP).max(view_w);
        let left = (content - doc.info.pages[page].width * s) / 2.0 + r.x * s;
        let top = self.page_top(page) + r.y * s;

        // すでに見えていれば動かさない
        let mut offset = self.scroll.offset();
        let y = -f32::from(offset.y);
        if top < y + 20.0 || top + r.height * s > y + view_h - 20.0 {
            offset.y = px(-(top - view_h / 3.0).max(0.0));
        }
        let x = -f32::from(offset.x);
        if left < x + 10.0 || left + r.width * s > x + view_w - 20.0 {
            let max = (content - view_w).max(0.0);
            offset.x = px(-(left - view_w / 2.0).clamp(0.0, max));
        }
        self.scroll.set_offset(offset);
    }

    // ---- 描画 ----

    /// 見えているページの画像を用意し、離れたページの画像を捨てる。
    fn update_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let height = f32::from(self.scroll.bounds().size.height).max(600.0);
        let top = -f32::from(self.scroll.offset().y);
        let (mut first, mut last) = (usize::MAX, 0);
        let mut y = GAP;
        for (i, p) in doc.info.pages.iter().enumerate() {
            let end = y + p.height * self.scale();
            // 少し先のページまで用意しておく
            if end > top - height * 0.5 && y < top + height * 1.5 {
                first = first.min(i);
                last = i;
            }
            y = end + GAP;
        }
        if first == usize::MAX {
            return;
        }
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
            if self.images.get(&page).is_some_and(|(w, _)| *w == width)
                || !self.pending.insert(page)
            {
                continue;
            }
            let (doc, generation) = (doc.clone(), self.generation);
            cx.spawn(async move |this, cx| {
                let result = doc.render(page, width).await;
                let _ = this.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    this.pending.remove(&page);
                    let image = result
                        .ok()
                        .and_then(|b| image::RgbaImage::from_raw(b.width, b.height, b.bgra));
                    // GPUIの画像は青・緑・赤の順。pdfiumの出力と同じなので、そのまま渡せる
                    if let Some(image) = image {
                        let image = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
                        if let Some((_, old)) = this.images.insert(page, (width, image)) {
                            cx.drop_image(old, None);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn render_page(&self, page: usize, cx: &App) -> Div {
        let Some(doc) = &self.doc else { return div() };
        let s = self.scale();
        let size = doc.info.pages[page];
        let mut el = div()
            .relative()
            .flex_none()
            .w(px(size.width * s))
            .h(px(size.height * s))
            .bg(white())
            .shadow_md();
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

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (page, count) = self
            .doc
            .as_ref()
            .map_or((0, 0), |d| (self.position().page + 1, d.info.pages.len()));
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h_9()
            .px_2()
            .border_b_1()
            .border_color(theme.border)
            .text_sm();
        let has_outline = self
            .doc
            .as_ref()
            .is_some_and(|d| !d.info.outline.is_empty());
        if has_outline {
            let active = self.show_outline.then_some(theme.primary);
            bar = bar.child(
                icon_button("outline", "list-tree", active, "目次", cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.show_outline = !this.show_outline;
                        cx.notify();
                    },
                )),
            );
        }
        if self.files.len() > 1 {
            let mut supporting = 0;
            for (i, f) in self.files.iter().enumerate() {
                let label = if f.role == FileRole::Main {
                    "本文".to_owned()
                } else {
                    supporting += 1;
                    format!("補足{supporting}")
                };
                let selected = i == self.file;
                bar = bar.child(
                    div()
                        .id(("file", i))
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(theme.secondary_active))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.file != i {
                                this.save_position_now();
                                this.file = i;
                                this.load(cx);
                                cx.notify();
                            }
                        })),
                );
            }
        }
        bar.child(div().flex_1())
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .mr_2()
                    .child(format!("{page} / {count}")),
            )
            .child(
                icon_button("zoom-out", "zoom-out", None, "縮小", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.set_zoom(this.zoom / 1.2, cx))),
            )
            .child(
                div()
                    .w_12()
                    .text_center()
                    .child(format!("{:.0}%", self.zoom * 100.0)),
            )
            .child(
                icon_button("zoom-in", "zoom-in", None, "拡大", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.set_zoom(this.zoom * 1.2, cx))),
            )
            .child(
                icon_button("fit", "move-horizontal", None, "幅に合わせる", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.fit_width(cx))),
            )
    }

    fn render_outline(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let doc = self.doc.as_ref().filter(|_| self.show_outline)?;
        let hover = cx.theme().list_hover;
        Some(
            div()
                .id("outline-panel")
                .flex_none()
                .w_56()
                .h_full()
                .border_r_1()
                .border_color(cx.theme().border)
                .overflow_y_scroll()
                .text_sm()
                .children(doc.info.outline.iter().enumerate().map(|(i, item)| {
                    let page = item.page;
                    div()
                        .id(i)
                        .pl(px(8.0 + 14.0 * item.depth.min(6) as f32))
                        .pr_2()
                        .py_1()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(item.title.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(page) = page {
                                this.go_to(Position {
                                    page,
                                    y: 0.0,
                                    zoom: this.zoom,
                                });
                                cx.notify();
                            }
                        }))
                })),
        )
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                .child("読み込み中…")
                .into_any_element(),
            (Some(doc), None) => {
                let widest =
                    doc.info.pages.iter().map(|p| p.width).fold(1.0, f32::max) * self.scale();
                div()
                    .id("pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .min_w_full()
                            .w(px(widest + 2.0 * GAP))
                            .gap(px(GAP))
                            .py(px(GAP))
                            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                                if e.modifiers.secondary(cx) {
                                    let d = f32::from(e.delta.pixel_delta(window.line_height()).y);
                                    this.set_zoom(this.zoom * (d / 200.0).exp(), cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .children((0..doc.info.pages.len()).map(|i| self.render_page(i, cx))),
                    )
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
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
                            .vertical_scrollbar(&self.scroll),
                    ),
            )
    }
}
