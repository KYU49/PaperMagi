//! Mendeley Desktopからの取り込み。内容の数を見せてから始める。

use super::{models::size_text, *};
use gpui_component::{Disableable, checkbox::Checkbox};
use papermagi_core::mendeley::{self, Contents, Summary};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct MendeleyDialog {
    /// 読めなければ、その理由。
    found: Result<(Contents, Summary), SharedString>,
    unread_later: bool,
}

/// PDFを追加している間の状態。
pub(super) struct Importing {
    done: usize,
    total: usize,
    stop: Arc<AtomicBool>,
}

impl Workspace {
    /// `path` は選んだフォルダ。`None` なら、いつもの場所を探す。
    pub(super) fn open_mendeley(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.session.is_none() || self.mendeley.is_some() {
            return;
        }
        self.say(tr!("mendeley.reading"), cx);
        self.run(
            async move {
                let path = path.or_else(mendeley::find);
                let path = path.ok_or_else(|| t!("mendeley.not_found").into_owned())?;
                let contents = mendeley::open(&path).map_err(|e| e.to_string())?;
                let summary = contents.summary();
                Ok::<_, String>((contents, summary))
            },
            |this, found, _| {
                this.status = None;
                this.modal = Some(Modal::Mendeley(MendeleyDialog {
                    found: found.map_err(Into::into),
                    unread_later: false,
                }));
            },
            cx,
        );
    }

    fn choose_mendeley(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("mendeley.choose_prompt")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(p) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| this.open_mendeley(Some(p), cx));
            }
        })
        .detach();
    }

    /// 論文を全部登録してから、PDFを1件分ずつ追加する。
    fn import_mendeley(&mut self, cx: &mut Context<Self>) {
        let (Some(s), Some(Modal::Mendeley(d))) = (self.session.clone(), self.modal.take()) else {
            return;
        };
        let Ok((contents, summary)) = d.found else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.mendeley = Some(Importing {
            done: 0,
            total: 0,
            stop: stop.clone(),
        });
        let (tx, mut rx) = tokio::sync::watch::channel((0, 0));
        cx.spawn(async move |this, cx| {
            let mut listed = false;
            while rx.changed().await.is_ok() {
                let (done, total) = *rx.borrow_and_update();
                let _ = this.update(cx, |this, cx| {
                    if let Some(m) = &mut this.mendeley {
                        (m.done, m.total) = (done, total);
                    }
                    // 論文の登録が終わったら、PDFを待たずに一覧に出す
                    if !std::mem::replace(&mut listed, true) {
                        this.reload(cx);
                    }
                    cx.notify();
                });
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
        })
        .detach();
        let missing = summary.missing_files;
        self.run(
            async move {
                let r = s.library.import_mendeley(contents, d.unread_later).await?;
                let (n, total) = (r.added + r.known, r.files.len());
                let _ = tx.send((0, total));
                let mut problems = vec![];
                for (i, p) in r.files.iter().enumerate() {
                    if stop.load(Ordering::Relaxed) {
                        return Ok((None, problems));
                    }
                    match s.library.attach_mendeley(p).await {
                        Ok((_, failed)) => problems.extend(failed),
                        Err(e) => problems.push(e.to_string()),
                    }
                    let _ = tx.send((i + 1, total));
                }
                Ok::<_, papermagi_core::Error>((Some(n), problems))
            },
            move |this, result, cx| {
                this.mendeley = None;
                match result {
                    Ok((n, problems)) => {
                        let mut parts = vec![match n {
                            Some(n) => tr!("mendeley.done", n = n),
                            None => tr!("mendeley.stopped"),
                        }];
                        if missing > 0 && n.is_some() {
                            parts.push(tr!("references.pdf_missing", n = missing));
                        }
                        if let Some(p) = problems.first() {
                            parts.push(tr!("import.failed", n = problems.len(), detail = p));
                        }
                        let text = parts.join(" / ");
                        if parts.len() > 1 {
                            this.fail(text, cx);
                        } else {
                            this.say(text, cx);
                        }
                    }
                    Err(e) => this.fail(e, cx),
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 取り込んでいる間、画面の下に出す知らせ。
    pub(super) fn render_importing(&self, cx: &mut Context<Self>) -> Option<Div> {
        let m = self.mendeley.as_ref()?;
        let text = if m.total == 0 {
            tr!("common.working")
        } else {
            tr!("references.pdf_running", i = m.done, n = m.total)
        };
        let stopping = m.stop.load(Ordering::Relaxed);
        let stop = button("stop-mendeley", tr!("mendeley.stop"), Kind::Quiet)
            .disabled(stopping)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = &this.mendeley {
                    m.stop.store(true, Ordering::Relaxed);
                }
                cx.notify();
            }));
        Some(
            ui::popup(cx)
                .pl_3()
                .flex()
                .items_center()
                .gap_2()
                .child(text)
                .child(stop),
        )
    }

    pub(super) fn render_mendeley(&self, d: &MendeleyDialog, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let choose = button("mendeley-choose", tr!("mendeley.choose"), Kind::Quiet)
            .on_click(cx.listener(|this, _, _, cx| this.choose_mendeley(cx)));
        let buttons = div().flex().items_center().gap_2().pt_4().child(choose);
        let s = match &d.found {
            Ok((_, s)) => s,
            Err(e) => return div().child(e.clone()).child(buttons),
        };
        let row = |name: SharedString, value: String| {
            div()
                .flex()
                .justify_between()
                .child(div().text_color(muted).child(name))
                .child(value)
        };
        let mut rows = vec![
            row(tr!("mendeley.papers"), s.papers.to_string()),
            row(
                tr!("mendeley.pdfs"),
                format!("{} ({})", s.pdfs, size_text(s.bytes)),
            ),
            row(tr!("mendeley.highlights"), s.highlights.to_string()),
            row(tr!("mendeley.comments"), s.comments.to_string()),
            row(tr!("paper.memo"), s.memos.to_string()),
            row(tr!("mendeley.folders"), s.folders.to_string()),
        ];
        for (name, n) in [
            (tr!("mendeley.missing"), s.missing_files),
            (tr!("mendeley.attachments"), s.attachments),
        ] {
            if n > 0 {
                rows.push(row(name, n.to_string()));
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(rows)
            .when(s.unread > 0, |x| {
                let label = tr!("mendeley.read_later", n = s.unread);
                x.child(
                    div().pt_3().child(
                        Checkbox::new("unread-later")
                            .label(label)
                            .checked(d.unread_later)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                if let Some(Modal::Mendeley(d)) = &mut this.modal {
                                    d.unread_later = *on;
                                    cx.notify();
                                }
                            })),
                    ),
                )
            })
            .child(
                buttons.child(div().flex_1()).child(
                    button("mendeley-start", tr!("mendeley.start"), Kind::Primary)
                        .on_click(cx.listener(|this, _, _, cx| this.import_mendeley(cx))),
                ),
            )
    }
}
