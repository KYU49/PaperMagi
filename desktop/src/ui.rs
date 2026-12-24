//! 小さな共通部品。

use gpui::{prelude::*, *};
use gpui_component::{ActiveTheme, tooltip::Tooltip};

pub fn icon(name: &str, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size_4()
        .flex_none()
        .text_color(color)
}

/// アイコンだけのボタン。
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    active: Option<Hsla>,
    tooltip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let tooltip = tooltip.into();
    let hover = theme.secondary_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size_6()
        .flex_none()
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(icon(name, active.unwrap_or(theme.muted_foreground)))
}
