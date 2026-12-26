//! 手元で動かすモデルの一覧と入手、`llama-server` の場所。設定画面の「AI」と「翻訳」で使う。

use super::*;
use crate::llama::{self, Found};
use papermagi_core::download::{Kind as Use, MODELS};

/// ダウンロード中のモデル。
pub(super) struct Download {
    done: u64,
    _running: Running,
}

pub(super) fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

impl Workspace {
    /// 端末にあるモデルと `llama-server` を調べる。
    pub(super) fn check_models(&mut self, cx: &mut Context<Self>) {
        let places = llama::Places::new(&self.config);
        self.run(
            async move { llama::find(&places) },
            |this, found, _| {
                if let Some(Modal::Settings { found: slot, .. }) = &mut this.modal {
                    *slot = Some(found);
                }
            },
            cx,
        );
    }

    fn save_models(&mut self, cx: &mut Context<Self>) {
        self.config.save();
        self.check_models(cx);
    }

    fn use_model(&mut self, kind: Use, path: PathBuf) {
        match kind {
            Use::Translate(_) => self.config.translate.model = Some(path),
            Use::Chat => self.config.ai.local_model = Some(path),
        }
    }

    pub(super) fn download_model(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.downloads.contains_key(&i) {
            return;
        }
        let places = llama::Places::new(&self.config);
        let dir = places.models(MODELS[i].kind).to_owned();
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
                        this.use_model(MODELS[i].kind, path);
                        this.say(tr!("translate.downloaded", name = MODELS[i].name), cx);
                        this.save_models(cx);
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
                    this.save_models(cx);
                });
            }
        })
        .detach();
    }

    /// モデルの一覧、保存先、`llama-server` の場所。`chat` なら質問用、そうでなければ翻訳用。
    pub(super) fn render_models(
        &self,
        chat: bool,
        found: Option<&Found>,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let none = Found::default();
        let checked = found.is_some();
        let found = found.unwrap_or(&none);
        let used = if chat {
            found.chat(self.config.ai.local_model.as_ref())
        } else {
            let chosen = self.config.translate.model.as_ref();
            found.translator(chosen).map(|(p, _)| p)
        };
        let wanted = |kind: Use| (kind == Use::Chat) == chat;
        let models: Vec<_> = found.models.iter().filter(|m| wanted(m.1)).collect();
        let row = |id: SharedString,
                   name: SharedString,
                   notes: Vec<SharedString>,
                   path: Option<PathBuf>,
                   cx: &App| {
            let on = path.is_some() && used == path;
            ui::choice_row(id, on, cx)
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
        let choose = |kind: Use, path: PathBuf| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.use_model(kind, path.clone());
                this.save_models(cx);
            })
        };
        let mut rows = vec![];
        for (i, m) in MODELS.iter().enumerate().filter(|(_, m)| wanted(m.kind)) {
            let path = models.iter().find(|x| m.is(&x.0)).map(|x| x.0.clone());
            let agreement = matches!(m.kind, Use::Translate(f) if f.needs_agreement());
            let mut notes = vec![size_text(m.size).into()];
            // 使える条件がモデルによって違うのは、翻訳だけ
            notes.extend((!agreement && !chat).then(|| tr!("translate.commercial")));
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
                base.on_click(choose(m.kind, path))
            } else if checked {
                let get = move |this: &mut Self, cx: &mut Context<Self>| {
                    if !agreement || this.config.translate.license {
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
        for (path, kind) in models {
            if !MODELS.iter().any(|m| m.is(path)) {
                let name: SharedString = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into();
                let base = row(name.clone(), name, vec![], Some(path.clone()), cx);
                rows.push(base.on_click(choose(*kind, path.clone())));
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
        let dir = if chat {
            &self.config.ai.models_dir
        } else {
            &self.config.translate.models_dir
        };
        let dir = llama::folder(dir);
        let change = button("models-dir", tr!("translate.change"), Kind::Quiet).on_click(
            cx.listener(move |this, _, _, cx| {
                let set = move |this: &mut Self, path, _: &mut Context<Self>| {
                    if chat {
                        this.config.ai.models_dir = Some(path);
                    } else {
                        this.config.translate.models_dir = Some(path);
                    }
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
            .child(ui::field_title(tr!("ai.model")).pt_0())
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
    }
}
