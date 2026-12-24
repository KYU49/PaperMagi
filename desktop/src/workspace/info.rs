//! 1つの論文の書誌情報、ラベル、メモ。一覧の右の欄と、PDFの右側の両方で使う。

use super::*;
use gpui_component::{Sizable, input::Input};
use papermagi_core::model::{Annotation, FileRole};

/// 表示するメモ。書いてある順（ページ順）に並べる。
pub(super) fn visible_notes(set: &AnnotationSet) -> Vec<&Annotation> {
    let mut out: Vec<_> = set
        .annotations
        .iter()
        .filter(|a| a.deleted_at.is_none() && !a.note.trim().is_empty())
        .collect();
    out.sort_by_key(|a| (a.page, a.created_at));
    out
}

impl Workspace {
    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let content = match &self.detail {
            None => div()
                .text_color(cx.theme().muted_foreground)
                .child(tr!("paper.select")),
            Some(d) => self.render_info(d, cx),
        };
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .px_6()
            .py_5()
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
        let issued = b.issued.map(|d| {
            let mut s = d.year.to_string();
            for v in [d.month, d.day].into_iter().flatten() {
                s.push_str(&format!("-{v:02}"));
            }
            s
        });
        let mut out = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pb_2()
                    .text_size(px(19.))
                    .line_height(relative(1.4))
                    .font_weight(FontWeight::BOLD)
                    .child(b.title.clone()),
            )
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
                    div().flex().child(
                        div()
                            .id(name)
                            .min_w_0()
                            .truncate()
                            .underline()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(format!("{name} {v}"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
                );
            }
        }
        let paper = p.clone();
        out = out.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .pt_4()
                .when(!reading && p.active_files().next().is_some(), |d| {
                    d.child(
                        button("open-pdf", tr!("paper.open_pdf"), Kind::Primary)
                            .on_click(cx.listener(move |this, _, _, cx| this.open_paper(id, cx))),
                    )
                })
                .child(
                    button("cite", tr!("cite.title"), Kind::Quiet)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_cite(vec![id], cx))),
                )
                .child(button("edit", tr!("paper.edit"), Kind::Quiet).on_click(
                    cx.listener(move |this, _, window, cx| this.open_editor(&paper, window, cx)),
                )),
        );

        out = out.child(ui::field_title(tr!("label.title")));
        for l in &p.label_ids {
            let (l, Some(path)) = (*l, self.labels.path(*l)) else {
                continue;
            };
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().min_w_0().truncate().child(path.replace('/', " / ")))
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
                            this.change_papers(
                                vec![id],
                                move |s, id| async move {
                                    s.library.remove_label(id, l).await.map(drop)
                                },
                                cx,
                            );
                        })),
                    ),
            );
        }
        out = out.child(div().pt_1().child(Input::new(&self.label_input).small()));

        // PDFを開いている間は、メモはページの横に出ている
        let notes = visible_notes(&d.notes);
        if !reading && !notes.is_empty() {
            out = out.child(ui::field_title(tr!("paper.notes"))).child(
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
        for f in p.active_files() {
            let role = if f.role == FileRole::Main {
                tr!("paper.main")
            } else {
                tr!("paper.supporting")
            };
            let name = f.path.rsplit('/').next().unwrap_or_default().to_owned();
            out = out.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_none().text_color(muted).child(role))
                    .child(div().min_w_0().child(name)),
            );
        }
        if p.active_files().next().is_none() {
            out = out.child(div().text_color(muted).child(tr!("paper.no_pdf")));
        }
        if let Some(a) = &b.abstract_text {
            out = out
                .child(ui::field_title(tr!("paper.abstract")))
                .child(div().child(a.clone()));
        }
        out
    }
}
