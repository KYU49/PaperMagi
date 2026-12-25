//! 設定画面の「翻訳」と、翻訳モデルの利用条件。

use super::*;
use crate::llama::Found;
use gpui_component::{Sizable, checkbox::Checkbox};
use papermagi_core::download::{Family, LICENSE_URL};

/// 利用条件に同意した後にすること。
#[derive(Clone)]
pub(super) enum AfterLicense {
    Translate(Vec<translate::Job>),
    /// `MODELS` の番号。
    Download(usize),
}

impl Workspace {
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
            AfterLicense::Translate(jobs) => {
                if jobs.iter().any(translate::Job::is_title) {
                    self.config.titles_translated = true;
                    self.config.save();
                }
                self.enqueue(jobs, Some(window.window_handle()), cx)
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

    pub(super) fn render_translate_settings(
        &self,
        found: Option<&Found>,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let chosen = self.config.translate.model.as_ref();
        let used = found.and_then(|f| f.translator(chosen));
        div()
            .child(self.render_models(false, found, cx))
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
            .children(used.is_some_and(|(_, f)| f == Family::Plamo).then(|| {
                div()
                    .pt_3()
                    .text_xs()
                    .text_color(muted)
                    .child("Built with PLaMo")
            }))
    }
}
