//! 1つの論文の書誌情報、ラベル、メモ。一覧の右の欄と、PDFの右側の両方で使う。

use super::*;
use gpui_component::{
    Sizable,
    input::{Input, Textarea},
};
use papermagi_core::model::{Annotation, FileRole, IssuedDate};

/// 表示するメモ。書いてある順（ページ順）に並べる。
fn visible_notes(d: &Detail) -> Vec<&Annotation> {
    // 削除したPDFのメモは出さない
    let exists = |id| d.paper.active_files().any(|f| f.id == id);
    let mut out: Vec<_> = d
        .notes
        .annotations
        .iter()
        .filter(|a| a.deleted_at.is_none() && !a.note.trim().is_empty() && exists(a.file_id))
        .collect();
    out.sort_by_key(|a| (a.page, a.created_at));
    out
}

fn date_text(d: IssuedDate) -> String {
    let mut s = d.year.to_string();
    for v in [d.month, d.day].into_iter().flatten() {
        s.push_str(&format!("-{v:02}"));
    }
    s
}

pub(super) fn file_name(f: &PaperFile) -> SharedString {
    let name = f.path.rsplit('/').next().unwrap_or_default();
    name.to_owned().into()
}

impl Workspace {
    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let content = match &self.detail {
            None => div(),
            Some(d) => self.render_info(d, cx),
        };
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .px_6()
            .py_3()
            .child(content)
    }

    fn render_info(&self, d: &Detail, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let p = &d.paper;
        let b = &p.biblio;
        let id = p.id;
        let reading = self.active.is_some();
        let authors = b
            .authors
            .iter()
            .map(|a| a.display())
            .collect::<Vec<_>>()
            .join(", ");
        let mut journal = b.container_title.clone().unwrap_or_default();
        if let Some(v) = &b.volume {
            journal.push_str(&format!(" {v}"));
        }
        if let Some(v) = &b.issue {
            journal.push_str(&format!("({v})"));
        }
        if let Some(v) = &b.page {
            journal.push_str(&format!(", {v}"));
        }
        let issued = b.issued.map(date_text);
        let mut marks = self.mark_icons(&p.mark_ids, usize::MAX);
        if p.is_read_later {
            marks.push(ui::icon("bookmark", theme.foreground).size(px(14.)));
        }
        if marks.is_empty() {
            marks.push(ui::mark_icon(None));
        }
        let paper = p.clone();
        let actions = div()
            .flex()
            .items_center()
            .mx(px(-6.))
            .pb_1()
            .child(
                ui::symbol_button("detail-marks", self.mark_hint(), cx)
                    .px(px(6.))
                    .children(marks)
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        this.open_mark_menu(vec![id], e.position(), cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                icon_button("cite", "quote", None, tr!("cite.title"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_cite(vec![id], cx))),
            )
            .child(
                icon_button("edit", "pencil", None, tr!("paper.edit"), cx).on_click(
                    cx.listener(move |this, _, window, cx| this.open_editor(&paper, window, cx)),
                ),
            );
        let mut out = div()
            .flex()
            .flex_col()
            .child(actions)
            .child(
                div()
                    .pb_2()
                    .text_size(px(19.))
                    .line_height(relative(1.4))
                    .font_weight(FontWeight::BOLD)
                    .child(b.title.clone()),
            )
            .children(b.retraction.as_ref().map(|r| {
                let text = match r.date {
                    Some(d) => tr!("retraction.note_date", date = date_text(d)),
                    None => tr!("retraction.note"),
                };
                let danger = theme.danger;
                let line = div().flex().pb_2().text_color(danger);
                match &r.doi {
                    Some(doi) => {
                        let url = format!("https://doi.org/{doi}");
                        line.child(ui::link("retraction", text, url, cx))
                    }
                    None => line.child(text),
                }
            }))
            .child(div().child(authors))
            .child(div().text_color(muted).child(journal))
            .children(issued.map(|v| div().text_color(muted).child(v)));
        for (name, value, base) in [
            ("DOI", &b.doi, "https://doi.org/"),
            ("PMID", &b.pmid, "https://pubmed.ncbi.nlm.nih.gov/"),
        ] {
            if let Some(v) = value {
                let url = format!("{base}{v}");
                out = out.child(
                    div()
                        .flex()
                        .child(ui::link(name, format!("{name} {v}"), url, cx)),
                );
            }
        }
        out = out.child(ui::field_title(tr!("label.title")));
        for l in &p.label_ids {
            let (l, Some(path)) = (*l, self.labels.path(*l)) else {
                continue;
            };
            let name = SharedString::from(path.replace('/', " / "));
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .child(
                        icon_button(
                            SharedString::from(format!("remove-{l}")),
                            "x",
                            None,
                            tr!("label.remove"),
                            cx,
                        )
                        .size(px(20.))
                        .min_w(px(20.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::RemoveLabel {
                                paper: id,
                                label: l,
                                name: name.clone(),
                            });
                            cx.notify();
                        })),
                    ),
            );
        }
        out = out.child(div().pt_1().child(ime::field(
            &self.label_input,
            Input::new(&self.label_input).small(),
        )));

        out = out
            .child(ui::field_title(tr!("paper.memo")))
            .child(ime::field(
                &self.memo.input,
                Textarea::new(&self.memo.input),
            ));

        // PDFを開いている間は、注釈はページの横に出ている
        let notes = visible_notes(d);
        if !reading && !notes.is_empty() {
            out = out.child(ui::field_title(tr!("reader.notes"))).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(notes.into_iter().map(|a| {
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .size_2()
                                    .mt(px(6.))
                                    .flex_none()
                                    .bg(theme::parse(&a.color)),
                            )
                            .child(div().min_w_0().child(a.note.clone()))
                    })),
            );
        }

        out = out.child(ui::field_title(tr!("paper.files")));
        // 補足資料がなければ、本文であることは書かなくても分かる
        let named = p.active_files().any(|f| f.role == FileRole::Supporting);
        for f in p.active_files() {
            let role = if f.role == FileRole::Main {
                tr!("paper.main")
            } else {
                tr!("paper.supporting")
            };
            let (open, menu) = (f.clone(), f.clone());
            out = out.child(
                div()
                    .flex()
                    .gap_2()
                    .when(named, |d| {
                        d.child(div().flex_none().text_color(muted).child(role))
                    })
                    .child(
                        div()
                            .id(SharedString::from(f.id.to_string()))
                            .min_w_0()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(file_name(f))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_paper(id, Some(open.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.file_menu = Some((id, menu.clone(), e.position));
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        }
        if p.active_files().next().is_none() {
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(muted).child(tr!("paper.no_pdf")))
                    .when(b.doi.is_some(), |d| {
                        d.child(button("find-pdf", tr!("pdf.find"), Kind::Quiet).on_click(
                            cx.listener(move |this, _, _, cx| this.find_pdfs(vec![id], cx)),
                        ))
                    }),
            );
        }
        if let Some(a) = &b.abstract_text {
            out = out
                .child(ui::field_title(tr!("paper.abstract")))
                .child(div().child(a.clone()));
        }
        if !b.keywords.is_empty() {
            out = out
                .child(ui::field_title(tr!("paper.keywords")))
                .child(div().child(b.keywords.join(", ")));
        }
        out
    }

    /// PDFを右クリックしたときのメニュー。
    pub(super) fn render_file_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (paper, file, at) = self.file_menu.clone()?;
        let (open, reveal) = (file.clone(), file.clone());
        // Google Driveのファイルは、この端末にはない
        let local = self.session.as_ref().is_some_and(|s| s.drive.is_none());
        let menu = ui::popup(cx).min_w(px(196.)).when(local, |menu| {
            menu.child(
                ui::menu_item("open-default", tr!("paper.open_default"), cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.file_menu = None;
                        this.with_pdf_path(open.clone(), |p, cx| cx.open_with_system(p), cx);
                    },
                )),
            )
            .child(
                ui::menu_item("reveal", tr!("paper.reveal"), cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.file_menu = None;
                        this.with_pdf_path(reveal.clone(), |p, cx| cx.reveal_path(p), cx);
                    },
                )),
            )
            .child(ui::divider(cx))
        });
        let menu = menu
            .child(
                ui::menu_item("trash-file", tr!("paper.trash_file"), cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.file_menu = None;
                        this.modal = Some(Modal::TrashFile {
                            paper,
                            file: file.clone(),
                        });
                        cx.notify();
                    },
                )),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.file_menu = None;
                cx.notify();
            }));
        Some(ui::menu_at(at, menu))
    }
}
