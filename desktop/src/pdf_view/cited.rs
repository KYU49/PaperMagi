//! 引用文献を押したときに出す、文献情報。本文は動かさない。

use super::{PdfEvent, PdfView};
use crate::ui::{self, Kind};
use gpui::{prelude::*, *};
use gpui_component::{ActiveTheme, Disableable, scroll::ScrollableElement as _};
use papermagi_core::{
    Error,
    cited::{Cited, search_url},
    metadata::HttpClient,
    model::{Biblio, Paper},
};
use std::collections::HashMap;
use uuid::Uuid;

const WIDTH: f32 = 380.0;
const ABSTRACT_HEIGHT: f32 = 220.0;

#[derive(Default)]
pub(super) struct Citations {
    /// 開いているもの（一覧での順番）。
    open: Option<usize>,
    found: HashMap<usize, Cited>,
    error: Option<SharedString>,
    task: Option<Task<()>>,
}

impl PdfView {
    pub(super) fn open_cited(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(text) = self.references.as_ref().and_then(|r| r.get(i)) else {
            return;
        };
        let (session, text) = (self.session.clone(), text.text.clone());
        let known = self.cited.found.get(&i).and_then(|c| c.biblio.clone());
        let task = self.session.spawn(async move {
            let http = session.http.as_ref().map(|h| h as &dyn HttpClient);
            let http = http.ok_or_else(|| Error::Http(String::new()))?;
            session.library.find_cited(http, &text, known).await
        });
        self.cited.open = Some(i);
        self.cited.error = None;
        self.cited.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(found)) => {
                        this.cited.found.insert(i, found);
                    }
                    Ok(Err(e)) => this.cited.error = Some(e.to_string().into()),
                    Err(e) => this.cited.error = Some(e.to_string().into()),
                }
                this.cited.task = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// 取り込み済みの論文 `id` の抄録を訳したので、出していれば読み直す。
    pub fn reload_cited(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(i) = self.cited.open else {
            return;
        };
        let paper = self.cited.found.get(&i).and_then(|c| c.paper.as_ref());
        if paper.is_some_and(|p| p.id == id) {
            self.open_cited(i, cx);
        }
    }

    /// 開いていたら閉じる。
    pub fn close_cited(&mut self, cx: &mut Context<Self>) -> bool {
        self.cited.task = None;
        let open = self.cited.open.take().is_some();
        cx.notify();
        open
    }

    /// 一覧の行の右に出す。
    pub(super) fn render_cited(
        &self,
        i: usize,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.cited.open.filter(|open| *open == i)?;
        let muted = cx.theme().muted_foreground;
        let found = self.cited.found.get(&i);
        let biblio = found.and_then(|c| c.biblio.as_ref());
        let title = biblio.map(|b| b.title.clone()).filter(|t| !t.is_empty());
        let owned = found.and_then(|c| c.paper.as_ref());
        let mut body = div().flex().flex_col().gap_1();
        body = match title {
            Some(title) => body.child(div().font_weight(FontWeight::BOLD).child(title)),
            None => body.child(text.to_owned()),
        };
        if let Some(b) = biblio {
            let mut source = b.journal_line();
            if let Some(d) = b.issued {
                source.push_str(&format!(" ({})", d.year));
            }
            body = body
                .child(div().line_clamp(3).text_ellipsis().child(b.author_names()))
                .child(div().text_color(muted).child(source))
                .children(self.render_cited_abstract(b, owned.map(|p| &**p), cx));
        } else {
            let state = match &self.cited.error {
                Some(e) => e.clone(),
                None if found.is_some() => tr!("reader.cited_none"),
                None => tr!("reader.cited_loading"),
            };
            body = body.child(div().text_color(muted).child(state));
        }
        let (label, url) = match found.and_then(Cited::url) {
            Some(url) => (tr!("reader.open_in_browser"), url),
            None => (tr!("reader.search_scholar"), search_url(text)),
        };
        let kind = if owned.is_some() {
            Kind::Quiet
        } else {
            Kind::Outline
        };
        let browser =
            ui::button("cited-browser", label, kind).on_click(move |_, _, cx| cx.open_url(&url));
        let app = owned.map(|p| {
            let (id, has_pdf) = (p.id, p.active_files().next().is_some());
            ui::button("cited-app", tr!("reader.open_in_app"), Kind::Primary).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.close_cited(cx);
                    cx.emit(PdfEvent::Open { id, has_pdf });
                },
            ))
        });
        let popup = ui::popup(cx)
            .w(px(WIDTH))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_cited(cx);
            }))
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(browser)
                    .children(app),
            );
        let place = div().absolute().top_0().left(relative(1.)).ml(px(14.));
        let popup = anchored().snap_to_window_with_margin(px(8.)).child(popup);
        Some(
            place
                .child(deferred(popup).with_priority(2))
                .into_any_element(),
        )
    }

    fn render_cited_abstract(
        &self,
        b: &Biblio,
        owned: Option<&Paper>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let source = b.abstract_text.clone()?;
        let workspace = self.workspace.upgrade()?;
        let a = workspace.read(cx).abstract_of(owned, &source);
        let paper = owned.map(|p| p.id);
        let action = a.action.map(|label| {
            ui::button("cited-translate", label, Kind::Outline)
                .disabled(a.waiting)
                .on_click(cx.listener(move |_, _, window, cx| {
                    cx.emit(PdfEvent::Abstract {
                        paper,
                        source: source.clone(),
                        translated: a.translated,
                        window: window.window_handle(),
                    })
                }))
        });
        let text = div().id("cited-abstract").max_h(px(ABSTRACT_HEIGHT));
        let text = text.pr_3().child(a.text).overflow_y_scrollbar();
        let head = ui::section(tr!("paper.abstract"), div().children(action));
        Some(div().child(head).child(text))
    }
}
