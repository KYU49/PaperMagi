//! 書誌情報を手で直す画面。

use super::*;
use gpui_component::{
    Sizable,
    input::{Input, Textarea},
};
use papermagi_core::{
    form::{Form, TYPES},
    metadata,
};

/// 1行の入力欄。
const LINES: usize = 9;
/// `lines` の中での位置。
const DOI: usize = 7;
const PMID: usize = 8;

#[derive(Clone)]
pub(super) struct BiblioEditor {
    id: Uuid,
    csl_type: String,
    title: Entity<TextareaState>,
    authors: Entity<TextareaState>,
    abstract_text: Entity<TextareaState>,
    keywords: Entity<InputState>,
    lines: [Entity<InputState>; LINES],
    error: Option<SharedString>,
}

/// `Form` の1行の項目を、画面に並べる順で取り出す。
fn lines(f: &mut Form) -> [&mut String; LINES] {
    [
        &mut f.container_title,
        &mut f.container_title_short,
        &mut f.issued,
        &mut f.volume,
        &mut f.issue,
        &mut f.page,
        &mut f.publisher,
        &mut f.doi,
        &mut f.pmid,
    ]
}

impl BiblioEditor {
    fn read(&self, cx: &App) -> Form {
        let area = |e: &Entity<TextareaState>| e.read(cx).value().to_string();
        let mut f = Form {
            csl_type: self.csl_type.clone(),
            title: area(&self.title),
            authors: area(&self.authors),
            abstract_text: area(&self.abstract_text),
            keywords: self.keywords.read(cx).value().to_string(),
            ..Default::default()
        };
        for (value, input) in lines(&mut f).into_iter().zip(&self.lines) {
            *value = input.read(cx).value().to_string();
        }
        f
    }

    fn write(&self, mut f: Form, window: &mut Window, cx: &mut App) {
        for (area, value) in [
            (&self.title, &f.title),
            (&self.authors, &f.authors),
            (&self.abstract_text, &f.abstract_text),
        ] {
            area.update(cx, |i, cx| i.set_value(value.clone(), window, cx));
        }
        self.keywords
            .update(cx, |i, cx| i.set_value(f.keywords.clone(), window, cx));
        for (value, input) in lines(&mut f).into_iter().zip(&self.lines) {
            input.update(cx, |i, cx| i.set_value(value.clone(), window, cx));
        }
    }
}

impl Workspace {
    pub(super) fn open_editor(
        &mut self,
        paper: &Paper,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = Form::from(&paper.biblio);
        let mut area =
            |rows| cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows, rows.max(6)));
        let (title, authors, abstract_text) = (area(2), area(4), area(4));
        let editor = BiblioEditor {
            id: paper.id,
            csl_type: f.csl_type.clone(),
            title,
            authors,
            abstract_text,
            keywords: cx.new(|cx| InputState::new(window, cx)),
            lines: std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx))),
            error: None,
        };
        editor.write(f, window, cx);
        self.modal = Some(Modal::Edit(Box::new(editor)));
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let (Some(Modal::Edit(e)), Some(s)) = (&mut self.modal, self.session.clone()) else {
            return;
        };
        let (id, form) = (e.id, e.read(cx));
        // 直す必要があるときは、画面を開いたままにする
        if let Err(err) = form.apply(&mut Default::default()) {
            e.error = Some(err.to_string().into());
            cx.notify();
            return;
        }
        self.modal = None;
        self.run(
            async move {
                // PDFの名前も、書誌情報に合わせて変わる
                let save = |p: &mut Paper| drop(form.apply(&mut p.biblio));
                s.library.update_paper(id, save).await
            },
            |this, result, cx| {
                match result {
                    Ok(p) => {
                        for t in this.tabs.iter_mut().filter(|t| t.paper_id == p.id) {
                            t.title = p.biblio.title.clone().into();
                        }
                    }
                    Err(e) => this.fail(e, cx),
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// DOIかPMIDの欄から書誌情報を取得して、入力欄に入れる。保存は押すまでしない。
    fn autofill(&mut self, source: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(Modal::Edit(e)), Some(s)) = (&mut self.modal, self.session.clone()) else {
            return;
        };
        let form = e.read(cx);
        let (text, invalid) = if source == DOI {
            (&form.doi, tr!("error.form_doi"))
        } else {
            (&form.pmid, tr!("error.form_pmid"))
        };
        let Some(identifier) = identifiers::parse(text) else {
            e.error = Some(invalid);
            cx.notify();
            return;
        };
        e.error = Some(tr!("import.fetching"));
        let id = e.id;
        let window = window.window_handle();
        self.run(
            async move {
                let Some(http) = &s.http else {
                    return Err(t!("import.offline").into_owned());
                };
                let found = metadata::fetch(http, &identifier).await;
                found.map_err(|e| e.to_string())
            },
            move |this, result, cx| {
                let Some(Modal::Edit(e)) = &mut this.modal else {
                    return;
                };
                if e.id != id {
                    return;
                }
                match result {
                    Ok(mut b) => {
                        // 取得できなかった項目は、今の入力を残す
                        let mut current = Default::default();
                        if form.apply(&mut current).is_ok() {
                            b.fill_from(&current);
                        }
                        let f = Form::from(&b);
                        e.csl_type.clone_from(&f.csl_type);
                        e.error = None;
                        let editor = e.clone();
                        cx.defer(move |cx| {
                            let _ = window.update(cx, |_, window, cx| editor.write(f, window, cx));
                        });
                    }
                    Err(text) => e.error = Some(text.into()),
                }
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn render_editor(&self, e: &BiblioEditor, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let label = move |text: SharedString| div().text_xs().text_color(muted).child(text);
        let area = |text, input: &Entity<TextareaState>| {
            div()
                .child(label(text))
                .child(ime::field(input, Textarea::new(input)))
        };
        let field = |i: usize, text: SharedString| {
            let input = Input::new(&e.lines[i]).small();
            div()
                .flex_1()
                .min_w_0()
                .child(label(text))
                .child(ime::field(&e.lines[i], input))
        };
        // 番号が入っているときだけ、自動入力のアイコンを出す
        let identifier = |i: usize, name: &'static str| {
            let filled = !e.lines[i].read(cx).value().trim().is_empty();
            let input = Input::new(&e.lines[i]).small().when(filled, |input| {
                input.suffix(
                    icon_button(name, "search", None, tr!("edit.autofill", name = name), cx)
                        .size(px(20.))
                        .min_w(px(20.))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.autofill(i, window, cx)),
                        ),
                )
            });
            div()
                .flex_1()
                .min_w_0()
                .child(label(name.into()))
                .child(ime::field(&e.lines[i], input))
        };
        let row = || div().flex().gap_3();
        let types = TYPES.iter().map(|t| {
            let name = match *t {
                "article-journal" => tr!("edit.type_journal"),
                "article" => tr!("edit.type_preprint"),
                "paper-conference" => tr!("edit.type_conference"),
                "chapter" => tr!("edit.type_chapter"),
                "book" => tr!("edit.type_book"),
                _ => tr!("edit.type_thesis"),
            };
            ui::switch(*t, name, e.csl_type == *t, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(Modal::Edit(e)) = &mut this.modal {
                        e.csl_type = (*t).into();
                    }
                    cx.notify();
                },
            ))
        });
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("fields")
                    .h_auto()
                    .max_h(px(560.))
                    .pr_4()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().flex().flex_wrap().children(types))
                    .child(area(tr!("column.title"), &e.title))
                    .child(area(tr!("edit.authors"), &e.authors))
                    .child(
                        row()
                            .child(field(0, tr!("column.journal")))
                            .child(field(1, tr!("field.journal_short"))),
                    )
                    .child(
                        row()
                            .child(field(2, tr!("edit.issued")))
                            .child(field(3, tr!("edit.volume")))
                            .child(field(4, tr!("edit.issue")))
                            .child(field(5, tr!("edit.page"))),
                    )
                    .child(
                        row()
                            .child(identifier(DOI, "DOI"))
                            .child(identifier(PMID, "PMID"))
                            .child(field(6, tr!("edit.publisher"))),
                    )
                    .child(area(tr!("paper.abstract"), &e.abstract_text))
                    .child(
                        div()
                            .child(label(tr!("paper.keywords")))
                            .child(ime::field(&e.keywords, Input::new(&e.keywords).small())),
                    ),
            )
            .children(e.error.clone().map(|t| div().pt_2().child(t)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_4()
                    .child(div().flex_1())
                    .child(
                        button("save-paper", tr!("common.save"), Kind::Primary)
                            .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx))),
                    ),
            )
    }
}
