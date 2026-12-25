//! 1つの論文の書誌情報、ラベル、メモ。一覧の右の欄と、PDFの右側の両方で使う。

use super::*;
use gpui_component::{
    Disableable, Sizable,
    input::{Input, Textarea},
    scroll::ScrollableElement,
};
use papermagi_core::{
    model::{Annotation, IssuedDate},
    translate::is_foreign,
};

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

impl Workspace {
    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let content = match &self.detail {
            None => div(),
            Some(d) => self.render_info(d, cx),
        };
        let id = self.detail.as_ref().map(|d| d.paper.id);
        div()
            .id("detail")
            .size_full()
            .bg(cx.theme().group_box)
            .px_5()
            .py_3()
            .child(content)
            .overflow_y_scrollbar()
            // 論文ごとに、先頭から表示する
            .id(SharedString::from(format!("detail-{id:?}")))
    }

    fn render_info(&self, d: &Detail, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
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
        let mut marks = self.mark_icons(&p.mark_ids, usize::MAX, cx);
        if p.is_read_later {
            marks.push(ui::icon("bookmark", theme.foreground).size(px(14.)));
        }
        if marks.is_empty() {
            marks.push(ui::mark_icon(None, cx));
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
            .children(
                p.translated_title()
                    .map(|t| div().pb_2().child(t.to_owned())),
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
                        ui::remove_button(
                            SharedString::from(format!("remove-{l}")),
                            tr!("label.remove"),
                            cx,
                        )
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
                div().flex().flex_col().gap(px(10.)).children(
                    notes.into_iter().map(|a| {
                        ui::note_line(&a.color).child(div().min_w_0().child(a.note.clone()))
                    }),
                ),
            );
        }

        out = out
            .children(self.render_waiting(d, cx))
            .child(self.render_files(p, cx));
        if let Some(a) = &b.abstract_text {
            let translated = p.translated_abstract();
            let shown = translated.filter(|_| !self.config.abstract_original);
            let text = shown.unwrap_or(a).to_owned();
            let (exists, shown) = (translated.is_some(), shown.is_some());
            let label = if self.jobs.has_abstract(id) {
                Some(tr!("translate.working"))
            } else if shown {
                Some(tr!("translate.original"))
            } else if exists {
                Some(tr!("translate.show"))
            } else {
                is_foreign(a).then(|| tr!("translate.run"))
            };
            let action = label.map(|label| {
                button("abstract-translate", label, Kind::Outline)
                    .disabled(self.jobs.has_abstract(id))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_abstract(id, exists, window, cx)
                    }))
            });
            out = out
                .child(ui::section(tr!("paper.abstract"), div().children(action)))
                .child(div().child(text));
        }
        if !b.keywords.is_empty() {
            out = out
                .child(ui::field_title(tr!("paper.keywords")))
                .child(div().child(b.keywords.join(", ")));
        }
        out
    }
}
