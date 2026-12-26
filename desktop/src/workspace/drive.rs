//! Google Driveに接続する手順と、ログイン。

use super::*;
use crate::config::{DriveDraft, DriveLibrary};
use gpui_component::{Disableable, Sizable, checkbox::Checkbox, input::Input};
use papermagi_app::drive::{self, NativeDrive};
use papermagi_core::{
    drive::{DriveSettings, check_client_id},
    storage::drive::{DriveFolder, FOLDER_NAME, default_folder, find_libraries},
};

const CONSOLE: &str = "https://console.cloud.google.com";
const STEPS: usize = 4;

pub(super) struct DriveWizard {
    draft: DriveDraft,
    client_id: Entity<InputState>,
    secret: Entity<InputState>,
    /// ブラウザでのログインを待っている。
    waiting: Option<Running>,
    busy: bool,
    /// ライブラリが複数あるとき、どれを使うか選ぶ。
    folders: Option<Vec<DriveFolder>>,
    error: Option<SharedString>,
    _subscription: Subscription,
}

impl Workspace {
    fn wizard(&mut self) -> Option<&mut DriveWizard> {
        match &mut self.modal {
            Some(Modal::Drive(w)) => Some(w),
            _ => None,
        }
    }

    pub(super) fn open_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.config.drive_draft.clone().unwrap_or_else(|| {
            let last = self.config.drive.as_ref();
            DriveDraft {
                client_id: last.map(|d| d.client_id.clone()).unwrap_or_default(),
                ..Default::default()
            }
        });
        let id = draft.client_id.clone();
        let client_id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("xxxx.apps.googleusercontent.com")
                .default_value(id.clone())
        });
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subscription = cx.subscribe(&client_id, |this, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let id = input.read(cx).value().to_string();
                this.edit_draft(|d| d.client_id = id, cx);
            }
        });
        // 前に入力したものがあれば、もう一度入力しなくてよい
        let (handle, input) = (window.window_handle(), secret.clone());
        self.run(
            async move { drive::has_secret(&id).await },
            move |_, saved, cx| {
                if saved {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            input.update(cx, |i, cx| {
                                i.set_placeholder(tr!("ai.key_saved"), window, cx);
                            });
                        });
                    });
                }
            },
            cx,
        );
        self.modal = Some(Modal::Drive(Box::new(DriveWizard {
            draft,
            client_id,
            secret,
            waiting: None,
            busy: false,
            folders: None,
            error: None,
            _subscription: subscription,
        })));
        cx.notify();
    }

    fn edit_draft(&mut self, f: impl FnOnce(&mut DriveDraft), cx: &mut Context<Self>) {
        let Some(w) = self.wizard() else { return };
        f(&mut w.draft);
        let draft = w.draft.clone();
        self.config.drive_draft = Some(draft);
        self.config.save();
        cx.notify();
    }

    /// ブラウザでログインする。戻り値を捨てると、待つのをやめる。
    fn log_in(
        &self,
        client_id: String,
        secret: Option<String>,
        then: impl FnOnce(&mut Self, papermagi_core::Result<()>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Running {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = self.runtime.spawn(drive::log_in(client_id, secret, tx));
        let abort = task.abort_handle();
        let _task = cx.spawn(async move |this, cx| {
            if let Ok(url) = rx.await {
                let _ = this.update(cx, |this, cx| open_browser(url, &this.runtime, cx));
            }
            let Ok(result) = task.await else { return };
            let _ = this.update(cx, |this, cx| {
                then(this, result, cx);
                cx.notify();
            });
        });
        Running { abort, _task }
    }

    /// 手順の最後のログイン。
    fn log_in_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.wizard() else { return };
        w.error = None;
        let (input, secret) = (w.client_id.clone(), w.secret.clone());
        let id = match check_client_id(&input.read(cx).value()) {
            Ok(id) => id,
            Err(e) => {
                self.wizard_failed(&e, cx);
                return;
            }
        };
        let secret = secret.read(cx).value().trim().to_owned();
        let secret = Some(secret).filter(|s| !s.is_empty());
        let next = id.clone();
        let waiting = self.log_in(
            id,
            secret,
            move |this, result, cx| {
                if let Some(w) = this.wizard() {
                    w.waiting = None;
                }
                match result {
                    Ok(()) => this.find_folders(next, false, cx),
                    Err(e) => this.wizard_failed(&e, cx),
                }
                cx.activate(true);
            },
            cx,
        );
        if let Some(w) = self.wizard() {
            w.waiting = Some(waiting);
        }
        cx.notify();
    }

    fn wizard_failed(&mut self, e: &papermagi_core::Error, cx: &mut Context<Self>) {
        if let Some(w) = self.wizard() {
            w.busy = false;
            w.error = Some(e.to_string().into());
        }
        cx.notify();
    }

    /// ライブラリを探す。1つもなければ作り、1つだけなら開く。`create` なら、必ず作る。
    fn find_folders(&mut self, client_id: String, create: bool, cx: &mut Context<Self>) {
        let Some(w) = self.wizard() else { return };
        w.busy = true;
        w.error = None;
        let id = client_id.clone();
        self.run(
            async move {
                let client = NativeDrive::new(&id)?;
                let mut found = vec![];
                if !create {
                    found = find_libraries(client.clone()).await?;
                }
                if found.is_empty() {
                    found.push(default_folder(client).await?);
                }
                Ok::<_, papermagi_core::Error>(found)
            },
            move |this, result, cx| {
                let Some(w) = this.wizard() else { return };
                w.busy = false;
                match result {
                    Ok(mut found) if found.len() == 1 => {
                        let folder = found.remove(0);
                        this.open_drive(DriveLibrary { client_id, folder }, false, cx);
                    }
                    Ok(found) => w.folders = Some(found),
                    Err(e) => this.wizard_failed(&e, cx),
                }
            },
            cx,
        );
    }

    /// 前に使ったGoogle Driveのフォルダ。今開いていれば `None`。
    pub(super) fn other_drive(&self) -> Option<DriveLibrary> {
        let open = self.session.as_ref().is_some_and(|s| s.drive.is_some());
        self.config.drive.clone().filter(|_| !open)
    }

    /// `ask` なら、ログインが切れているときにログインする。
    pub(super) fn open_drive(&mut self, library: DriveLibrary, ask: bool, cx: &mut Context<Self>) {
        let client = match NativeDrive::new(&library.client_id) {
            Ok(c) => c,
            Err(e) => return self.fail(e, cx),
        };
        let (pdf, runtime) = (self.pdf.clone(), self.runtime.clone());
        let (l, c) = (library.clone(), client.clone());
        self.start_opening(cx);
        self.run(
            async move { Session::open_drive(&l, c, pdf, runtime).await },
            move |this, result, cx| match result {
                Ok(session) => {
                    this.config.drive = Some(library);
                    this.config.last_drive = true;
                    this.config.drive_draft = None;
                    if this.wizard().is_some() {
                        this.modal = None;
                    }
                    this.opened(session, cx);
                }
                Err(_) if ask && client.signed_out() => {
                    this.opening = false;
                    let id = library.client_id.clone();
                    let waiting = this.log_in(
                        id,
                        None,
                        move |this, result, cx| {
                            this.signing_in = None;
                            match result {
                                Ok(()) => this.open_drive(library, false, cx),
                                Err(e) => this.fail(e, cx),
                            }
                        },
                        cx,
                    );
                    this.signing_in = Some(waiting);
                }
                Err(e) => {
                    // 手順の画面で開けなかったときは、その場に出す
                    if this.wizard().is_some() {
                        this.opening = false;
                        this.wizard_failed(&e, cx);
                    } else {
                        this.fail(tr!("folder.open_failed", detail = e), cx);
                    }
                }
            },
            cx,
        );
    }

    /// ログインが切れたGoogle Driveを開いている。
    pub(super) fn signed_out(&self) -> bool {
        let drive = self.session.as_ref().and_then(|s| s.drive.as_ref());
        drive.is_some_and(|d| d.signed_out())
    }

    /// ログインが切れた後に、開いている論文はそのままで、ログインし直す。
    fn sign_in_again(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.config.drive.clone() else {
            return;
        };
        let waiting = self.log_in(
            library.client_id,
            None,
            |this, result, cx| {
                this.signing_in = None;
                match result {
                    Ok(()) => {
                        if let Some(d) = this.session.as_ref().and_then(|s| s.drive.as_ref()) {
                            d.signed_in();
                        }
                        this.sync(cx);
                    }
                    Err(e) => this.fail(e, cx),
                }
            },
            cx,
        );
        self.signing_in = Some(waiting);
        cx.notify();
    }

    /// Google Driveからログアウトして、開いているものを閉じる。
    pub(super) fn log_out(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.config.drive.clone() else {
            return;
        };
        self.modal = None;
        self.stop_jobs(cx);
        self.close_all_tabs(cx);
        self.stop_loading();
        self.session = None;
        self.run(
            async move { drive::log_out(&library.client_id).await },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
            },
            cx,
        );
    }

    /// ほかの端末で使うための設定。秘密の値は入れない。
    pub(super) fn export_drive(&mut self, cx: &mut Context<Self>) {
        let Some(library) = &self.config.drive else {
            return;
        };
        let settings = DriveSettings {
            desktop_client_id: library.client_id.clone(),
            ..Default::default()
        };
        let folder = std::env::home_dir().unwrap_or_default();
        let rx = cx.prompt_for_new_path(&folder, Some("papermagi-drive.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.run(
                        async move { tokio::fs::write(&path, settings.export()).await },
                        |this, result, cx| {
                            if let Err(e) = result {
                                this.fail(e, cx);
                            }
                        },
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn import_drive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("drive.import")),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let read = cx.background_spawn(async move { std::fs::read(path) });
            let settings = match read.await {
                Ok(data) => DriveSettings::import(&data),
                Err(_) => Err(DriveSettings::missing()),
            };
            let _ = this.update_in(cx, |this, window, cx| match settings {
                Ok(s) if !s.desktop_client_id.is_empty() => {
                    let Some(w) = this.wizard() else { return };
                    w.error = None;
                    let input = w.client_id.clone();
                    input.update(cx, |i, cx| {
                        i.set_value(s.desktop_client_id.clone(), window, cx);
                    });
                    this.edit_draft(
                        |d| {
                            d.step = STEPS - 1;
                            d.client_id = s.desktop_client_id;
                        },
                        cx,
                    );
                }
                Ok(_) => this.wizard_failed(&DriveSettings::missing(), cx),
                Err(e) => this.wizard_failed(&e, cx),
            });
        })
        .detach();
    }

    // ---- 描画 ----

    pub(super) fn render_drive(&self, w: &DriveWizard, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (danger, line) = (theme.danger, theme.border);
        let error = div()
            .min_h(px(40.))
            .text_color(danger)
            .children(w.error.clone());
        let buttons = div().flex().items_center().gap_2().pt_1();
        let page = div().flex().flex_col().gap_2();
        if let Some(folders) = &w.folders {
            let exists = folders.iter().any(|f| f.name == FOLDER_NAME);
            return page
                .child(tr!("drive.choose"))
                .child(
                    div()
                        .id("drive-folders")
                        .h_auto()
                        .max_h(px(320.))
                        .pr_4()
                        .overflow_y_scrollbar()
                        .children(folders.iter().enumerate().map(|(i, f)| {
                            let folder = f.clone();
                            ui::choice_row(i, false, cx)
                                .px_2()
                                .child(div().truncate().child(f.name.clone()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(w) = this.wizard() else { return };
                                    let client_id = w.draft.client_id.trim().to_owned();
                                    let folder = folder.clone();
                                    this.open_drive(DriveLibrary { client_id, folder }, false, cx);
                                }))
                        })),
                )
                .child(error)
                .when(!exists, |d| {
                    d.child(
                        buttons.justify_end().child(
                            button("drive-create", tr!("drive.create"), Kind::Quiet)
                                .disabled(w.busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(w) = this.wizard() else { return };
                                    let id = w.draft.client_id.trim().to_owned();
                                    this.find_folders(id, true, cx);
                                })),
                        ),
                    )
                });
        }
        let step = w.draft.step.min(STEPS - 1);
        let labels = [
            tr!("drive.step_project"),
            tr!("drive.step_consent"),
            tr!("drive.step_client"),
            tr!("drive.step_login"),
        ];
        let tabs = labels.into_iter().enumerate().map(|(i, label)| {
            let label = format!("{}. {label}", i + 1);
            ui::switch(("drive-step", i), label, i == step, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_draft(|d| d.step = i, cx)))
        });
        let task = |id: &'static str, text: SharedString| {
            Checkbox::new(id)
                .small()
                .label(text)
                .checked(w.draft.done.iter().any(|d| d == id))
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    let on = *on;
                    this.edit_draft(
                        |d| {
                            d.done.retain(|x| x != id);
                            if on {
                                d.done.push(id.into());
                            }
                        },
                        cx,
                    );
                }))
        };
        let link = |id, label, path: &str| ui::link(id, label, format!("{CONSOLE}{path}"), cx);
        let notice = |text: SharedString| {
            let paper = cx.theme().group_box;
            div().px_3().py_2().rounded(px(6.)).bg(paper).child(text)
        };
        let field = |input: &Entity<InputState>| ime::field(input, Input::new(input).small());
        let body = div().flex().flex_col().gap_2().h(px(250.)).pt_2();
        let body = match step {
            0 => body
                .child(link(
                    "drive-project",
                    tr!("drive.project_open"),
                    "/projectcreate",
                ))
                .child(task("project", tr!("drive.project_make")))
                .child(link(
                    "drive-api",
                    tr!("drive.api_open"),
                    "/apis/library/drive.googleapis.com",
                ))
                .child(task("api", tr!("drive.api_enable"))),
            1 => body
                .child(link(
                    "drive-consent",
                    tr!("drive.consent_open"),
                    "/auth/overview",
                ))
                .child(task("external", tr!("drive.consent_external")))
                .child(task("publish", tr!("drive.consent_publish")))
                .child(notice(tr!("drive.consent_note"))),
            2 => body
                .child(link(
                    "drive-client",
                    tr!("drive.client_open"),
                    "/auth/clients/create",
                ))
                .child(task("desktop", tr!("drive.client_desktop")))
                .child(task("keep", tr!("drive.client_keep"))),
            _ => body
                .child(ui::field_title(tr!("drive.client_id")).pt_0())
                .child(field(&w.client_id))
                .child(ui::field_title(tr!("drive.client_secret")))
                .child(field(&w.secret))
                .child(notice(tr!("drive.warning")).mt_2()),
        };
        let buttons = if w.waiting.is_some() {
            buttons
                .child(div().flex_1().child(tr!("drive.waiting")))
                .child(
                    button("drive-cancel", tr!("common.cancel"), Kind::Quiet).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.wizard() {
                                w.waiting = None;
                            }
                            cx.notify();
                        }),
                    ),
                )
        } else {
            let go = |id, label, to: usize, kind| {
                button(id, label, kind).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_draft(|d| d.step = to, cx);
                }))
            };
            let next = if step + 1 < STEPS {
                go("drive-next", tr!("drive.next"), step + 1, Kind::Primary)
            } else {
                let label = if w.busy {
                    tr!("common.working")
                } else {
                    tr!("drive.google")
                };
                button("drive-login", label, Kind::Primary)
                    .disabled(w.busy || w.draft.client_id.trim().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.log_in_wizard(cx)))
            };
            let back = go(
                "drive-back",
                tr!("drive.back"),
                step.saturating_sub(1),
                Kind::Quiet,
            );
            buttons
                .child(
                    button("drive-import", tr!("drive.import"), Kind::Quiet)
                        .on_click(cx.listener(|this, _, window, cx| this.import_drive(window, cx))),
                )
                .child(div().flex_1())
                .child(back.disabled(step == 0))
                .child(next)
        };
        page.child(
            div()
                .pb_1()
                .border_b_1()
                .border_color(line)
                .child(div().flex().ml(px(-10.)).children(tabs)),
        )
        .child(body)
        .child(error)
        .child(buttons)
    }

    /// 設定画面の「Google Drive」。
    pub(super) fn render_drive_settings(&self, cx: &mut Context<Self>) -> Div {
        let open = self.session.as_ref().is_some_and(|s| s.drive.is_some());
        div()
            .flex()
            .ml(px(-8.))
            .when(open, |d| {
                d.child(
                    button("drive-export", tr!("drive.export"), Kind::Quiet)
                        .on_click(cx.listener(|this, _, _, cx| this.export_drive(cx))),
                )
                .child(
                    button("drive-log-out", tr!("drive.sign_out"), Kind::Quiet)
                        .on_click(cx.listener(|this, _, _, cx| this.log_out(cx))),
                )
            })
            .child(self.connect_button(Kind::Quiet, cx))
    }

    pub(super) fn connect_button(
        &self,
        kind: Kind,
        cx: &mut Context<Self>,
    ) -> gpui_component::button::Button {
        button("drive-connect", tr!("drive.connect"), kind)
            .on_click(cx.listener(|this, _, window, cx| this.open_wizard(window, cx)))
    }

    /// 開いているフォルダの場所。左下のボタンの説明に出す。
    pub(super) fn library_place(&self) -> SharedString {
        let Some(session) = &self.session else {
            return tr!("folder.choose");
        };
        if session.drive.is_none() {
            let path = self.config.library.as_ref();
            return path.map_or_else(Default::default, |p| p.display().to_string().into());
        }
        let name = self.config.drive.as_ref().map(|d| d.folder.name.as_str());
        format!("{}: {}", tr!("drive.title"), name.unwrap_or_default()).into()
    }

    /// 左下のボタンで開く、保存先のメニュー。
    pub(super) fn render_library_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.library_menu?;
        let menu = ui::popup(cx)
            .child(
                ui::menu_item("other-folder", tr!("folder.other"), cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.library_menu = None;
                        this.choose_folder(cx);
                    },
                )),
            )
            .children(self.other_drive().map(|library| {
                let label = tr!("drive.open", name = library.folder.name);
                ui::menu_item("other-drive", label, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.library_menu = None;
                        this.open_drive(library.clone(), true, cx);
                    },
                ))
            }))
            .child(
                ui::menu_item("connect", tr!("drive.connect"), cx).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.library_menu = None;
                        this.open_wizard(window, cx);
                    },
                )),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.library_menu = None;
                cx.notify();
            }));
        Some(ui::menu_at(at, menu))
    }

    /// ログインが切れているか、ログインを待っているときの知らせ。
    pub(super) fn render_login_status(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.modal.is_some() {
            return None;
        }
        let (text, action) = if self.signing_in.is_some() {
            let cancel = button("login-cancel", tr!("common.cancel"), Kind::Quiet).on_click(
                cx.listener(|this, _, _, cx| {
                    this.signing_in = None;
                    cx.notify();
                }),
            );
            (tr!("drive.waiting"), cancel)
        } else if self.signed_out() {
            let login = button("login", tr!("drive.sign_in"), Kind::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.sign_in_again(cx)));
            (t!("drive_error.expired").into_owned().into(), login)
        } else {
            return None;
        };
        Some(
            ui::popup(cx)
                .max_w(px(720.))
                .pl_3()
                .flex()
                .items_center()
                .gap_2()
                .child(text)
                .child(action),
        )
    }
}

/// ログインの画面を既定のブラウザで開く。模擬のGoogleで試すときは、画面を出さずに済ませる。
fn open_browser(url: String, runtime: &tokio::runtime::Handle, cx: &gpui::App) {
    if drive::fake_google().is_some() {
        runtime.spawn(reqwest::get(url));
    } else {
        cx.open_url(&url);
    }
}
