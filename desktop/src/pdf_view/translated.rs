//! 訳文を、原文の段落の位置に重ねて表示する。段落ごとに原文と切り替えられる。

use super::*;
use papermagi_core::translate::{Paragraph, Translation};
use std::cell::RefCell;

/// 訳文の行の高さ（文字の大きさに対する比）。訳文が短ければ、空きを埋めるように広げる。
const LINE_HEIGHT: (f32, f32) = (1.4, 1.75);
/// 原文の文字が端からはみ出して見えないように、広げて隠す幅（pt）。
const MARGIN: f32 = 1.0;

pub(super) struct Translated {
    /// 訳したPDF。
    file: Uuid,
    paragraphs: Vec<Paragraph>,
    /// これより大きい文字は見出しとみなす（pt）。
    heading: f32,
    on: bool,
    /// 全体の表示と逆にしている段落。
    flipped: HashSet<usize>,
    /// マウスを乗せている、段落と部分。
    hover: Option<(usize, usize)>,
    /// 段落の部分ごとの、枠に収まる文字の大きさと行の高さ（pt）。
    sizes: RefCell<HashMap<(usize, usize), (f32, f32)>>,
}

impl Translated {
    fn new(file: Uuid, paragraphs: Vec<Paragraph>, on: bool) -> Self {
        let mut sizes: Vec<(f32, usize)> = paragraphs
            .iter()
            .map(|p| (p.size, p.source.len()))
            .collect();
        sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
        // 文字数で数えた真ん中の大きさを、本文とみなす
        let half = sizes.iter().map(|s| s.1).sum::<usize>() / 2;
        let mut seen = 0;
        let body = sizes.iter().find(|s| {
            seen += s.1;
            seen >= half
        });
        Self {
            file,
            paragraphs,
            heading: body.map_or(10.0, |s| s.0) * 1.15,
            on,
            flipped: HashSet::new(),
            hover: None,
            sizes: RefCell::default(),
        }
    }

    /// 訳文を表示しているか。
    fn shows(&self, i: usize) -> bool {
        self.on != self.flipped.contains(&i) && !self.paragraphs[i].text.is_empty()
    }
}

/// `text` を幅 `width` で折り返して、高さ `height` に収まる文字の大きさと行の高さ。
fn fit(text: &str, width: f32, height: f32, max: f32, font: &Font, cx: &App) -> (f32, f32) {
    let lines = |size: f32| -> usize {
        let mut wrapper = cx.text_system().line_wrapper(font.clone(), px(size));
        let fragments = [LineFragment::text(text)];
        // 拡大したときに計算より広くなることがあるので、少し余裕を持たせる
        let width = px(width * 0.985);
        let breaks = wrapper.wrap_line(&fragments, width, IndentAdjustment::default());
        breaks.count() + 1
    };
    let min = (max * 0.6).max(5.0);
    let (mut size, mut count) = (max, lines(max));
    while size > min && count as f32 * size * LINE_HEIGHT.0 > height + 2.0 * MARGIN {
        size -= 0.25;
        count = lines(size);
    }
    let line = height / count as f32;
    (size, line.clamp(size * LINE_HEIGHT.0, size * LINE_HEIGHT.1))
}

impl PdfView {
    /// 保存してある訳文を読み込む。
    pub fn load_translation(&mut self, on: bool, cx: &mut Context<Self>) {
        let (session, paper) = (self.session.clone(), self.paper_id);
        let task = self.session.spawn(async move {
            // 読めないときは、訳文がないのと同じ表示にする。翻訳を始めるときに、もう一度確かめる
            let found = Translation::load(session.library.repository(), paper).await;
            found.ok().flatten()
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(t)) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.set_translation(t.file_id, t.paragraphs, on, cx);
                });
            }
        })
        .detach();
    }

    pub fn set_translation(
        &mut self,
        file: Uuid,
        paragraphs: Vec<Paragraph>,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.translated = Some(Translated::new(file, paragraphs, on));
        cx.notify();
    }

    /// 翻訳の途中で、訳せた段落を反映する。
    pub fn put_translation(&mut self, i: usize, text: &str, cx: &mut Context<Self>) {
        let list = self.translated.as_mut().map(|t| &mut t.paragraphs);
        if let Some(p) = list.and_then(|l| l.get_mut(i)) {
            p.text = text.to_owned();
            cx.notify();
        }
    }

    /// 翻訳をやめたときに、途中の訳文を消す。
    pub fn drop_translation(&mut self, cx: &mut Context<Self>) {
        self.translated = None;
        cx.notify();
    }

    /// 表示しているPDFの訳文。
    fn translation(&self) -> Option<&Translated> {
        let file = self.files.get(self.file)?.id;
        self.translated.as_ref().filter(|t| t.file == file)
    }

    /// 訳文を表示しているか。訳文がなければ `None`。
    pub fn shows_translation(&self) -> Option<bool> {
        self.translation().map(|t| t.on)
    }

    /// 翻訳できるPDF（本文）を表示しているか。
    pub fn is_main(&self) -> bool {
        let file = self.files.get(self.file);
        file.is_some_and(|f| f.role == FileRole::Main)
    }

    /// 全体を、訳文か原文に切り替える。
    pub fn toggle_translation(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = &mut self.translated {
            t.on ^= true;
            t.flipped.clear();
        }
        self.clear_selection(cx);
    }

    /// 位置にある、訳文のある段落とその部分。
    fn paragraph_at(&self, page: usize, x: f32, y: f32) -> Option<(usize, usize)> {
        let size = self.doc.as_ref()?.info.pages.get(page)?;
        let t = self.translation()?;
        let list = t.paragraphs.iter().enumerate();
        list.filter(|(_, p)| !p.text.is_empty()).find_map(|(i, p)| {
            let part = p.parts.iter().position(|part| {
                let r = size.rect_to_view(&part.rect);
                part.page as usize == page + 1
                    && (r.x..=r.x + r.width).contains(&x)
                    && (r.y..=r.y + r.height).contains(&y)
            });
            Some((i, part?))
        })
    }

    /// 位置に訳文を重ねているか。下に隠れている文字は選べないようにする。
    pub(super) fn covered(&self, page: usize, x: f32, y: f32) -> bool {
        let shows = |(i, _)| self.translation().is_some_and(|t| t.shows(i));
        self.paragraph_at(page, x, y).is_some_and(shows)
    }

    pub(super) fn hover_paragraph(
        &mut self,
        at: Option<(usize, f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let hover = at.and_then(|(page, x, y)| self.paragraph_at(page, x, y));
        if let Some(t) = self.translated.as_mut().filter(|t| t.hover != hover) {
            t.hover = hover;
            cx.notify();
        }
    }

    /// ページに重ねる訳文。
    pub(super) fn render_translation(&self, page: usize, cx: &App) -> Vec<AnyElement> {
        let (Some(doc), Some(t)) = (&self.doc, self.translation()) else {
            return vec![];
        };
        let (size, s) = (doc.info.pages[page], self.scale());
        let mut out = vec![];
        for (i, p) in t.paragraphs.iter().enumerate() {
            if !t.shows(i) || p.parts.iter().all(|x| x.page as usize != page + 1) {
                continue;
            }
            let mut font = gpui::font(theme::japanese());
            if p.size > t.heading {
                font.weight = FontWeight::BOLD;
            }
            for (n, (part, text)) in p.split().into_iter().enumerate() {
                if part.page as usize != page + 1 {
                    continue;
                }
                let r = size.rect_to_view(&part.rect);
                // 1行の見出しは、右に空きがあるので折り返さない
                let single = p.parts.len() == 1 && r.height < 1.7 * p.size;
                let mut sizes = t.sizes.borrow_mut();
                let (points, line) = *sizes.entry((i, n)).or_insert_with(|| {
                    if single {
                        let size = p.size.min(r.height * 0.95);
                        (size, size * LINE_HEIGHT.0)
                    } else {
                        fit(text, r.width, r.height, p.size, &font, cx)
                    }
                });
                out.push(
                    div()
                        .absolute()
                        .left(px((r.x - MARGIN) * s))
                        .top(px((r.y - MARGIN) * s))
                        .min_w(px((r.width + 2.0 * MARGIN) * s))
                        .min_h(px((r.height + 2.0 * MARGIN) * s))
                        .when(!single, |d| d.w(px((r.width + 2.0 * MARGIN) * s)))
                        .when(single, |d| d.whitespace_nowrap())
                        .px(px(MARGIN * s))
                        .bg(white())
                        .text_color(theme::color(theme::INK))
                        .font(font.clone())
                        .text_size(px(points * s))
                        .line_height(px(line * s))
                        .child(text.to_owned())
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// マウスを乗せている段落の右上に出すボタン。
    pub(super) fn render_paragraph_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        /// ボタンの高さと、上下の余白。
        const HEIGHT: f32 = 30.0;
        let t = self.translation()?;
        let (i, n) = t.hover.filter(|_| self.reading())?;
        let paragraph = &t.paragraphs[i];
        let part = &paragraph.parts[n];
        let page = part.page as usize - 1;
        let size = self.doc.as_ref()?.info.pages.get(page)?;
        let (r, s) = (size.rect_to_view(&part.rect), self.scale());
        let shown = t.shows(i);
        let text = if shown {
            &paragraph.text
        } else {
            &paragraph.source
        };
        let text = text.clone();
        let tip = if shown {
            tr!("translate.original")
        } else {
            tr!("translate.show")
        };
        let foreground = Some(cx.theme().foreground);
        let menu = ui::popup(cx)
            .absolute()
            .left(px(self.page_left(page) + (r.x + r.width) * s - 58.0))
            // 段落から離すと、ボタンに移る途中で別の段落に乗ったことになる
            .top(px(self.page_top(page) + r.y * s - HEIGHT + 1.0))
            .h(px(HEIGHT))
            .p(px(1.))
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                ui::icon_button("flip", "languages", foreground, tip, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(t) = &mut this.translated
                            && !t.flipped.remove(&i)
                        {
                            t.flipped.insert(i);
                        }
                        this.clear_selection(cx);
                    },
                )),
            )
            .child(
                ui::icon_button("copy-paragraph", "copy", foreground, tr!("note.copy"), cx)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }),
            );
        Some(menu.into_any_element())
    }
}
