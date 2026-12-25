//! 論文全体のメモの入力欄。保存のボタンはなく、書くと自動で保存する。

use super::*;

/// 入力が止まってから保存するまでの時間。
const DELAY: Duration = Duration::from_millis(1500);

pub(super) struct MemoBox {
    pub input: Entity<TextareaState>,
    window: AnyWindowHandle,
    /// 入力欄に出している論文。
    paper: Option<Uuid>,
    /// 保存してある文章。
    saved: String,
    /// 保存を待っている間だけある。
    waiting: Option<Task<()>>,
    _subscription: Subscription,
}

impl MemoBox {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 16));
        let subscription = cx.subscribe(&input, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Change => {
                this.memo.waiting = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DELAY).await;
                    let _ = this.update(cx, |this, cx| this.save_memo(cx));
                }));
            }
            InputEvent::Blur => this.save_memo(cx),
            _ => {}
        });
        Self {
            input,
            window: window.window_handle(),
            paper: None,
            saved: String::new(),
            waiting: None,
            _subscription: subscription,
        }
    }

    /// まだ保存していない文章。
    fn unsaved(&self, cx: &App) -> Option<(Uuid, String)> {
        let text = self.input.read(cx).value().trim().to_owned();
        Some((self.paper?, text)).filter(|(_, text)| *text != self.saved)
    }
}

impl Workspace {
    pub(super) fn save_memo(&mut self, cx: &mut Context<Self>) {
        self.memo.waiting = None;
        let (Some((id, text)), Some(s)) = (self.memo.unsaved(cx), self.session.clone()) else {
            return;
        };
        self.memo.saved = text.clone();
        self.run(
            async move { s.library.set_memo(id, &text).await },
            move |this, result, cx| match result {
                Ok(p) => {
                    if let Some(d) = this.detail.as_mut().filter(|d| d.paper.id == id) {
                        d.paper = p;
                    }
                }
                Err(e) => {
                    // 入力した文章は欄に残し、次の機会にもう一度保存する
                    if this.memo.paper == Some(id) {
                        this.memo.saved.clear();
                    }
                    this.fail(e, cx);
                }
            },
            cx,
        );
    }

    /// 終了するときに使う。保存が終わるまで待つ。
    pub(super) fn save_memo_now(&mut self, cx: &App) {
        if let (Some((id, text)), Some(s)) = (self.memo.unsaved(cx), &self.session) {
            let _ = self.runtime.block_on(s.library.set_memo(id, &text));
        }
    }

    /// 詳細を読み直した後に呼び、入力欄の中身を合わせる。
    pub(super) fn show_memo(&mut self, cx: &mut Context<Self>) {
        let Some(paper) = self.detail.as_ref().map(|d| &d.paper) else {
            return self.save_memo(cx);
        };
        let (id, text) = (paper.id, paper.memo().to_owned());
        // 書きかけの文章は、他の端末での変更で置き換えない
        let same = self.memo.paper == Some(id);
        if same && (self.memo.saved == text || self.memo.unsaved(cx).is_some()) {
            return;
        }
        self.save_memo(cx);
        let (this, window) = (cx.weak_entity(), self.memo.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.memo.paper = Some(id);
                    this.memo.saved.clone_from(&text);
                    let input = this.memo.input.clone();
                    input.update(cx, |i, cx| i.set_value(text, window, cx));
                });
            });
        });
    }
}
