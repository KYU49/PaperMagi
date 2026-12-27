//! 画面の共通部品。同じ役割のものを画面ごとに作らず、ここにあるものを使うか広げる。

use crate::{assets::SHAPES, theme};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
};

pub const SIDEBAR_WIDTH: f32 = 212.;
/// 右の欄の幅。書誌情報と注釈で同じにして、切り替えてもPDFがずれないようにする。
pub const DETAIL_WIDTH: f32 = 320.;
pub const DETAIL_RANGE: std::ops::RangeInclusive<f32> = 240.0..=560.0;
/// 右の欄の、左右の余白。
pub const DETAIL_PADDING: f32 = 20.;
/// 右の欄の、面と面、面と欄の端との間。
pub const CARD_GAP: f32 = 8.;
pub const TAB_HEIGHT: f32 = 42.;
pub const TOOLBAR_HEIGHT: f32 = 46.;
/// 論文リストの1行。題名を2行まで出す。
pub const ROW_HEIGHT: f32 = 54.;

pub fn icon(name: &str, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size_4()
        .flex_none()
        .text_color(color)
}

/// マークの印。`None` は、マークが付いていないことを示す薄い丸。
pub fn mark_icon(mark: Option<(&str, &str)>, cx: &App) -> Svg {
    let (shape, color) = match mark {
        // 新しい版で増えた形は丸で代用する
        Some((s, c)) => (
            if SHAPES.contains(&s) { s } else { "circle" },
            theme::parse(c),
        ),
        None => ("none", cx.theme().skeleton),
    };
    svg()
        .path(SharedString::from(format!("marks/{shape}.svg")))
        .size(px(14.))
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
    let color = active.unwrap_or(cx.theme().muted_foreground);
    symbol_button(id, tooltip, cx).child(icon(name, color))
}

/// 長い文の説明。幅を決めて折り返す。
pub fn long_tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let text = text.clone();
        Tooltip::element(move |_, _| div().max_w(px(420.)).child(text.clone())).build(window, cx)
    }
}

/// 印を入れる、小さな押せる領域。説明が空なら、説明を出さない。
pub fn symbol_button(
    id: impl Into<ElementId>,
    tooltip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let tooltip = tooltip.into();
    let hover = cx.theme().foreground.opacity(0.12);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_0p5()
        .h(px(26.))
        .min_w(px(26.))
        .flex_none()
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .when(!tooltip.is_empty(), |d| {
            d.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        })
}

/// 選んでいる間、背景に色が付くアイコンのボタン。
pub fn toggle_button(
    id: impl Into<ElementId>,
    name: &str,
    on: bool,
    tooltip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    icon_button(id, name, on.then_some(cx.theme().foreground), tooltip, cx)
        .when(on, |d| d.bg(cx.theme().sidebar_accent))
}

/// 色の見本。選んでいるものは枠で示す。
pub fn swatch(
    color: &'static str,
    tooltip: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let frame = if selected {
        cx.theme().foreground
    } else {
        transparent_black()
    };
    symbol_button(color, tooltip, cx)
        .border_1()
        .border_color(frame)
        .child(div().size(px(16.)).rounded(px(3.)).bg(theme::parse(color)))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Quiet,
    /// 枠のあるボタン。文字だけでは、押せると分かりにくいところに使う。
    Outline,
    Primary,
    Danger,
}

/// 文字のボタン。
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind) -> Button {
    let b = Button::new(id).small().label(label);
    match kind {
        Kind::Quiet => b.ghost(),
        Kind::Outline => b.outline(),
        Kind::Primary => b.primary(),
        Kind::Danger => b.danger(),
    }
}

/// 題名の前などに付ける、注意の札（「撤回」など）。
pub fn tag(text: impl Into<SharedString>, cx: &App) -> Div {
    let danger = cx.theme().danger;
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(3.))
        .border_1()
        .border_color(danger)
        .text_color(danger)
        .text_xs()
        .child(text.into())
}

/// 押すとブラウザで開く文字。
pub fn link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    url: String,
    cx: &App,
) -> Stateful<Div> {
    let hover = cx.theme().list_hover;
    div()
        .id(id)
        .self_start()
        .min_w_0()
        .truncate()
        .underline()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.into())
        .on_click(move |_, _, cx| cx.open_url(&url))
}

/// 選んでいるものに下線を引いた文字。
fn underlined(text: impl Into<SharedString>, on: bool, cx: &App) -> Div {
    let text = text.into();
    div()
        .relative()
        .min_w_0()
        // 太字にしたときに幅が変わって周りがずれないように、いつも太字の幅を取っておく
        .child(
            div()
                .invisible()
                .truncate()
                .font_weight(FontWeight::BOLD)
                .child(text.clone()),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .truncate()
                .text_center()
                .when(on, |d| d.font_weight(FontWeight::BOLD))
                .when(!on, |d| d.text_color(cx.theme().muted_foreground))
                .child(text),
        )
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-3.))
                    .h(px(2.))
                    .bg(cx.theme().drag_border),
            )
        })
}

/// 表示を切り替える文字（タブ、本文と補足、注釈と書誌情報）。
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let hover = cx.theme().list_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .h(px(30.))
        .px(px(10.))
        .min_w_0()
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(underlined(label, on, cx))
}

/// [`choice_row`] の高さ。
pub const CHOICE_HEIGHT: f32 = 28.;

/// 押して選ぶ行（左の分類、メニュー、候補）の土台。
pub fn choice_row(id: impl Into<ElementId>, selected: bool, cx: &App) -> Stateful<Div> {
    let (hover, picked) = (cx.theme().list_hover, cx.theme().sidebar_accent);
    div()
        .id(id)
        .flex()
        .items_center()
        .flex_none()
        .h(px(CHOICE_HEIGHT))
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .map(|d| match selected {
            true => d.bg(picked).font_weight(FontWeight::BOLD),
            false => d.hover(move |s| s.bg(hover)),
        })
}

/// 左の欄の1行。`leading` は開閉の矢印か印。
pub fn nav_row(
    id: impl Into<ElementId>,
    depth: usize,
    leading: Option<AnyElement>,
    name: impl Into<SharedString>,
    count: Option<usize>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    choice_row(id, selected, cx)
        .pl(px(14. * depth as f32))
        .pr(px(10.))
        .child(
            div()
                .w(px(20.))
                .flex_none()
                .flex()
                .justify_center()
                .children(leading),
        )
        .child(div().flex_1().min_w_0().truncate().child(name.into()))
        .children(count.map(|n| self::count(n, cx)))
}

/// 左の欄の行の右端に出す件数。
pub fn count(n: usize, cx: &App) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::NORMAL)
        .text_color(cx.theme().muted_foreground)
        .child(n.to_string())
}

/// 開閉の矢印。
pub fn arrow(open: bool, cx: &App) -> Svg {
    let name = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    icon(name, cx.theme().muted_foreground).size(px(14.))
}

/// 本文より上に重ねる枠（メニュー、候補）。
pub fn popup(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .occlude()
        .p(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .shadow_lg()
}

/// メニューの1項目。
pub fn menu_item(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    choice_row(id, false, cx).px_2().child(text.into())
}

/// 選んでいるものにチェックが付く、メニューの項目。
pub fn check_item(
    id: impl Into<ElementId>,
    symbol: Option<Svg>,
    name: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let check = icon("check", cx.theme().foreground).size(px(14.));
    choice_row(id, false, cx)
        .gap(px(10.))
        .px_2()
        .children(symbol)
        .child(div().flex_1().child(name.into()))
        .when(on, |d| d.child(check))
}

/// ドラッグしている間、マウスに付いてくる札。
pub fn drag_tag(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_3()
        .py_1()
        .rounded_md()
        .bg(cx.theme().primary)
        .text_color(cx.theme().primary_foreground)
        .text_sm()
        .child(text.into())
}

/// 押した位置のすぐ下に開くメニュー。
pub fn menu_at(at: Point<Pixels>, menu: impl IntoElement) -> AnyElement {
    deferred(
        anchored()
            .position(at + point(px(-10.), px(14.)))
            .snap_to_window_with_margin(px(8.))
            .child(menu),
    )
    .with_priority(2)
    .into_any_element()
}

pub fn divider(cx: &App) -> Div {
    div().h(px(1.)).my(px(6.)).bg(cx.theme().border)
}

/// 右の欄の、内容のまとまりを載せる面。[`CARD_GAP`] だけ空けて並べる。
pub fn card(cx: &App) -> Div {
    div()
        .flex_none()
        .px(px(DETAIL_PADDING - CARD_GAP))
        .py_3()
        .rounded(px(8.))
        .bg(cx.theme().popover)
}

/// 保管庫に入れたパスワードなどの欄。中身の代わりに、消すボタン `delete` を置く。
pub fn saved_secret(delete: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(tr!("ai.key_saved"))
        .child(delete)
}

/// 書誌情報などの、項目の見出し。
pub fn field_title(text: impl Into<SharedString>) -> Div {
    div()
        .pt_4()
        .pb_1()
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

/// まとまりの中の、小さな見出し。
pub fn sub_title(text: impl Into<SharedString>, cx: &App) -> Div {
    field_title(text)
        .pt_3()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
}

/// 右端に操作を置いた見出し。
pub fn section(title: Div, action: impl IntoElement) -> Div {
    div()
        .pt_4()
        .pb_1()
        .flex()
        .items_center()
        .justify_between()
        .child(title.p_0())
        // 操作の有無で、見出しの高さを変えない
        .child(div().flex_none().my(px(-4.)).child(action))
}

/// 注釈の1行。先頭に色の印を付ける。
pub fn note_line(color: &str) -> Div {
    let mark = div().size_2().mt(px(6.)).flex_none();
    div().flex().gap_2().child(mark.bg(theme::parse(color)))
}

/// 行の右端に置く、外すための小さなボタン。
pub fn remove_button(
    id: impl Into<ElementId>,
    tooltip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    icon_button(id, "x", None, tooltip, cx)
        .size(px(20.))
        .min_w(px(20.))
}
