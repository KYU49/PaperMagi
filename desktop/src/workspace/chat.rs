//! 開いている論文について、AIに質問する欄。

use super::*;
use crate::{ai, llama, pdf_view};
use gpui_component::{
    input::Textarea,
    text::{TextView, TextViewState},
};
use papermagi_core::{
    chat::{self, Delta, Finish, Marked, Message, Role},
    repository::layout,
};
use std::cell::Cell;

/// 回答に使うトークン数。考えてから答えるモデルは、考えた分も使う。
const ANSWER: usize = 8192;
/// 最後の回答から、モデルを止めてメモリを空けるまでの時間。
/// 長く残すと、ほかのアプリがグラフィックメモリを使えない。
const IDLE: Duration = Duration::from_secs(2 * 60);

/// 回答が届き始めるまでの段階。
enum Step {
    Loading,
    Asked,
    Got(Delta),
}

impl Step {
    fn name(&self) -> Option<SharedString> {
        Some(match self {
            Self::Loading => tr!("ai.loading"),
            Self::Asked => tr!("ai.waiting"),
            Self::Got(Delta::Reading(100)) | Self::Got(Delta::Thinking) => tr!("ai.thinking"),
            Self::Got(Delta::Reading(percent)) => tr!("ai.reading", percent = percent),
            Self::Got(Delta::Text(_)) => return None,
        })
    }
}

struct Shown {
    message: Message,
    /// 回答を、Markdownとして表示する部品。
    view: Option<Entity<TextViewState>>,
    /// 表示している長さ。
    length: usize,
}

impl Shown {
    fn new(message: Message, cx: &mut App) -> Self {
        let mut length = 0;
        let view = (message.role == Role::Assistant).then(|| {
            let (text, _) = chat::read_marks(&message.text, true);
            length = text.len();
            cx.new(|cx| TextViewState::markdown(&text, cx))
        });
        Self {
            message,
            view,
            length,
        }
    }

    /// 増えた分を表示に加える。ハイライトの印は見せない。
    fn update(&mut self, finished: bool, cx: &mut App) {
        let Some(view) = &self.view else { return };
        let (text, _) = chat::read_marks(&self.message.text, finished);
        if let Some(new) = text.get(self.length..).filter(|t| !t.is_empty()) {
            view.update(cx, |v, cx| v.push_str(new, cx));
            self.length = text.len();
        }
    }
}

/// 論文1件の会話。
#[derive(Default)]
pub(super) struct Chat {
    messages: Vec<Shown>,
    running: Option<Running>,
    step: Option<SharedString>,
    error: Option<SharedString>,
    scroll: ScrollHandle,
    /// 前に表示したときの位置。
    last: Cell<Pixels>,
    /// 上へ動かして読み返している。
    away: Cell<bool>,
}

impl Chat {
    fn to_save(&self) -> Vec<Message> {
        let messages = self.messages.iter().map(|m| m.message.clone());
        messages.filter(|m| !m.text.is_empty()).collect()
    }

    /// 一番下を表示し続ける。読み返しているときは、回答が届いても動かさない。
    ///
    /// 回答の行数は、文字を加えた後、少し遅れて決まる。そのため、表示のたびに合わせる。
    fn follow(&self) {
        let y = self.scroll.offset().y;
        let rest = self.scroll.max_offset().y + y;
        let last = self.last.replace(y);
        if y > last + px(1.) && rest > px(1.) {
            self.away.set(true);
        } else if y < last - px(1.) && rest < px(40.) {
            self.away.set(false);
        }
        if !self.away.get() {
            self.scroll.scroll_to_bottom();
        }
    }
}

impl Workspace {
    fn reading(&self) -> Option<Uuid> {
        self.active.map(|i| self.tabs[i].paper_id)
    }

    /// 保存してある会話を読み込む。
    pub(super) fn load_chat(&mut self, cx: &mut Context<Self>) {
        let (Some(s), Some(id)) = (self.session.clone(), self.reading()) else {
            return;
        };
        if self.reader_side != ReaderSide::Ai || self.chats.contains_key(&id) {
            return;
        }
        let library = s.id;
        self.run(
            async move { ai::load(library, id) },
            move |this, messages, cx| {
                let same = this.session.as_ref().is_some_and(|s| s.id == library);
                if same && !this.chats.contains_key(&id) {
                    let messages = messages.into_iter().map(|m| Shown::new(m, cx)).collect();
                    let chat = Chat {
                        messages,
                        ..Default::default()
                    };
                    this.chats.insert(id, chat);
                }
            },
            cx,
        );
    }

    fn save_chat(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let (Some(s), Some(chat)) = (self.session.clone(), self.chats.get(&id)) else {
            return;
        };
        let (library, messages, order) = (s.id, chat.to_save(), ai::order());
        self.run(
            async move { ai::save(library, id, order, &messages) },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
            },
            cx,
        );
    }

    /// 入力欄に書いた質問を送る。
    pub(super) fn send_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.chat_input.read(cx).value().trim().to_owned();
        if !question.is_empty() && self.ask(Some(question), cx) {
            self.chat_input
                .update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    /// 質問する。`None` は、答えのなかった質問をもう一度送る。送れたら真を返す。
    fn ask(&mut self, question: Option<String>, cx: &mut Context<Self>) -> bool {
        let (Some(s), Some(id)) = (self.session.clone(), self.reading()) else {
            return false;
        };
        let Some(chat) = self.chats.get_mut(&id).filter(|c| c.running.is_none()) else {
            return false;
        };
        if let Some(text) = question {
            chat.messages
                .push(Shown::new(Message::new(Role::User, text), cx));
        }
        (chat.error, chat.step) = (None, None);
        let messages = chat.to_save();
        let (config, places) = (self.config.ai.clone(), llama::Places::new(&self.config));
        let local = self.chat_server.clone();
        self.chat_idle = None;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let answer = self.runtime.spawn(async move {
            let repo = s.library.repository();
            let paper = repo.paper(id).await?;
            let text = repo.text(&layout::text(id)).await?;
            let instructions = chat::instructions(&paper.biblio, text.as_deref())?;
            let server = if config.local {
                let asked: usize = messages.iter().map(|m| llama::tokens(&m.text)).sum();
                let needed = llama::tokens(&instructions) + asked + ANSWER;
                let _ = tx.send(Step::Loading);
                local.ready(places, config.local_model, needed).await?
            } else {
                ai::ready_server(config).await?
            };
            let _ = tx.send(Step::Asked);
            server
                .ask(&instructions, &messages, |d| {
                    let _ = tx.send(Step::Got(d));
                })
                .await
        });
        let abort = answer.abort_handle();
        let task = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.recv().await {
                // 1文字ずつ描き直さないように、少しためてから反映する
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut text = String::new();
                let mut name = None;
                let mut next = Some(first);
                while let Some(step) = next {
                    name = step.name().or(name);
                    if let Step::Got(Delta::Text(t)) = step {
                        text.push_str(&t);
                    }
                    next = rx.try_recv().ok();
                }
                if name.is_some() {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(chat) = this.chats.get_mut(&id) {
                            chat.step = name;
                            cx.notify();
                        }
                    });
                }
                if !text.is_empty() {
                    let _ = this.update(cx, |this, cx| this.extend_answer(id, &text, cx));
                }
            }
            let result = answer.await;
            let _ = this.update(cx, |this, cx| {
                let answered = matches!(result, Ok(Ok(_)));
                let error = match result {
                    Ok(Ok(Finish::Complete)) => None,
                    Ok(Ok(Finish::Truncated)) => Some(tr!("ai.truncated")),
                    Ok(Err(e)) => Some(e.to_string().into()),
                    Err(e) => Some(tr!("common.failed", detail = e)),
                };
                this.finish_answer(id, error, cx);
                if answered {
                    this.add_marks(id, cx);
                }
            });
        });
        if let Some(chat) = self.chats.get_mut(&id) {
            chat.running = Some(Running { abort, _task: task });
            chat.away.set(false);
        }
        self.save_chat(id, cx);
        cx.notify();
        true
    }

    fn extend_answer(&mut self, id: Uuid, text: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&id) else {
            return;
        };
        if chat.messages.last().is_none_or(|m| m.view.is_none()) {
            let message = Message::new(Role::Assistant, "");
            chat.messages.push(Shown::new(message, cx));
        }
        if let Some(m) = chat.messages.last_mut() {
            m.message.text.push_str(text);
            m.update(false, cx);
        }
        cx.notify();
    }

    /// 頼まれたハイライトを、PDFに付ける。
    fn add_marks(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let (Some(s), Some(chat)) = (self.session.clone(), self.chats.get(&id)) else {
            return;
        };
        let messages = chat.to_save();
        let Some(answer) = messages.last().filter(|m| m.role == Role::Assistant) else {
            return;
        };
        let (shown, marks) = chat::read_marks(&answer.text, true);
        if marks.is_empty() {
            return;
        }
        let answer = answer.text.clone();
        if !chat::asks_to_mark(&messages) {
            // 付けたと答えているのに付けないときだけ、知らせる
            if chat::mentions_marks(&shown) {
                self.set_marked(id, &answer, Marked::default(), cx);
            }
            return;
        }
        let total = marks.len();
        let (find, color) = (s.clone(), self.config.ai.highlight());
        self.run(
            async move { pdf_view::place(&find, id, marks, color).await },
            move |this, result, cx| {
                let mut placed = match result {
                    Ok(p) => p,
                    Err(e) => return this.fail(e, cx),
                };
                let missing = std::mem::take(&mut placed.missing);
                let added = total - missing.len();
                let marked = Marked { added, missing };
                let placed = match this.view_of(id) {
                    Some(v) => v.update(cx, |v, cx| v.add_placed(placed, cx)),
                    None => Err(placed),
                };
                match placed {
                    Ok(()) => this.set_marked(id, &answer, marked, cx),
                    Err(placed) => this.run(
                        async move { pdf_view::add_unseen(&s, id, placed).await },
                        move |this, result, cx| match result {
                            Ok(set) => {
                                if let Some(v) = this.view_of(id) {
                                    let notes = set.annotations.clone();
                                    v.update(cx, |v, cx| v.set_notes(notes, cx));
                                }
                                if let Some(d) = this.detail.as_mut().filter(|d| d.paper.id == id) {
                                    d.notes = set;
                                }
                                this.set_marked(id, &answer, marked, cx);
                            }
                            Err(e) => this.fail(e, cx),
                        },
                        cx,
                    ),
                }
            },
            cx,
        );
    }

    /// ハイライトを付けた結果を、その回答に残す。
    fn set_marked(&mut self, id: Uuid, answer: &str, marked: Marked, cx: &mut Context<Self>) {
        let chat = self.chats.get_mut(&id);
        let message = chat.and_then(|c| {
            let mut messages = c.messages.iter_mut().rev();
            messages.find(|m| m.message.text == answer)
        });
        if let Some(m) = message {
            m.message.marked = Some(marked);
            self.save_chat(id, cx);
            cx.notify();
        }
    }

    fn finish_answer(&mut self, id: Uuid, error: Option<SharedString>, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.get_mut(&id) {
            chat.running = None;
            chat.error = error;
            if let Some(m) = chat.messages.last_mut() {
                m.update(true, cx);
            }
            self.chat_idle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(IDLE).await;
                let _ = this.update(cx, |this, _| this.chat_server.stop());
            }));
            self.save_chat(id, cx);
            cx.notify();
        }
    }

    /// 会話を消す。論文を完全に削除したときにも使う。
    pub(super) fn clear_chats(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let Some(library) = self.session.as_ref().map(|s| s.id) else {
            return;
        };
        for id in &ids {
            self.chats.remove(id);
        }
        let order = ai::order();
        self.run(
            async move {
                ids.iter()
                    .try_for_each(|id| ai::save(library, *id, order, &[]))
            },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
                this.load_chat(cx);
            },
            cx,
        );
    }

    pub(super) fn render_chat(&self, cx: &mut Context<Self>) -> Div {
        let base = div().size_full().flex().flex_col();
        let (Some(id), theme) = (self.reading(), cx.theme()) else {
            return base;
        };
        let Some(chat) = self.chats.get(&id) else {
            return base;
        };
        let (muted, danger, bubble) = (theme.muted_foreground, theme.danger, theme.table_head);
        let running = chat.running.is_some();
        let waiting = running
            && chat
                .messages
                .last()
                .is_none_or(|m| m.message.role == Role::User);
        let config = &self.config.ai;
        let model = if config.local {
            let file = config.local_model.as_ref().and_then(|p| p.file_stem());
            file.unwrap_or_default().to_string_lossy().into_owned()
        } else {
            config.model.clone()
        };
        let model = if model.is_empty() {
            tr!("ai.auto_model")
        } else {
            model.into()
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .px_1()
            .child(
                ui::choice_row("chat-model", false, cx)
                    .min_w_0()
                    .px_2()
                    .text_color(muted)
                    .child(div().truncate().child(model))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(SettingsTab::Ai, window, cx)
                    })),
            )
            .child(div().flex_1())
            .when(!chat.messages.is_empty(), |d| {
                d.child(
                    icon_button("chat-clear", "trash", None, tr!("ai.clear"), cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::ClearChat(id));
                            cx.notify();
                        }),
                    ),
                )
            });
        let messages = chat.messages.iter().enumerate().map(|(i, m)| {
            let Some(view) = &m.view else {
                return div().flex().justify_end().child(
                    div()
                        .max_w(relative(0.9))
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(bubble)
                        .child(m.message.text.clone()),
                );
            };
            let last = i + 1 == chat.messages.len();
            let line = |text: SharedString| div().pt_1().text_color(muted).child(text);
            div()
                .child(TextView::new(view).selectable(true))
                .when_some(m.message.marked.as_ref(), |d, marked| {
                    let (n, missing) = (marked.added, &marked.missing);
                    d.when(n > 0, |d| d.child(line(tr!("ai.marked", n = n))))
                        .when(n == 0 && missing.is_empty(), |d| {
                            d.child(line(tr!("ai.not_marked")))
                        })
                        .when(!missing.is_empty(), |d| {
                            d.child(line(tr!("ai.mark_missing", n = missing.len())))
                                .children(missing.iter().map(|q| line(q.clone().into())))
                        })
                })
                .when(!(running && last), |d| {
                    let (text, _) = chat::read_marks(&m.message.text, true);
                    let text = text.trim().to_owned();
                    d.child(
                        div().flex().child(
                            icon_button(("chat-copy", i), "copy", None, tr!("note.copy"), cx)
                                .ml(px(-5.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                    this.say(tr!("cite.copied"), cx);
                                })),
                        ),
                    )
                })
        });
        chat.follow();
        let suggestions = chat.messages.is_empty().then(|| {
            let list = [
                tr!("ai.ask_summary"),
                tr!("ai.ask_novelty"),
                tr!("ai.ask_method"),
                tr!("ai.ask_limits"),
            ];
            // 行の余白の分だけずらし、文字の左端をそろえる
            div()
                .flex()
                .flex_col()
                .ml(px(-8.))
                .children(list.into_iter().enumerate().map(|(i, text)| {
                    let question = text.to_string();
                    ui::choice_row(("chat-suggestion", i), false, cx)
                        .px_2()
                        .child(text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask(Some(question.clone()), cx);
                        }))
                }))
        });
        let unanswered = chat
            .messages
            .last()
            .is_some_and(|m| m.message.role == Role::User);
        let error = chat
            .error
            .as_ref()
            .map(|e| div().text_color(danger).child(e.clone()));
        let retry =
            (unanswered && !running).then(|| {
                div()
                    .flex()
                    .ml(px(-8.))
                    .gap_2()
                    .child(button("chat-retry", tr!("ai.retry"), Kind::Quiet).on_click(
                        cx.listener(|this, _, _, cx| {
                            let _ = this.ask(None, cx);
                        }),
                    ))
                    .child(
                        button("chat-settings", tr!("ai.open_settings"), Kind::Quiet).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.open_settings(SettingsTab::Ai, window, cx)
                            }),
                        ),
                    )
            });
        let send = if running {
            icon_button("chat-stop", "circle-stop", None, tr!("ai.stop"), cx)
                .on_click(cx.listener(move |this, _, _, cx| this.finish_answer(id, None, cx)))
        } else {
            icon_button("chat-send", "send-horizontal", None, tr!("ai.send"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.send_chat(window, cx)))
        };
        let border = cx.theme().border;
        base.child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("chat-messages")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&chat.scroll)
                            .flex()
                            .flex_col()
                            .gap_3()
                            .px_3()
                            .pb_3()
                            .children(suggestions)
                            .children(messages)
                            .when(waiting, |d| {
                                let step = chat.step.clone().unwrap_or_else(|| tr!("ai.waiting"));
                                d.child(div().text_color(muted).child(step))
                            })
                            .children(error)
                            .children(retry),
                    )
                    .vertical_scrollbar(&chat.scroll),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap_1()
                    .p_2()
                    .border_t_1()
                    .border_color(border)
                    .child(ime::field(
                        &self.chat_input,
                        Textarea::new(&self.chat_input),
                    ))
                    .child(send),
            )
    }
}
