//! 引用のコピーと、文献ファイルへの書き出し。

use super::*;
use gpui_component::{
    input::Copy,
    text::{TextView, TextViewState},
};
use papermagi_core::citation::{self, DEFAULT_STYLE, ExportFormat, Formatted, Run, StyleInfo};

/// 整形した結果と、それを選べる形で表示する部品。
struct Preview {
    text: Formatted,
    citation: Entity<TextViewState>,
    entries: Entity<TextViewState>,
}

pub(super) struct CiteDialog {
    papers: Vec<Paper>,
    styles: Vec<StyleInfo>,
    /// 整形した結果。`None` は処理中。
    result: Option<Result<Preview, String>>,
    markdown: bool,
}

/// 引用が番号で書かれているか。著者名と年で書く書式もある。
fn is_numeric(f: &Formatted) -> bool {
    !citation::plain(&f.citation)
        .chars()
        .any(char::is_alphabetic)
}

impl Workspace {
    fn style_id(&self) -> &str {
        self.config
            .citation_style
            .as_deref()
            .unwrap_or(DEFAULT_STYLE)
    }

    /// 選んでいる論文。一覧に出ている順にする。
    pub(super) fn chosen(&self) -> Vec<Uuid> {
        match self.active {
            Some(i) => vec![self.tabs[i].paper_id],
            None => {
                let rows = self.rows.iter().map(|r| r.id);
                rows.filter(|id| self.selected.contains(id)).collect()
            }
        }
    }

    pub(super) fn open_cite(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone().filter(|_| !ids.is_empty()) else {
            return;
        };
        self.run(
            async move {
                let papers = s.library.papers(&ids).await?;
                Ok::<_, papermagi_core::Error>((papers, s.library.styles().await?))
            },
            |this, result, cx| match result {
                Ok((papers, styles)) => {
                    this.modal = Some(Modal::Cite(CiteDialog {
                        papers,
                        styles,
                        result: None,
                        markdown: false,
                    }));
                    this.format_citation(cx);
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    fn format_citation(&mut self, cx: &mut Context<Self>) {
        let (Some(Modal::Cite(d)), Some(s)) = (&mut self.modal, self.session.clone()) else {
            return;
        };
        d.result = None;
        let papers = d.papers.clone();
        let style = self.style_id().to_owned();
        let asked = style.clone();
        self.run(
            async move { s.library.cite(&papers, &style).await },
            move |this, result, cx| {
                // 待つ間に別の書式を選んだときは、古い結果を捨てる
                if this.style_id() == asked
                    && let Some(Modal::Cite(d)) = &mut this.modal
                {
                    let preview = result.map(|text| Preview {
                        citation: cx
                            .new(|cx| TextViewState::html(&citation::html(&text.citation), cx)),
                        entries: cx.new(|cx| TextViewState::html(&text.entries_html(), cx)),
                        text,
                    });
                    d.result = Some(preview.map_err(|e| e.to_string()));
                }
            },
            cx,
        );
    }

    fn choose_style(&mut self, id: String, cx: &mut Context<Self>) {
        self.config.citation_style = Some(id);
        self.config.save();
        self.format_citation(cx);
    }

    fn add_style(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("cite.add_style")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| this.import_style(path, cx));
            }
        })
        .detach();
    }

    fn import_style(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move {
                let csl = std::fs::read(&path).map_err(|e| e.to_string())?;
                let http = s.http.as_ref().map(|h| h as _);
                let added = s.library.add_style(&csl, http).await;
                let added = added.map_err(|e| e.to_string())?;
                let styles = s.library.styles().await.map_err(|e| e.to_string())?;
                Ok::<_, String>((added, styles))
            },
            |this, result, cx| match result {
                Ok((added, styles)) => {
                    if let Some(Modal::Cite(d)) = &mut this.modal {
                        d.styles = styles;
                    }
                    this.say(tr!("cite.style_added", name = added.title), cx);
                    this.choose_style(added.id, cx);
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// 参考文献を、選んである書式ですぐにコピーする。
    pub(super) fn copy_references(&mut self, cx: &mut Context<Self>) {
        let ids = self.chosen();
        let Some(s) = self.session.clone().filter(|_| !ids.is_empty()) else {
            return;
        };
        let style = self.style_id().to_owned();
        self.run(
            async move {
                let papers = s.library.papers(&ids).await?;
                s.library.cite(&papers, &style).await
            },
            |this, result, cx| match result {
                Ok(f) => this.copy_rich(f.entries_plain(), Some(f.entries_html()), cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// `html` があれば、Wordなどに貼り付けたときに斜体や太字が残る。
    fn copy_rich(&mut self, text: String, html: Option<String>, cx: &mut Context<Self>) {
        let copied = html.is_some_and(|html| {
            if self.clipboard.is_none() {
                self.clipboard = arboard::Clipboard::new().ok();
            }
            self.clipboard
                .as_mut()
                .is_some_and(|c| c.set().html(html, Some(text.clone())).is_ok())
        });
        if !copied {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.say(tr!("cite.copied"), cx);
    }

    fn copy_rows(&mut self, rows: Vec<Vec<Run>>, cx: &mut Context<Self>) {
        let Some(Modal::Cite(d)) = &self.modal else {
            return;
        };
        let markdown = d.markdown;
        let (text, html) = match rows.as_slice() {
            // 1つだけのときは、文の途中に貼れるように、段落にしない
            [row] if markdown => (citation::markdown(row), None),
            [row] => (citation::plain(row), Some(citation::html(row))),
            _ => {
                let f = Formatted {
                    entries: rows,
                    ..Default::default()
                };
                if markdown {
                    (f.entries_markdown(), None)
                } else {
                    (f.entries_plain(), Some(f.entries_html()))
                }
            }
        };
        self.copy_rich(text, html, cx);
    }

    /// 選べる文字。選んだ部分をコピーしても、斜体などが残る。
    fn selectable(
        &self,
        view: &Entity<TextViewState>,
        rows: &[Vec<Run>],
        cx: &mut Context<Self>,
    ) -> Div {
        let (state, rows) = (view.clone(), rows.to_vec());
        div()
            .font_family(theme::preview_font())
            .child(TextView::new(view).selectable(true))
            .capture_action(cx.listener(move |this, _: &Copy, _, cx| {
                let selected = state.read(cx).selected_text();
                if let Some(rows) = citation::select(&rows, &selected) {
                    cx.stop_propagation();
                    this.copy_rows(rows, cx);
                }
            }))
    }

    fn export(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(Modal::Cite(d)) = &self.modal else {
            return;
        };
        let text = citation::export(&d.papers.iter().collect::<Vec<_>>(), format);
        let dir = std::env::home_dir().unwrap_or_default();
        let name = format!("references.{}", format.extension());
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let result = std::fs::write(&path, text);
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.say(tr!("cite.exported", path = path.display()), cx),
                Err(e) => this.fail(e, cx),
            });
        })
        .detach();
    }

    pub(super) fn render_cite(&self, d: &CiteDialog, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, danger, line) = (theme.muted_foreground, theme.danger, theme.border);
        let current = self.style_id().to_owned();
        let styles = d.styles.iter().map(|s| {
            let id = s.id.clone();
            let selected = (s.id == current).then_some(theme::PICKED);
            ui::choice_row(SharedString::from(s.id.clone()), selected, cx)
                .px_2()
                .child(div().min_w_0().truncate().child(s.title.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_style(id.clone(), cx)))
        });
        let list = div()
            .w(px(250.))
            .flex_none()
            .flex()
            .flex_col()
            .pr_3()
            .border_r_1()
            .border_color(line)
            .child(
                div()
                    .id("styles")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(styles),
            )
            .child(
                div().flex().pt_2().child(
                    button("add-style", tr!("cite.add_style"), Kind::Quiet)
                        .on_click(cx.listener(|this, _, _, cx| this.add_style(cx))),
                ),
            );
        let ready = match &d.result {
            Some(Ok(p)) => Some(&p.text),
            _ => None,
        };
        let numeric = ready.is_none_or(is_numeric);
        let preview = match &d.result {
            None => div().text_color(muted).child(tr!("common.working")),
            Some(Err(e)) => div().text_color(danger).child(e.clone()),
            Some(Ok(p)) => {
                let title = if numeric {
                    tr!("cite.number")
                } else {
                    tr!("cite.author_year")
                };
                let citation = std::slice::from_ref(&p.text.citation);
                div()
                    .flex()
                    .flex_col()
                    .child(ui::field_title(title).pt_0())
                    // 上付きの数字は小さくて読みにくいので、大きめに出す
                    .child(
                        self.selectable(&p.citation, citation, cx)
                            .text_size(px(18.)),
                    )
                    .child(ui::field_title(tr!("cite.references")))
                    .child(self.selectable(&p.entries, &p.text.entries, cx))
            }
        };
        let formats = [(tr!("cite.rich"), false), (tr!("cite.markdown"), true)];
        div()
            .flex()
            .flex_col()
            .h(px(520.))
            .child(
                div().flex_1().min_h_0().flex().gap_4().child(list).child(
                    div()
                        .id("preview")
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .child(preview),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .pt_4()
                    .gap_1()
                    .child(div().text_color(muted).mr_1().child(tr!("cite.export")))
                    .children(ExportFormat::ALL.map(|f| {
                        button(f.name(), f.name(), Kind::Quiet)
                            .on_click(cx.listener(move |this, _, _, cx| this.export(f, cx)))
                    }))
                    .child(div().flex_1())
                    .children(formats.map(|(label, markdown)| {
                        ui::switch(label.clone(), label, d.markdown == markdown, cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(Modal::Cite(d)) = &mut this.modal {
                                    d.markdown = markdown;
                                }
                                cx.notify();
                            }),
                        )
                    }))
                    .children(ready.map(|f| {
                        let rows = vec![f.citation.clone()];
                        let label = if numeric {
                            tr!("cite.copy_number")
                        } else {
                            tr!("cite.copy_author_year")
                        };
                        button("copy-citation", label, Kind::Quiet).on_click(
                            cx.listener(move |this, _, _, cx| this.copy_rows(rows.clone(), cx)),
                        )
                    }))
                    .children(ready.map(|f| {
                        let rows = f.entries.clone();
                        button("copy-references", tr!("note.copy"), Kind::Primary).on_click(
                            cx.listener(move |this, _, _, cx| this.copy_rows(rows.clone(), cx)),
                        )
                    })),
            )
    }
}
