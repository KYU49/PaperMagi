//! 論文のファイルの欄と、PDFを待っている注釈の欄。

use super::*;
use papermagi_core::model::{Annotation, Attachment, FileRole};

/// 論文のファイル。
#[derive(Clone)]
pub(super) enum Item {
    Pdf(PaperFile),
    Other(Attachment),
}

impl Item {
    pub(super) fn id(&self) -> Uuid {
        match self {
            Item::Pdf(f) => f.id,
            Item::Other(f) => f.id,
        }
    }

    pub(super) fn name(&self) -> SharedString {
        let path = match self {
            Item::Pdf(f) => &f.path,
            Item::Other(f) => &f.path,
        };
        path.rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned()
            .into()
    }
}

impl Workspace {
    /// ファイルの一覧。
    pub(super) fn render_files(&self, p: &Paper, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let id = p.id;
        let add = icon_button("add-file", "plus", None, tr!("paper.add_file"), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.choose_attachments(id, cx)));
        // 補足資料がなければ、本文であることは書かなくても分かる
        let named = p.active_files().any(|f| f.role == FileRole::Supporting);
        let pdfs = p.active_files().map(|f| {
            let role = match f.role {
                FileRole::Main => tr!("paper.main"),
                FileRole::Supporting => tr!("paper.supporting"),
            };
            (named.then_some(role), Item::Pdf(f.clone()))
        });
        let others = p
            .active_attachments()
            .map(|f| (None, Item::Other(f.clone())));
        let rows: Vec<_> = pdfs
            .chain(others)
            .map(|(role, item)| {
                let menu = item.clone();
                div()
                    .flex()
                    .gap_2()
                    .children(role.map(|r| div().flex_none().text_color(muted).child(r)))
                    .child(
                        div()
                            .id(SharedString::from(item.id().to_string()))
                            .min_w_0()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(item.name())
                            .on_click(cx.listener(move |this, _, _, cx| match &item {
                                Item::Pdf(f) => this.open_paper(id, Some(f.clone()), cx),
                                Item::Other(f) => this.open_attachment(f.clone(), cx),
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.file_menu = Some((id, menu.clone(), e.position));
                                    cx.notify();
                                }),
                            ),
                    )
            })
            .collect();
        ui::card(cx)
            .child(ui::section(ui::field_title(tr!("paper.files")), add).pt_0())
            .when(p.active_files().next().is_none(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_color(muted).child(tr!("paper.no_pdf")))
                        .when(p.biblio.doi.is_some(), |d| {
                            d.child(button("find-pdf", tr!("pdf.find"), Kind::Quiet).on_click(
                                cx.listener(move |this, _, _, cx| this.find_pdfs(vec![id], cx)),
                            ))
                        }),
                )
            })
            .children(rows)
    }

    /// PDFを待っている注釈。なければ `None`。
    pub(super) fn render_waiting(&self, d: &Detail, cx: &mut Context<Self>) -> Option<Div> {
        let all = d.notes.annotations.iter();
        let mut notes: Vec<&Annotation> = all.filter(|a| a.is_waiting()).collect();
        if notes.is_empty() {
            return None;
        }
        notes.sort_by_key(|a| (a.page, a.created_at));
        let id = d.paper.id;
        let muted = cx.theme().muted_foreground;
        let has_main = d.paper.active_files().any(|f| f.role == FileRole::Main);
        let place = div().when(has_main, |d| {
            d.child(
                button("place-notes", tr!("note.place"), Kind::Quiet)
                    .on_click(cx.listener(move |this, _, _, cx| this.attach_waiting(id, cx))),
            )
        });
        let rows: Vec<_> = notes
            .into_iter()
            .map(|a| {
                let note = a.id.clone();
                let remove = ui::remove_button(
                    SharedString::from(format!("delete-{note}")),
                    tr!("note.delete"),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.modal = Some(Modal::DeleteWaiting(id, note.clone()));
                    cx.notify();
                }));
                let text = if a.note.trim().is_empty() {
                    div().text_color(muted).child(tr!("note.highlight"))
                } else {
                    div().child(a.note.clone())
                };
                ui::note_line(&a.color)
                    .child(
                        div()
                            .flex_none()
                            .text_color(muted)
                            .child(format!("p. {}", a.page)),
                    )
                    .child(text.flex_1().min_w_0())
                    .child(remove)
            })
            .collect();
        Some(
            div()
                .child(ui::section(ui::sub_title(tr!("note.waiting"), cx), place).pt_3())
                .child(div().flex().flex_col().gap(px(10.)).children(rows)),
        )
    }

    fn attach_waiting(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.attach_waiting(id).await },
            move |this, result, cx| {
                match result {
                    Ok(0) => {}
                    Ok(n) => this.fail(tr!("note.place_left", n = n), cx),
                    Err(e) => this.fail(e, cx),
                }
                if let Some(t) = this.tabs.iter().find(|t| t.paper_id == id) {
                    t.view.update(cx, |v, cx| v.check_file(cx));
                }
                this.reload(cx);
            },
            cx,
        );
    }

    pub(super) fn delete_waiting(&mut self, id: Uuid, note: String, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.delete_waiting(id, &note).await },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
                this.reload(cx);
            },
            cx,
        );
    }

    // ---- 追加と削除 ----

    fn choose_attachments(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("paper.add_file")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| this.add_files(id, paths, cx));
            }
        })
        .detach();
    }

    fn add_files(&mut self, id: Uuid, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.say(tr!("import.running", n = paths.len()), cx);
        self.run(
            async move {
                let (mut added, mut problems) = (0, vec![]);
                for p in paths {
                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                    let result = match std::fs::read(&p) {
                        Ok(data) => s.library.add_file(id, &name, data).await,
                        Err(e) => {
                            problems.push(format!("{name}: {e}"));
                            continue;
                        }
                    };
                    match result {
                        Ok(true) => added += 1,
                        Ok(false) => problems.push(t!("paper.same_file").into_owned()),
                        Err(e) => problems.push(format!("{name}: {e}")),
                    }
                }
                let paper = s.library.repository().paper(id).await;
                (added, problems, paper)
            },
            move |this, (added, problems, paper), cx| {
                this.status = None;
                if !problems.is_empty() {
                    this.fail(problems.join(" / "), cx);
                }
                if let (Ok(p), Some(t)) = (paper, this.tabs.iter().find(|t| t.paper_id == id)) {
                    t.view.update(cx, |v, cx| v.add_files(&p, cx));
                }
                if added > 0 {
                    this.translate_added(vec![id], cx);
                }
                this.reload(cx);
            },
            cx,
        );
    }

    pub(super) fn trash_item(&mut self, paper: Uuid, item: &Item, cx: &mut Context<Self>) {
        let id = match item {
            Item::Pdf(f) => return self.trash_file(paper, f.id, cx),
            Item::Other(f) => f.id,
        };
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.trash_attachment(paper, id).await },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 補足のPDFと、今の本文を入れ替える。
    fn make_main(&mut self, paper: Uuid, file: Uuid, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let view = self.tabs.iter().find(|t| t.paper_id == paper);
        // 名前を変える前に、書きかけの注釈を書き込む
        let write = view.and_then(|t| t.view.update(cx, |v, _| v.pending_write()));
        self.run(
            async move {
                if let Some(write) = write {
                    write.await;
                }
                s.library.make_main(paper, file).await
            },
            move |this, result, cx| {
                match result {
                    Ok(p) => {
                        if let Some(t) = this.tabs.iter().find(|t| t.paper_id == paper) {
                            t.view.update(cx, |v, cx| v.set_roles(&p, cx));
                        }
                    }
                    Err(e) => this.fail(e, cx),
                }
                this.reload(cx);
            },
            cx,
        );
    }

    // ---- 他のアプリで開く ----

    fn open_attachment(&mut self, file: Attachment, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.attachment_path(&file).await },
            |this, result, cx| match result {
                Ok(path) => cx.open_with_system(&path),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// 保存してあるフォルダを開く。
    fn reveal_item(&mut self, item: Item, cx: &mut Context<Self>) {
        match item {
            Item::Pdf(f) => self.with_pdf_path(f, |p, cx| cx.reveal_path(p), cx),
            Item::Other(f) => {
                let Some(s) = self.session.clone() else {
                    return;
                };
                self.run(
                    async move { s.attachment_path(&f).await },
                    |this, result, cx| match result {
                        Ok(path) => cx.reveal_path(&path),
                        Err(e) => this.fail(e, cx),
                    },
                    cx,
                );
            }
        }
    }

    /// ファイルを右クリックしたときのメニュー。
    pub(super) fn render_file_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (paper, file, at) = self.file_menu.clone()?;
        let (open, reveal) = (file.clone(), file.clone());
        // Google Driveのファイルは、この端末にはない
        let local = self.session.as_ref().is_some_and(|s| s.drive.is_none());
        let open_text = match &file {
            Item::Pdf(_) => tr!("paper.open_default"),
            Item::Other(_) => tr!("paper.open"),
        };
        let supporting = match &file {
            Item::Pdf(f) if f.role == FileRole::Supporting => Some(f.id),
            _ => None,
        };
        let openable = local || matches!(file, Item::Other(_));
        let menu =
            ui::popup(cx)
                .min_w(px(196.))
                .when(openable, |menu| {
                    menu.child(
                        ui::menu_item("open-default", open_text, cx).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.file_menu = None;
                                match open.clone() {
                                    Item::Pdf(f) => {
                                        this.with_pdf_path(f, |p, cx| cx.open_with_system(p), cx);
                                    }
                                    Item::Other(f) => this.open_attachment(f, cx),
                                }
                            },
                        )),
                    )
                })
                .when(local, |menu| {
                    menu.child(ui::menu_item("reveal", tr!("paper.reveal"), cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.file_menu = None;
                            this.reveal_item(reveal.clone(), cx);
                        }),
                    ))
                })
                .when_some(supporting, |menu, id| {
                    menu.child(
                        ui::menu_item("make-main", tr!("paper.make_main"), cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.file_menu = None;
                                this.make_main(paper, id, cx);
                            }),
                        ),
                    )
                })
                .when(openable, |menu| menu.child(ui::divider(cx)))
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
