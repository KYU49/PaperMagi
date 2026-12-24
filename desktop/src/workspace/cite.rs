//! 引用のコピーと、文献ファイルへの書き出し。

use super::*;
use papermagi_core::citation::{self, DEFAULT_STYLE, ExportFormat, Formatted, Run, StyleInfo};

pub(super) struct CiteDialog {
    papers: Vec<Paper>,
    styles: Vec<StyleInfo>,
    /// 整形した結果。`None` は処理中。
    result: Option<Result<Formatted, String>>,
    markdown: bool,
}

/// 整形した文字を、画面に出せる形にする。
fn styled(runs: &[Run]) -> StyledText {
    let mut text = String::new();
    let mut looks = vec![];
    for r in runs {
        let start = text.len();
        if r.sup {
            // 上付きの表示ができないので、上付きの数字で代用する
            text.extend(r.text.chars().map(|c| match c {
                '0' => '⁰',
                '1' => '¹',
                '2' => '²',
                '3' => '³',
                '4'..='9' => char::from_u32(0x2070 + c as u32 - 0x30).unwrap_or(c),
                c => c,
            }));
        } else {
            text.push_str(&r.text);
        }
        let look = HighlightStyle {
            font_style: r.italic.then_some(FontStyle::Italic),
            font_weight: r.bold.then_some(FontWeight::BOLD),
            ..Default::default()
        };
        looks.push((start..text.len(), look));
    }
    StyledText::new(text).with_highlights(looks)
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
            move |this, result, _| {
                // 待つ間に別の書式を選んだときは、古い結果を捨てる
                if this.style_id() == asked
                    && let Some(Modal::Cite(d)) = &mut this.modal
                {
                    d.result = Some(result.map_err(|e| e.to_string()));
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

    fn copy_formatted(&mut self, citation: bool, cx: &mut Context<Self>) {
        let Some(Modal::Cite(CiteDialog {
            result: Some(Ok(f)),
            markdown,
            ..
        })) = &self.modal
        else {
            return;
        };
        let (text, html) = match (citation, *markdown) {
            (true, true) => (citation::markdown(&f.citation), None),
            (true, false) => (
                citation::plain(&f.citation),
                Some(citation::html(&f.citation)),
            ),
            (false, true) => (f.entries_markdown(), None),
            (false, false) => (f.entries_plain(), Some(f.entries_html())),
        };
        self.copy_rich(text, html, cx);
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
            let selected = (s.id == current).then_some(theme::PEN);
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
        let font = theme::preview_font();
        let preview = match &d.result {
            None => div().text_color(muted).child(tr!("common.working")),
            Some(Err(e)) => div().text_color(danger).child(e.clone()),
            Some(Ok(f)) => div()
                .flex()
                .flex_col()
                .child(ui::field_title(tr!("cite.in_text")).pt_0())
                // 上付きの数字は小さくて読みにくいので、大きめに出す
                .child(
                    div()
                        .font_family(font)
                        .text_size(px(18.))
                        .child(styled(&f.citation)),
                )
                .child(ui::field_title(tr!("cite.references")))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .font_family(font)
                        .children(f.entries.iter().map(|e| div().child(styled(e)))),
                ),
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
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_3()
                    .child(self.close_button(tr!("reader.close"), cx))
                    .child(
                        button("copy-citation", tr!("cite.copy_in_text"), Kind::Quiet)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_formatted(true, cx))),
                    )
                    .child(
                        button(
                            "copy-references",
                            tr!("cite.copy_references"),
                            Kind::Primary,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.copy_formatted(false, cx))),
                    ),
            )
    }
}
