//! 設定画面の「AI」。質問に使うAIと、外部のAIとの連携。

use super::*;
use crate::{
    ai::{self, Mcp},
    assets::HIGHLIGHTS,
    config::AiConfig,
    llama::Found,
};
use gpui_component::{Disableable, Sizable, input::Input};
use papermagi_core::chat::{DEFAULT_URL, base_url};

/// よく使う接続先。
const SERVERS: [(&str, &str); 4] = [
    ("llama.cpp", DEFAULT_URL),
    ("LM Studio", "http://localhost:1234/v1"),
    ("Ollama", "http://localhost:11434/v1"),
    ("OpenAI", "https://api.openai.com/v1"),
];

pub(super) struct AiSettings {
    /// アプリが起動するモデルを使う。ほかの接続先と違い、選ぶとすぐに切り替わる。
    local: bool,
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    /// 使えるモデル。`None` は確認中。
    models: Option<Result<Vec<String>, SharedString>>,
    /// 確認した接続先とAPIキー。同じなら、もう一度確認しない。
    checked: Option<(String, Option<String>)>,
    /// 接続先のAPIキーを保存してある。
    has_key: bool,
    mcp: Option<Mcp>,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

impl AiSettings {
    pub(super) fn new(config: &AiConfig, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let mut input = |text: &str| {
            let text = text.to_owned();
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        let (url, model) = (input(&config.url), input(&config.model));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        // 入力し終わってから接続する
        let check = |this: &mut Workspace, _, e: &InputEvent, cx: &mut Context<Workspace>| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.check_ai(cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe(&url, check),
            cx.subscribe(&key, check),
            cx.subscribe(&model, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            local: config.local,
            url,
            model,
            key,
            models: None,
            checked: None,
            has_key: false,
            mcp: Mcp::find(),
            _subscriptions: subscriptions,
        }
    }

    fn typed_key(&self, cx: &App) -> Option<String> {
        Some(value(&self.key, cx)).filter(|k| !k.is_empty())
    }
}

impl Workspace {
    /// 入力した接続先で使えるモデルを調べる。
    pub(super) fn check_ai(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Settings { ai: form, .. }) = &mut self.modal else {
            return;
        };
        if form.local {
            return;
        }
        let (url, key) = (value(&form.url, cx), form.typed_key(cx));
        let target = Some((url.clone(), key.clone()));
        if form.checked == target {
            return;
        }
        form.checked = target.clone();
        form.models = None;
        form.has_key = false;
        self.run(
            async move {
                let typed = key.is_some();
                let config = AiConfig {
                    url,
                    ..Default::default()
                };
                match ai::server(config, key).await {
                    Ok(s) => (s.key.is_some() && !typed, s.models().await),
                    Err(e) => (false, Err(e)),
                }
            },
            move |this, (has_key, models), _| {
                if let Some(Modal::Settings { ai: form, .. }) = &mut this.modal
                    && form.checked == target
                {
                    form.has_key = has_key;
                    form.models = Some(models.map_err(|e| e.to_string().into()));
                }
            },
            cx,
        );
    }

    fn forget_key(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Settings { ai: form, .. }) = &mut self.modal else {
            return;
        };
        let Some(url) = base_url(&value(&form.url, cx)) else {
            return;
        };
        form.checked = None;
        self.run(
            async move { ai::store_key(url, None).await },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
                this.check_ai(cx);
            },
            cx,
        );
    }

    fn save_ai(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Settings { ai: form, .. }) = &self.modal else {
            return;
        };
        let Some(url) = base_url(&value(&form.url, cx)) else {
            return;
        };
        let key = form.typed_key(cx);
        self.config.ai = AiConfig {
            local: false,
            url: url.clone(),
            model: value(&form.model, cx),
            ..self.config.ai.clone()
        };
        self.chat_server.stop();
        self.config.save();
        self.modal = None;
        self.run(
            async move {
                match key {
                    Some(key) => ai::store_key(url, Some(key)).await,
                    None => Ok(()),
                }
            },
            |this, result, cx| match result {
                Ok(()) => this.say(tr!("ai.saved"), cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    pub(super) fn render_ai_settings(
        &self,
        form: &AiSettings,
        found: Option<&Found>,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (url, model) = (value(&form.url, cx), value(&form.model, cx));
        let field = |input: &Entity<InputState>| ime::field(input, Input::new(input).small());
        let models = match &form.models {
            None => div()
                .px_2()
                .text_color(muted)
                .child(tr!("ai.checking"))
                .into_any_element(),
            Some(Err(e)) => div().text_color(danger).child(e.clone()).into_any_element(),
            Some(Ok(list)) => div()
                .id("ai-models")
                .size_full()
                .overflow_y_scrollbar()
                .children(list.iter().enumerate().map(|(i, name)| {
                    let chosen = *name == model;
                    let (input, name) = (form.model.clone(), name.clone());
                    ui::choice_row(i, chosen, cx)
                        .px_2()
                        .child(div().truncate().child(name.clone()))
                        .on_click(cx.listener(move |_, _, window, cx| {
                            input.update(cx, |i, cx| i.set_value(name.clone(), window, cx));
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        };
        let key = if form.has_key {
            ui::saved_secret(
                icon_button("ai-forget", "trash", None, tr!("ai.key_delete"), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.forget_key(cx))),
            )
        } else {
            field(&form.key)
        };
        let mcp = form.mcp.as_ref().map(|m| {
            let copy = |id: &'static str, label, text: String| {
                button(id, label, Kind::Quiet).on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    this.say(tr!("cite.copied"), cx);
                }))
            };
            div().child(ui::field_title(tr!("ai.mcp"))).child(
                div()
                    .flex()
                    .gap_2()
                    .ml(px(-8.))
                    .child(copy("mcp-claude", tr!("ai.mcp_claude"), m.command()))
                    .child(copy("mcp-json", tr!("ai.mcp_json"), m.json())),
            )
        });
        let chosen = self.config.ai.highlight();
        let colors = HIGHLIGHTS.map(|c| {
            ui::swatch(c, "", c == chosen, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.config.ai.color = c.into();
                this.config.save();
                cx.notify();
            }))
        });
        let color = div()
            .child(ui::field_title(tr!("ai.color")))
            .child(div().flex().ml(px(-4.)).children(colors));
        let local = ui::switch("ai-local", tr!("ai.local"), form.local, cx).on_click(cx.listener(
            |this, _, _, cx| {
                if let Some(Modal::Settings { ai: form, .. }) = &mut this.modal {
                    form.local = true;
                }
                this.config.ai.local = true;
                this.config.save();
                cx.notify();
            },
        ));
        let servers = SERVERS.map(|(name, address)| {
            let on = !form.local && base_url(&url).as_deref() == Some(address);
            let (input, model) = (form.url.clone(), form.model.clone());
            let same = base_url(&url).as_deref() == Some(address);
            ui::switch(name, name, on, cx).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(Modal::Settings { ai: form, .. }) = &mut this.modal {
                    form.local = false;
                }
                if !same {
                    input.update(cx, |i, cx| i.set_value(address, window, cx));
                    model.update(cx, |i, cx| i.set_value("", window, cx));
                }
                this.check_ai(cx);
                cx.notify();
            }))
        });
        let base = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field_title(tr!("ai.server")).pt_0())
            .child(div().flex().child(local).children(servers));
        if form.local {
            return base
                .child(div().pt_4().child(self.render_models(true, found, cx)))
                .child(color)
                .children(mcp);
        }
        base.child(field(&form.url))
            .child(ui::field_title(tr!("ai.key")))
            .child(key)
            .child(ui::field_title(tr!("ai.model")))
            .child(field(&form.model))
            // 確認中もボタンの位置が動かないように、高さを決めておく
            .child(div().h(px(116.)).child(models))
            .child(
                div().flex().justify_end().pt_3().child(
                    button("ai-save", tr!("ai.save"), Kind::Primary)
                        .disabled(base_url(&url).is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.save_ai(cx))),
                ),
            )
            .child(color)
            .children(mcp)
    }
}
