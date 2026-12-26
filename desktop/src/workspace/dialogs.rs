//! 画面の中央に出すダイアログ。

use super::{ai_settings::AiSettings, network_settings::NetworkSettings, *};
use gpui_component::{
    Disableable, Sizable,
    button::Button,
    input::{Input, Textarea},
};
use papermagi_core::{filename, model::FileRole, repository::layout};

impl Workspace {
    pub(super) fn open_settings(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.clone();
        let input = self.template_input.clone();
        let handle = window.window_handle();
        let ai = Box::new(AiSettings::new(&self.config.ai, window, cx));
        let network = Box::new(NetworkSettings::new(&self.config.proxy, window, cx));
        self.run(
            async move {
                match session {
                    Some(s) => s.library.repository().settings().await.map(Some),
                    None => Ok(None),
                }
            },
            move |this, result, cx| {
                // 通信できないときも、プロキシを直せるように開く
                let settings = result.unwrap_or_else(|e| {
                    this.fail(e, cx);
                    None
                });
                let template = settings.map(|s| s.pdf_filename_template);
                this.modal = Some(Modal::Settings {
                    tab,
                    template: template.clone(),
                    network,
                    ai,
                    found: None,
                });
                this.check_settings(tab, cx);
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let template = template.unwrap_or_default();
                        input.update(cx, |i, cx| i.set_value(template, window, cx));
                    });
                });
            },
            cx,
        );
    }

    /// 開いた設定に必要なものを調べる。
    fn check_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        match tab {
            SettingsTab::General => {}
            SettingsTab::Network => self.check_network(cx),
            SettingsTab::Ai => {
                self.check_models(cx);
                self.check_ai(cx);
            }
            SettingsTab::Translate => self.check_models(cx),
        }
    }

    fn apply_template(&mut self, rename: bool, cx: &mut Context<Self>) {
        let template = self.template_input.read(cx).value().trim().to_owned();
        let Some(s) = self.session.clone() else {
            return;
        };
        self.modal = None;
        self.run(
            async move {
                s.library.set_filename_template(&template).await?;
                if !rename {
                    return Ok(None);
                }
                s.library.rename_all_pdfs(false).await.map(Some)
            },
            |this, result: papermagi_core::Result<_>, cx| {
                match result {
                    Err(e) => this.fail(e, cx),
                    Ok(None) => this.say(tr!("settings.template_saved"), cx),
                    Ok(Some((done, errors))) => match errors.first() {
                        None => this.say(tr!("settings.renamed", n = done.len()), cx),
                        Some(e) => {
                            this.fail(
                                tr!("settings.rename_failed", n = errors.len(), detail = e),
                                cx,
                            );
                        }
                    },
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 実行する前の確認。`ok` を押すと、閉じてから `run` を呼ぶ。
    fn confirm(
        &self,
        title: SharedString,
        body: Option<SharedString>,
        ok: Button,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading(title))
            .children(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_3()
                    .child(self.close_button(tr!("common.cancel"), cx))
                    .child(ok.on_click(cx.listener(move |this, _, _, cx| {
                        this.modal = None;
                        run(this, cx);
                        cx.notify();
                    }))),
            )
    }

    pub(super) fn render_modal(
        &self,
        modal: &Modal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, overlay) = (theme.muted_foreground, theme.overlay);
        let (line, base) = (theme.border, theme.background);
        let buttons = div().flex().flex_wrap().justify_end().gap_2().pt_3();
        // 入力や閲覧の画面は、右上のアイコンで閉じる
        let closable = |s: SharedString| {
            div()
                .flex()
                .items_start()
                .justify_between()
                .child(heading(s))
                .child(
                    icon_button("close-modal", "x", None, tr!("reader.close"), cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
        };
        let width = match modal {
            Modal::Cite(_) => 900.,
            Modal::Merge(_) => 720.,
            Modal::Edit(_) => 720.,
            Modal::Drive(_) => 640.,
            _ => 560.,
        };
        let mut card = div().p_6().flex().flex_col().gap_2();
        card = match modal {
            Modal::Duplicates(list) => {
                let c = &list[0];
                let d = &c.duplicates[0];
                let paper_id = d.paper_id;
                let action = |id: &'static str, label, kind, a: Option<ImportAction>| {
                    button(id, label, kind)
                        .on_click(cx.listener(move |this, _, _, cx| this.resolve_duplicate(a, cx)))
                };
                // 本文のPDFがまだなければ、本文として追加される
                let attach = if d.has_main {
                    tr!("duplicate.attach")
                } else {
                    tr!("duplicate.attach_main")
                };
                card.child(heading(tr!("duplicate.title")))
                    .child(tr!("duplicate.incoming", file = c.file_name))
                    .child(tr!("duplicate.existing", title = d.title))
                    .when(d.in_trash, |x| x.child(tr!("duplicate.in_trash")))
                    .when(list.len() > 1, |x| {
                        x.child(
                            div()
                                .text_color(muted)
                                .child(tr!("duplicate.remaining", n = list.len())),
                        )
                    })
                    .child(
                        buttons
                            .child(action(
                                "attach",
                                attach,
                                Kind::Quiet,
                                Some(ImportAction::MergeInto { paper_id }),
                            ))
                            .child(action(
                                "new",
                                tr!("duplicate.new"),
                                Kind::Quiet,
                                Some(ImportAction::CreateNew),
                            ))
                            .child(action("skip", tr!("duplicate.skip"), Kind::Primary, None)),
                    )
            }
            Modal::KnownReferences(list) => {
                /// 並べる論文の数。残りは数だけを出す。
                const SHOWN: usize = 6;
                let items = list.iter().take(SHOWN).map(|k| {
                    let fields = k.fields.join(&t!("references.separator"));
                    tr!("references.add_item", title = k.title, fields = fields)
                });
                card.child(heading(tr!("references.add_title")))
                    .child(tr!("references.add_body"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .pt_2()
                            .children(items.map(|text| div().child(text)))
                            .when(list.len() > SHOWN, |d| {
                                let more = tr!("references.more", n = list.len() - SHOWN);
                                d.child(div().text_color(muted).child(more))
                            }),
                    )
                    .child(
                        buttons
                            .child(self.close_button(tr!("references.skip"), cx))
                            .child(
                                button("fill", tr!("references.add"), Kind::Primary).on_click(
                                    cx.listener(|this, _, _, cx| this.fill_references(cx)),
                                ),
                            ),
                    )
            }
            Modal::Merge(d) => card
                .child(closable(tr!("merge.title")))
                .child(self.render_merge(d, cx)),
            Modal::Mendeley(d) => card
                .child(closable(tr!("mendeley.title")))
                .child(self.render_mendeley(d, cx)),
            Modal::OpenLinks(links) => card
                .child(closable(tr!("pdf.links_title")))
                .child(tr!("pdf.links_body"))
                .child(
                    div()
                        .id("links")
                        .h_auto()
                        .max_h(px(300.))
                        .pr_4()
                        .overflow_y_scrollbar()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_2()
                        .children(links.iter().enumerate().map(|(i, l)| {
                            div()
                                .flex()
                                .child(ui::link(i, l.title.clone(), l.url.clone(), cx))
                        })),
                ),
            Modal::Problems(p) => card
                .child(closable(tr!("import.problems_title")))
                .child(self.render_problems(p, cx)),
            Modal::AddIdentifiers => card
                .child(closable(tr!("import.identifier")))
                .child(
                    div().h(px(140.)).child(
                        ime::field(
                            &self.identifiers_input,
                            Textarea::new(&self.identifiers_input).size_full(),
                        )
                        .h_full(),
                    ),
                )
                .child(
                    buttons.child(button("add", tr!("common.add"), Kind::Primary).on_click(
                        cx.listener(|this, _, window, cx| this.add_identifiers(window, cx)),
                    )),
                ),
            Modal::ConfirmPurge(ids) => {
                let ids = ids.clone();
                card.child(self.confirm(
                    tr!("purge.title", n = ids.len()),
                    Some(tr!("purge.body")),
                    button("ok", tr!("list.purge"), Kind::Danger),
                    move |this, cx| {
                        this.selected.clear();
                        this.clear_chats(ids.clone(), cx);
                        this.change_papers(
                            ids.clone(),
                            |s, id| async move { s.library.purge(id).await },
                            cx,
                        );
                    },
                    cx,
                ))
            }
            Modal::RemoveLabel {
                papers,
                label,
                below,
                name,
            } => {
                let (papers, label, below) = (papers.clone(), *label, *below);
                let children = below && !self.labels.descendants(label).is_empty();
                card.child(self.confirm(
                    tr!("label.remove_title", name = name),
                    children.then(|| tr!("label.remove_children")),
                    button("ok", tr!("label.remove"), Kind::Primary),
                    move |this, cx| {
                        this.change_papers(
                            papers.clone(),
                            move |s, id| async move {
                                if below {
                                    s.library.leave_label(id, label).await.map(drop)
                                } else {
                                    s.library.remove_label(id, label).await.map(drop)
                                }
                            },
                            cx,
                        );
                    },
                    cx,
                ))
            }
            Modal::DeleteLabel(id) => {
                let id = *id;
                let name = self.labels.path(id).unwrap_or_default();
                let children = self.labels.descendants(id).len();
                let body = if children > 0 {
                    tr!("label.delete_children", n = children)
                } else {
                    tr!("label.delete_body")
                };
                card.child(self.confirm(
                    tr!("label.delete_title", name = name.replace('/', " / ")),
                    Some(body),
                    button("ok", tr!("label.delete"), Kind::Danger),
                    move |this, cx| this.delete_label(id, cx),
                    cx,
                ))
            }
            Modal::TrashFile { paper, file } => {
                let (paper, item) = (*paper, file.clone());
                let title = match file {
                    files::Item::Pdf(_) => tr!("paper.trash_title"),
                    files::Item::Other(_) => tr!("paper.trash_other_title"),
                };
                card.child(self.confirm(
                    title,
                    Some(file.name()),
                    button("ok", tr!("paper.trash_file"), Kind::Danger),
                    move |this, cx| this.trash_item(paper, &item, cx),
                    cx,
                ))
            }
            Modal::DeleteWaiting(paper, id) => {
                let (paper, id) = (*paper, id.clone());
                card.child(self.confirm(
                    tr!("note.delete_title"),
                    None,
                    button("ok", tr!("note.delete"), Kind::Danger),
                    move |this, cx| this.delete_waiting(paper, id.clone(), cx),
                    cx,
                ))
            }
            Modal::DeleteNote(view, id) => {
                let (view, id) = (view.clone(), id.clone());
                card.child(self.confirm(
                    tr!("note.delete_title"),
                    None,
                    button("ok", tr!("note.delete"), Kind::Danger),
                    move |_, cx| view.update(cx, |v, cx| v.delete(&id, cx)),
                    cx,
                ))
            }
            Modal::Drive(w) => card
                .child(closable(tr!("drive.connect")))
                .child(self.render_drive(w, cx)),
            Modal::Cite(d) => card
                .child(closable(tr!("cite.title")))
                .child(self.render_cite(d, cx)),
            Modal::Edit(e) => card
                .child(closable(tr!("edit.title")))
                .child(self.render_editor(e, cx)),
            Modal::Marks(editor) => card
                .child(closable(tr!("mark.edit")))
                .child(self.render_mark_editor(editor, cx))
                .child(
                    buttons.child(
                        button("save-marks", tr!("common.save"), Kind::Primary)
                            .on_click(cx.listener(|this, _, _, cx| this.save_marks(cx))),
                    ),
                ),
            Modal::ClearChat(id) => {
                let id = *id;
                card.child(self.confirm(
                    tr!("ai.clear_title"),
                    None,
                    button("ok", tr!("ai.clear"), Kind::Danger),
                    move |this, cx| this.clear_chats(vec![id], cx),
                    cx,
                ))
            }
            Modal::License(next) => card
                .child(heading(tr!("translate.license_title")))
                .child(self.render_license(next, cx)),
            Modal::Settings {
                tab,
                template,
                network,
                ai,
                found,
            } => {
                let tabs = [
                    (
                        "settings-general",
                        tr!("settings.general"),
                        SettingsTab::General,
                    ),
                    (
                        "settings-network",
                        tr!("settings.network"),
                        SettingsTab::Network,
                    ),
                    ("settings-ai", tr!("reader.ai"), SettingsTab::Ai),
                    (
                        "settings-translate",
                        tr!("translate.run"),
                        SettingsTab::Translate,
                    ),
                ];
                let tabs = tabs.map(|(id, label, to)| {
                    ui::switch(id, label, to == *tab, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(Modal::Settings { tab, .. }) = &mut this.modal {
                                *tab = to;
                            }
                            this.check_settings(to, cx);
                            cx.notify();
                        },
                    ))
                });
                card.child(closable(tr!("settings.title")))
                    .child(div().flex().ml(px(-10.)).pb_2().children(tabs))
                    .child(match tab {
                        SettingsTab::General => {
                            self.render_general_settings(template.as_deref(), cx)
                        }
                        SettingsTab::Network => self.render_network_settings(network, cx),
                        SettingsTab::Ai => self.render_ai_settings(ai, found.as_ref(), cx),
                        SettingsTab::Translate => {
                            self.render_translate_settings(found.as_ref(), cx)
                        }
                    })
            }
        };
        // 確認と閲覧の画面は、外側を押すとやめる。入力や選択の途中のものは、消えると困るので閉じない
        let light = matches!(
            modal,
            Modal::ConfirmPurge(_)
                | Modal::RemoveLabel { .. }
                | Modal::DeleteLabel(_)
                | Modal::TrashFile { .. }
                | Modal::DeleteNote(..)
                | Modal::DeleteWaiting(..)
                | Modal::ClearChat(_)
                | Modal::License(_)
                | Modal::KnownReferences(_)
                | Modal::OpenLinks(_)
                | Modal::Problems(_)
                | Modal::Cite(_)
        );
        div()
            .id("modal")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(overlay)
            .when(light, |d| {
                d.on_click(cx.listener(|this, _, window, cx| {
                    let back = matches!(
                        this.modal.take(),
                        Some(Modal::License(AfterLicense::Download(_)))
                    );
                    if back {
                        this.open_settings(SettingsTab::Translate, window, cx);
                    }
                    cx.notify();
                }))
            })
            .child(
                div()
                    .occlude()
                    .w(px(width))
                    // 低いウィンドウでも、下のボタンまで届くようにする
                    .max_h(relative(0.96))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .shadow_lg()
                    .border_1()
                    .border_color(line)
                    .bg(base)
                    .child(card.h_auto().overflow_y_scrollbar()),
            )
    }

    fn render_problems(&self, p: &Problems, cx: &mut Context<Self>) -> Div {
        let missing = (!p.missing.is_empty()).then(|| {
            div()
                .child(ui::field_title(tr!("references.pdf_missing", n = p.missing.len())).pt_0())
                .child(self.render_missing(&p.missing, true, cx))
        });
        let errors = (!p.errors.is_empty()).then(|| {
            div()
                .child(ui::field_title(tr!("import.errors")).pt_0())
                .children(p.errors.iter().map(|e| div().pb_1().child(e.clone())))
        });
        div()
            .id("problems")
            .h_auto()
            .max_h(px(480.))
            .flex()
            .flex_col()
            .gap_4()
            .pr_3()
            .children(missing)
            .children(errors)
            .overflow_y_scrollbar()
            .map(|list| div().child(list))
    }

    /// 見つからないファイル。取り込んだ論文なら、押すと一覧で選ぶ。
    pub(super) fn render_missing(
        &self,
        list: &[MissingFile],
        imported: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (muted, hover) = (cx.theme().muted_foreground, cx.theme().list_hover);
        div().children(list.iter().enumerate().map(|(i, m)| {
            let id = m.paper_id;
            div()
                .id(("missing", i))
                .px_2()
                .mx(px(-8.))
                .py_1()
                .rounded(cx.theme().radius)
                .border_b_1()
                .border_color(cx.theme().border)
                .child(div().line_clamp(2).text_ellipsis().child(m.title.clone()))
                .child(div().text_xs().text_color(muted).child(m.path.clone()))
                .when(imported, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover)).on_click(
                        cx.listener(move |this, _, window, cx| this.show_in_list(id, window, cx)),
                    )
                })
        }))
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> Div {
        let choices = [
            ("theme-auto", tr!("settings.theme_auto"), Appearance::System),
            (
                "theme-light",
                tr!("settings.theme_light"),
                Appearance::Light,
            ),
            ("theme-dark", tr!("settings.theme_dark"), Appearance::Dark),
        ];
        div().flex().children(choices.map(|(id, name, to)| {
            ui::switch(id, name, self.config.appearance == to, cx).on_click(
                cx.listener(move |this, _, window, cx| this.set_appearance(to, window, cx)),
            )
        }))
    }

    fn render_general_settings(&self, template: Option<&str>, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field_title(tr!("settings.language")).pt_0())
            .child(self.render_languages(cx))
            .child(ui::field_title(tr!("settings.theme")))
            .child(self.render_appearance(cx))
            .child(ui::field_title(tr!("drive.title")))
            .child(self.render_drive_settings(cx))
            .children(template.map(|t| self.render_template_settings(t, cx)))
    }

    fn render_template_settings(&self, template: &str, cx: &mut Context<Self>) -> Div {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let buttons = div().flex().flex_wrap().justify_end().gap_2().pt_3();
        let current = self.template_input.read(cx).value().to_string();
        let valid = filename::resolve_template(&current);
        // 選んでいる論文を例にする
        let example = self.detail.as_ref().map(|d| &d.paper.biblio).and_then(|b| {
            let stem = filename::stem(valid.as_ref().ok()?, b, FileRole::Main).ok()?;
            let path = layout::pdf(&stem).ok()?;
            Some(tr!("settings.template_example", name = path.file_name()))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field_title(tr!("settings.pdf_name")))
            .children(filename::PRESETS.iter().map(|(_, t)| {
                ui::choice_row(*t, *t == current, cx)
                    .px_2()
                    .child(describe_template(t))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.template_input
                            .update(cx, |i, cx| i.set_value(*t, window, cx));
                        cx.notify();
                    }))
            }))
            .child(div().pt_2().child(ime::field(
                &self.template_input,
                Input::new(&self.template_input).small(),
            )))
            .child(match &valid {
                Err(e) => div().text_xs().text_color(danger).child(e.to_string()),
                Ok(_) => div()
                    .text_xs()
                    .text_color(muted)
                    .child(example.unwrap_or_default()),
            })
            .child(
                buttons
                    .child(
                        button("template-new", tr!("settings.template_new"), Kind::Quiet)
                            .disabled(valid.is_err() || template == current)
                            .on_click(cx.listener(|this, _, _, cx| this.apply_template(false, cx))),
                    )
                    .child(
                        button("template-all", tr!("settings.template_all"), Kind::Primary)
                            .disabled(valid.is_err())
                            .on_click(cx.listener(|this, _, _, cx| this.apply_template(true, cx))),
                    ),
            )
    }

    /// Escを押したとき、開いているメニューかダイアログを閉じる。
    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return;
        }
        let view = self.active.and_then(|i| self.tabs.get(i));
        let view = view.map(|t| t.view.clone());
        let menu = [
            view.is_some_and(|v| v.update(cx, |v, cx| v.close_cited(cx))),
            self.mark_menu.take().is_some(),
            self.import_menu.take().is_some(),
            self.library_menu.take().is_some(),
            self.file_menu.take().is_some(),
            self.label_menu.take().is_some(),
            self.label_sort_menu.take().is_some(),
            self.paper_menu.take().is_some(),
        ];
        if !menu.contains(&true) {
            match &self.modal {
                // 選ばないと先に進めないもの
                None | Some(Modal::Duplicates(_) | Modal::KnownReferences(_)) => return,
                Some(_) => self.modal = None,
            }
            window.focus(&self.focus, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// ダイアログを閉じるボタン。
    pub(super) fn close_button(&self, label: SharedString, cx: &Context<Self>) -> Button {
        button("cancel", label, Kind::Quiet).on_click(cx.listener(|this, _, _, cx| {
            this.modal = None;
            cx.notify();
        }))
    }

    pub(super) fn render_languages(&self, cx: &mut Context<Self>) -> Div {
        let current = self.config.language.clone();
        let mut choices = vec![(None, tr!("settings.language_auto"))];
        for l in papermagi_core::locales() {
            let name = locale::native_name(&l);
            choices.push((Some(l), name));
        }
        div()
            .flex()
            .flex_wrap()
            .children(choices.into_iter().map(|(language, name)| {
                let id = SharedString::from(language.clone().unwrap_or_else(|| "auto".into()));
                ui::switch(id, name, language == current, cx).on_click(cx.listener(
                    move |this, _, window, cx| this.set_language(language.clone(), window, cx),
                ))
            }))
    }
}

/// 書式を読みやすい言葉にする。
fn describe_template(t: &str) -> String {
    let mut s = t.replace(['[', ']'], "");
    for field in [
        "title_full",
        "title",
        "year",
        "journal_short",
        "journal",
        "author",
    ] {
        s = s.replace(&format!("{{{field}}}"), &t!(format!("field.{field}")));
    }
    s
}

fn heading(text: SharedString) -> Div {
    div()
        .pb_1()
        .text_size(px(17.))
        .font_weight(FontWeight::BOLD)
        .child(text)
}
