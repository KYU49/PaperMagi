//! 設定画面の「ネットワーク」。プロキシ。

use super::{ai_settings::value, *};
use crate::{
    config::{ProxyConfig, ProxyMode},
    proxy,
};
use gpui_component::{Disableable, Sizable, input::Input};
use papermagi_core::net;

pub(super) struct NetworkSettings {
    mode: ProxyMode,
    address: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    bypass: Entity<InputState>,
    /// OSで、対応していない自動構成スクリプトを使っている。
    needs_script: bool,
    /// 入力したアドレスとユーザー名のパスワードを保存してある。
    has_password: bool,
    busy: bool,
    /// 接続を確認した結果か、保存できなかった理由。
    result: Option<Result<(), SharedString>>,
    _subscriptions: Vec<Subscription>,
}

impl NetworkSettings {
    pub(super) fn new(
        config: &ProxyConfig,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let mut input = |text: &str, example: &'static str| {
            let text = text.to_owned();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text)
                    .placeholder(example)
            })
        };
        let address = input(&config.address, "proxy.example.com:8080");
        let user = input(&config.user, "");
        let bypass = input(&config.bypass, "*.example.com, 192.168.*");
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let find = |this: &mut Workspace, _, e: &InputEvent, cx: &mut Context<Workspace>| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.check_network(cx);
            }
        };
        let subscriptions = vec![cx.subscribe(&address, find), cx.subscribe(&user, find)];
        Self {
            mode: config.mode,
            address,
            user,
            password,
            bypass,
            needs_script: net::needs_script(),
            has_password: false,
            busy: false,
            result: None,
            _subscriptions: subscriptions,
        }
    }

    fn typed(&self, cx: &App) -> (ProxyConfig, Option<String>) {
        let config = ProxyConfig {
            mode: self.mode,
            address: value(&self.address, cx),
            user: value(&self.user, cx),
            bypass: value(&self.bypass, cx),
        };
        // 前後の空白も、パスワードの一部かもしれない
        let password = self.password.read(cx).value().to_string();
        (config, Some(password).filter(|p| !p.is_empty()))
    }
}

impl Workspace {
    fn network_form(&mut self) -> Option<&mut NetworkSettings> {
        match &mut self.modal {
            Some(Modal::Settings { network, .. }) => Some(network),
            _ => None,
        }
    }

    /// 入力したアドレスとユーザー名のパスワードを、保存してあるか調べる。
    pub(super) fn check_network(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.network_form() else {
            return;
        };
        let (config, _) = form.typed(cx);
        self.run(
            proxy::has_password(config.clone()),
            move |this, has, cx| {
                if let Some(form) = this.network_form()
                    && form.typed(cx).0 == config
                {
                    form.has_password = has;
                }
            },
            cx,
        );
    }

    fn forget_password(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.network_form() else {
            return;
        };
        let (config, _) = form.typed(cx);
        self.run(
            async move { proxy::store_password(&config, None).await },
            |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                }
                this.check_network(cx);
            },
            cx,
        );
    }

    /// `save` なら保存して使い始める。そうでなければ、つながるかを確かめるだけ。
    fn try_network(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(form) = self.network_form() else {
            return;
        };
        let (config, password) = form.typed(cx);
        form.busy = true;
        form.result = None;
        let c = config.clone();
        self.run(
            async move {
                let proxy = proxy::resolve(&c, password.clone()).await?;
                if !save {
                    net::check(&proxy).await?;
                } else if password.is_some() && c.mode == ProxyMode::Manual && !c.user.is_empty() {
                    proxy::store_password(&c, password).await?;
                }
                Ok::<_, papermagi_core::Error>(proxy)
            },
            move |this, result, cx| {
                if save && let Ok(proxy) = result {
                    net::set_proxy(proxy);
                    this.config.proxy = config;
                    this.config.save();
                    if this.network_form().is_some() {
                        this.modal = None;
                    }
                    return this.say(tr!("ai.saved"), cx);
                }
                if let Some(form) = this.network_form() {
                    form.busy = false;
                    form.result = Some(result.map(|_| ()).map_err(|e| e.to_string().into()));
                }
            },
            cx,
        );
    }

    pub(super) fn render_network_settings(
        &self,
        form: &NetworkSettings,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let field = |input: &Entity<InputState>| ime::field(input, Input::new(input).small());
        let modes = [
            ("proxy-system", tr!("network.system"), ProxyMode::System),
            ("proxy-none", tr!("network.none"), ProxyMode::None),
            ("proxy-manual", tr!("network.manual"), ProxyMode::Manual),
        ];
        let modes = modes.map(|(id, label, mode)| {
            ui::switch(id, label, mode == form.mode, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(form) = this.network_form() {
                        form.mode = mode;
                        form.result = None;
                    }
                    cx.notify();
                },
            ))
        });
        let password = if form.has_password {
            ui::saved_secret(
                icon_button(
                    "proxy-forget",
                    "trash",
                    None,
                    tr!("network.password_delete"),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.forget_password(cx))),
            )
        } else {
            field(&form.password)
        };
        let manual = (form.mode == ProxyMode::Manual).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(ui::field_title(tr!("network.address")))
                .child(field(&form.address))
                .child(ui::field_title(tr!("network.user")))
                .child(field(&form.user))
                .child(ui::field_title(tr!("network.password")))
                .child(password)
                .child(ui::field_title(tr!("network.bypass")))
                .child(field(&form.bypass))
        });
        let result = match &form.result {
            _ if form.busy => Some((muted, tr!("ai.checking"))),
            Some(Ok(())) => Some((muted, tr!("network.checked"))),
            Some(Err(e)) => Some((danger, e.clone())),
            None if form.needs_script && form.mode == ProxyMode::System => {
                Some((danger, tr!("network.script")))
            }
            None => None,
        };
        let empty = form.mode == ProxyMode::Manual && value(&form.address, cx).is_empty();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field_title(tr!("network.proxy")).pt_0())
            .child(div().flex().flex_wrap().children(modes))
            .children(manual)
            // 結果が出てもボタンの位置が動かないように、高さを決めておく
            .child(
                div()
                    .min_h(px(22.))
                    .children(result.map(|(color, text)| div().text_color(color).child(text))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("proxy-check", tr!("network.check"), Kind::Quiet)
                            .disabled(form.busy || empty)
                            .on_click(cx.listener(|this, _, _, cx| this.try_network(false, cx))),
                    )
                    .child(
                        button("proxy-save", tr!("common.save"), Kind::Primary)
                            .disabled(form.busy || empty)
                            .on_click(cx.listener(|this, _, _, cx| this.try_network(true, cx))),
                    ),
            )
    }
}
