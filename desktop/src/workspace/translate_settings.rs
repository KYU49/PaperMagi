//! 設定画面の「翻訳」。モデルの入手と、`llama-server` の場所。

use super::*;
use crate::llama::{self, Found};
use gpui_component::{Sizable, checkbox::Checkbox};
use papermagi_core::download::{Family, LICENSE_URL, MODELS};

/// 利用条件に同意した後にすること。
#[derive(Clone)]
pub(super) enum AfterLicense {
    Translate(Vec<Uuid>, bool),
    /// `MODELS` の番号。
    Download(usize),
}

/// ダウンロード中のモデル。
pub(super) struct Download {
    done: u64,
    _running: Running,
}

fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

impl Workspace {
    /// 端末にあるモデルと `llama-server` を調べる。
    pub(super) fn check_translate(&mut self, cx: &mut Context<Self>) {
        let config = self.config.translate.clone();
        self.run(
            async move { llama::find(&config) },
            |this, found, _| {
                if let Some(Modal::Settings { translate, .. }) = &mut this.modal {
                    *translate = Some(found);
                }
            },
            cx,
        );
    }

    fn save_translate(&mut self, cx: &mut Context<Self>) {
        self.config.save();
        self.check_translate(cx);
    }

    fn download_model(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.downloads.contains_key(&i) {
            return;
        }
        let dir = llama::models_dir(&self.config.translate);
        let (tx, mut rx) = tokio::sync::watch::channel(0);
        let work = self.runtime.spawn(async move {
            let on = |n| {
                let _ = tx.send(n);
            };
            MODELS[i].download(&dir, on).await
        });
        let abort = work.abort_handle();
        let task = cx.spawn(async move |this, cx| {
            while rx.changed().await.is_ok() {
                let done = *rx.borrow_and_update();
                let _ = this.update(cx, |this, cx| {
                    if let Some(d) = this.downloads.get_mut(&i) {
                        d.done = done;
                        cx.notify();
                    }
                });
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.downloads.remove(&i);
                match result {
                    Ok(Ok(path)) => {
                        this.config.translate.model = Some(path);
                        this.say(tr!("translate.downloaded", name = MODELS[i].name), cx);
                        this.save_translate(cx);
                    }
                    Ok(Err(e)) => this.fail(e, cx),
                    Err(e) => this.fail(tr!("common.failed", detail = e), cx),
                }
                cx.notify();
            });
        });
        let _running = Running { abort, _task: task };
        self.downloads.insert(i, Download { done: 0, _running });
        cx.notify();
    }

    /// 利用条件に同意した。
    pub(super) fn accept_license(
        &mut self,
        next: AfterLicense,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.translate.license = true;
        self.config.save();
        self.modal = None;
        match next {
            AfterLicense::Translate(papers, again) => {
                self.translate(papers, again, window.window_handle(), cx)
            }
            AfterLicense::Download(i) => {
                self.download_model(i, cx);
                self.open_settings(SettingsTab::Translate, window, cx);
            }
        }
    }

    pub(super) fn render_license(&self, next: &AfterLicense, cx: &mut Context<Self>) -> Div {
        let (ok, download) = match next {
            AfterLicense::Translate(..) => (tr!("translate.agree"), false),
            AfterLicense::Download(_) => (tr!("translate.agree_download"), true),
        };
        let next = next.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(
                t!("translate.license_body")
                    .lines()
                    .map(|l| div().child(l.to_owned())),
            )
            .child(
                div().flex().ml(px(-8.)).child(
                    button("license", tr!("translate.license_full"), Kind::Quiet)
                        .on_click(|_, _, cx| cx.open_url(LICENSE_URL)),
                ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_3()
                    .child(
                        button("cancel", tr!("common.cancel"), Kind::Quiet).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.modal = None;
                                if download {
                                    this.open_settings(SettingsTab::Translate, window, cx);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(button("agree", ok, Kind::Primary).on_click(cx.listener(
                        move |this, _, window, cx| this.accept_license(next.clone(), window, cx),
                    ))),
            )
    }

    /// ファイルかフォルダを選んで、設定に入れる。
    fn choose_path(
        &mut self,
        folder: bool,
        set: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(tr!("translate.choose")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| {
                    set(this, path, cx);
                    this.save_translate(cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn render_translate_settings(
        &self,
        found: Option<&Found>,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let none = Found::default();
        let checked = found.is_some();
        let found = found.unwrap_or(&none);
        let row = |id: SharedString,
                   name: SharedString,
                   notes: Vec<SharedString>,
                   path: Option<PathBuf>,
                   cx: &App| {
            let on = path.is_some() && found.model == path;
            ui::choice_row(id, on.then_some(theme::PICKED), cx)
                .px_2()
                .gap_2()
                .child(div().min_w_0().truncate().child(name))
                .children(
                    notes
                        .into_iter()
                        .map(|n| div().flex_none().text_color(muted).child(n)),
                )
                .child(div().flex_1())
        };
        let choose = |path: PathBuf| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.config.translate.model = Some(path.clone());
                this.save_translate(cx);
            })
        };
        let mut rows = vec![];
        for (i, m) in MODELS.iter().enumerate() {
            let path = found.models.iter().find(|p| m.is(p)).cloned();
            let free = !m.family.needs_agreement();
            let mut notes = vec![size_text(m.size).into()];
            notes.extend(free.then(|| tr!("translate.commercial")));
            let base = row(m.name.into(), m.name.into(), notes, path.clone(), cx);
            rows.push(if let Some(d) = self.downloads.get(&i) {
                base.child(format!("{}%", d.done * 100 / m.size)).child(
                    icon_button(("cancel", i), "x", None, tr!("translate.cancel"), cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.downloads.remove(&i);
                            cx.notify();
                        }),
                    ),
                )
            } else if let Some(path) = path {
                base.on_click(choose(path))
            } else if checked {
                let get = move |this: &mut Self, cx: &mut Context<Self>| {
                    if free || this.config.translate.license {
                        this.download_model(i, cx);
                    } else {
                        this.modal = Some(Modal::License(AfterLicense::Download(i)));
                    }
                    cx.notify();
                };
                base.child(ui::icon("download", muted))
                    .on_click(cx.listener(move |this, _, _, cx| get(this, cx)))
                    .tooltip(|window, cx| {
                        let tip = tr!("translate.download");
                        gpui_component::tooltip::Tooltip::new(tip).build(window, cx)
                    })
            } else {
                base
            });
        }
        // 自分で保存した、量子化の違うモデルなど
        for path in &found.models {
            if !MODELS.iter().any(|m| m.is(path)) {
                let name: SharedString = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into();
                let base = row(name.clone(), name, vec![], Some(path.clone()), cx);
                rows.push(base.on_click(choose(path.clone())));
            }
        }
        // 場所の表示と、それを変えるボタン
        let place = |path: Option<String>, buttons: Vec<AnyElement>| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        // 長い場所は、ファイルの名前が見えるように前を省く
                        .text_ellipsis_start()
                        .when(path.is_none(), |d| d.text_color(muted))
                        .child(path.unwrap_or_else(|| tr!("translate.none").to_string())),
                )
                .children(buttons)
        };
        let dir = llama::models_dir(&self.config.translate);
        let change = button("models-dir", tr!("translate.change"), Kind::Quiet).on_click(
            cx.listener(|this, _, _, cx| {
                let set = |this: &mut Self, path, _: &mut Context<Self>| {
                    this.config.translate.models_dir = Some(path);
                };
                this.choose_path(true, set, cx);
            }),
        );
        let program = found.program.as_ref().map(|p| p.display().to_string());
        let page = button("llama-page", tr!("translate.page"), Kind::Quiet)
            .on_click(|_, _, cx| cx.open_url(llama::PAGE));
        let pick = button("llama-pick", tr!("translate.choose"), Kind::Quiet).on_click(
            cx.listener(|this, _, _, cx| {
                let set = |this: &mut Self, path: PathBuf, cx: &mut Context<Self>| {
                    if llama::is_program(&path) {
                        this.config.translate.program = Some(path);
                    } else {
                        this.fail(tr!("translate.wrong_program"), cx);
                    }
                };
                this.choose_path(false, set, cx);
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::field_title(tr!("translate.model")).pt_0())
            .children(rows)
            .child(ui::field_title(tr!("translate.folder")))
            .child(place(
                Some(dir.display().to_string()),
                vec![change.into_any_element()],
            ))
            .child(ui::field_title("llama-server"))
            .child(place(
                program,
                vec![page.into_any_element(), pick.into_any_element()],
            ))
            .child(
                div().pt_4().child(
                    Checkbox::new("translate-auto")
                        .small()
                        .label(tr!("translate.auto"))
                        .checked(self.config.translate.auto)
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            this.config.translate.auto = *on;
                            this.config.save();
                            cx.notify();
                        })),
                ),
            )
            // PLaMoの利用条件で、使っていることを示す必要がある
            .children((found.family == Some(Family::Plamo)).then(|| {
                div()
                    .pt_3()
                    .text_xs()
                    .text_color(muted)
                    .child("Built with PLaMo")
            }))
    }
}
