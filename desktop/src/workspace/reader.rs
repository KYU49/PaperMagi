//! 論文を開いているときの画面。操作の帯、PDF、右側の注釈か書誌情報かAI。

use super::*;
use crate::pdf_view::Tool;
use gpui_component::{Sizable, input::Input};
use papermagi_core::model::FileRole;

/// マウスのツール。アイコン、名前の順。
pub(super) fn tools() -> [(&'static str, SharedString, Tool); 4] {
    [
        ("hand", tr!("reader.tool_hand"), Tool::Hand),
        ("mouse-pointer-2", tr!("reader.tool_text"), Tool::Text),
        ("square-dashed", tr!("reader.tool_area"), Tool::Area),
        ("message-square", tr!("reader.tool_note"), Tool::Pin),
    ]
}

impl Workspace {
    pub(super) fn show_side(&mut self, side: ReaderSide, cx: &mut Context<Self>) {
        self.reader_side = side;
        self.load_chat(cx);
        cx.notify();
    }

    pub(super) fn render_reader(
        &self,
        view: &Entity<PdfView>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // 注釈は、PDFの位置に合わせて並べるので、PDFの方で描く
        let notes = self.reader_side == ReaderSide::Notes;
        let memo = notes.then(|| self.memo.input.clone());
        view.update(cx, |v, cx| v.set_notes_panel(memo, cx));
        let side = match self.reader_side {
            ReaderSide::Notes => None,
            ReaderSide::Info => Some(self.render_detail(cx).into_any_element()),
            ReaderSide::Ai => Some(self.render_chat(cx).into_any_element()),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_reader_toolbar(view, cx))
            .children(self.render_pdf_search_bar(view, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().flex_1().min_w_0().h_full().child(view.clone()))
                    .children(side.map(|side| {
                        div()
                            .w(px(ui::DETAIL_WIDTH))
                            .flex_none()
                            .h_full()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(side)
                    })),
            )
    }

    fn render_reader_toolbar(
        &self,
        view: &Entity<PdfView>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let v = view.read(cx);
        let muted = cx.theme().muted_foreground;
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::TOOLBAR_HEIGHT))
            .px_3()
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(cx.theme().border);
        for (icon, tip, tool) in tools() {
            let entity = view.clone();
            bar = bar.child(
                ui::toggle_button(icon, icon, v.tool() == tool, tip, cx)
                    .on_click(move |_, _, cx| entity.update(cx, |v, cx| v.set_tool(tool, cx))),
            );
        }
        bar = bar.child(div().w_2());
        if v.has_outline() {
            let entity = view.clone();
            bar = bar.child(
                ui::switch("outline", tr!("reader.outline"), v.show_outline, cx)
                    .on_click(move |_, _, cx| entity.update(cx, |v, cx| v.toggle_outline(cx))),
            );
        }
        if v.files.len() > 1 {
            let mut supporting = 0;
            for (i, f) in v.files.iter().enumerate() {
                let label = if f.role == FileRole::Main {
                    tr!("paper.main")
                } else {
                    supporting += 1;
                    format!("{}{supporting}", tr!("paper.supporting")).into()
                };
                let entity = view.clone();
                bar = bar.child(ui::switch(("file", i), label, i == v.file, cx).on_click(
                    move |_, _, cx| {
                        entity.update(cx, |v, cx| v.select_file(i, cx));
                    },
                ));
            }
        }
        let zoom = |id: &'static str, name, tip, f: fn(&mut PdfView, &mut Context<PdfView>)| {
            let entity = view.clone();
            icon_button(id, name, None, tip, cx).on_click(move |_, _, cx| entity.update(cx, f))
        };
        let (page, count) = v.page();
        bar = bar
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .mr_2()
                    .child(format!("{page} / {count}")),
            )
            .child(zoom(
                "zoom-out",
                "minus",
                tr!("reader.zoom_out"),
                |v, cx| v.set_zoom(v.zoom / 1.2, cx),
            ))
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .text_center()
                    .text_color(muted)
                    .child(format!("{:.0}%", v.zoom * 100.0)),
            )
            .child(zoom("zoom-in", "plus", tr!("reader.zoom_in"), |v, cx| {
                v.set_zoom(v.zoom * 1.2, cx)
            }))
            .child(zoom(
                "fit",
                "move-horizontal",
                tr!("reader.fit"),
                |v, cx| v.fit_width(cx),
            ))
            .child(
                ui::toggle_button(
                    "spread",
                    "book-open",
                    self.config.spread,
                    tr!("reader.spread"),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_spread(cx))),
            )
            .child(self.render_translate_button(view, cx));
        bar.child(div().w(px(190.)).mx_3().child(ime::field(
            &self.pdf_search,
            Input::new(&self.pdf_search).small().cleanable(true),
        )))
        .children(
            [
                ("notes", tr!("reader.notes"), ReaderSide::Notes),
                ("info", tr!("reader.info"), ReaderSide::Info),
                ("ai", tr!("reader.ai"), ReaderSide::Ai),
            ]
            .map(|(id, label, side)| {
                ui::switch(id, label, self.reader_side == side, cx)
                    .flex_none()
                    .on_click(cx.listener(move |this, _, _, cx| this.show_side(side, cx)))
            }),
        )
    }

    /// PDF内検索の結果と条件。検索しているときだけ出す。
    fn render_pdf_search_bar(
        &self,
        view: &Entity<PdfView>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let s = &view.read(cx).search;
        let searching = !s.query.trim().is_empty();
        if !searching && !self.show_history {
            return None;
        }
        let (current, total) = s.counter();
        let counter = (searching && s.error.is_none())
            .then(|| format!("{current} / {total}{}", if s.running { "…" } else { "" }));
        let error = s.error.clone();
        let theme = cx.theme();
        let history = (self.show_history && !self.config.search_history.is_empty()).then(|| {
            ui::popup(cx)
                .absolute()
                .top(px(34.))
                .right(px(200.))
                .w(px(320.))
                .child(
                    div()
                        .id("history")
                        .h_auto()
                        .max_h(px(260.))
                        .overflow_y_scrollbar()
                        .children(self.config.search_history.iter().enumerate().map(|(i, q)| {
                            let query = q.clone();
                            ui::choice_row(i, false, cx)
                                .px_2()
                                .child(div().truncate().child(q.clone()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_history = false;
                                    this.pdf_search
                                        .update(cx, |i, cx| i.set_value(query.clone(), window, cx));
                                    this.apply_pdf_search(cx);
                                }))
                        })),
                )
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.show_history = false;
                    cx.notify();
                }))
        });
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap_1()
                .h(px(34.))
                .px_3()
                .bg(theme.table_head)
                .border_b_1()
                .border_color(theme.border)
                .children(error.map(|e| div().text_color(theme.danger).child(e)))
                .children(counter.map(|c| div().mr_1().child(c)))
                .child(
                    icon_button("prev", "chevron-up", None, tr!("reader.previous"), cx)
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_search(false, cx))),
                )
                .child(
                    icon_button("next", "chevron-down", None, tr!("reader.next"), cx)
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_search(true, cx))),
                )
                .child(
                    ui::toggle_button(
                        "case",
                        "case-sensitive",
                        self.search_options.case_sensitive,
                        tr!("reader.case"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_options.case_sensitive ^= true;
                        this.apply_pdf_search(cx);
                    })),
                )
                .child(
                    ui::toggle_button(
                        "regex",
                        "regex",
                        self.search_options.regex,
                        tr!("reader.regex"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_options.regex ^= true;
                        this.apply_pdf_search(cx);
                    })),
                )
                .child(
                    icon_button(
                        "search-history",
                        "rotate-ccw-clock",
                        None,
                        tr!("reader.history"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_history = !this.show_history;
                        cx.notify();
                    })),
                )
                // 後に描いた部品に隠れないようにする
                .children(history.map(|h| deferred(h).with_priority(1))),
        )
    }
}
