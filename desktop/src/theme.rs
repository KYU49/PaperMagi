//! 画面全体で使う色と書体。画面ごとに色を書かず、必ずここから使う。

use gpui::*;
use gpui_component::{Theme, ThemeMode};
use std::borrow::Cow;

/// 選んでいるタブなどの下線。
pub const ACCENT: u32 = 0xab1c23;
/// 選んでいる項目（左の欄、メニュー、ボタン）の背景。
pub const PICKED: u32 = 0xf6dcdd;
/// 一覧で選んでいる行。面積が広いので、`PICKED` より薄くする。
pub const SELECTED: u32 = 0xfcf0f0;
pub const INK: u32 = 0x17191c;
pub const MUTED: u32 = 0x62676c;
pub const HOVER: u32 = 0xf2f3f3;
pub const LINE: u32 = 0xe6e8e8;
/// PDFの紙の外側。
pub const DESK: u32 = 0xf6f7f7;
/// PDFで選んでいる文字。
pub const SELECTION: u32 = 0x2468cc;
/// 注釈の引き出し線。
pub const LEADER: u32 = 0x858b90;
const PAPER: u32 = 0xffffff;
/// 日本語の書体。
pub const JAPANESE: &str = "Zen Kaku Gothic New";
const DANGER: u32 = 0xb3261e;
const DANGER_HOVER: u32 = 0x8f1e18;

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// `#RRGGBB` を数値にする。読めなければ灰色。
pub fn hex(s: &str) -> u32 {
    s.strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or(LEADER)
}

pub fn parse(s: &str) -> Hsla {
    color(hex(s))
}

pub fn init(cx: &mut App) {
    let fonts: [&'static [u8]; 3] = [
        include_bytes!("../assets/fonts/ZenKakuGothicNew-Regular.ttf"),
        include_bytes!("../assets/fonts/ZenKakuGothicNew-Medium.ttf"),
        include_bytes!("../assets/fonts/ZenKakuGothicNew-Bold.ttf"),
    ];
    // 読み込めなくても、OSの書体で表示できる
    let _ = cx
        .text_system()
        .add_fonts(fonts.into_iter().map(Cow::Borrowed).collect());
    Theme::change(ThemeMode::Light, None, cx);
    let t = Theme::global_mut(cx);
    let (ink, muted, hover, line, paper) = (
        color(INK),
        color(MUTED),
        color(HOVER),
        color(LINE),
        color(PAPER),
    );
    t.background = paper;
    t.foreground = ink;
    t.border = line;
    t.input = line;
    t.muted = color(DESK);
    t.muted_foreground = muted;
    t.link = ink;
    t.primary = ink;
    t.primary_hover = color(0x2e3237);
    t.primary_active = color(0x000000);
    t.primary_foreground = paper;
    t.button_primary = t.primary;
    t.button_primary_hover = t.primary_hover;
    t.button_primary_active = t.primary_active;
    t.button_primary_foreground = paper;
    t.danger = color(DANGER);
    t.button_danger = t.danger;
    // ボタンの背景は、こちらから決まる
    t.tokens.button_danger = t.danger.into();
    t.tokens.button_danger_hover = color(DANGER_HOVER).into();
    t.tokens.button_danger_active = color(DANGER_HOVER).into();
    t.button_danger_foreground = paper;
    t.list_hover = hover;
    t.list_active = color(SELECTED);
    t.accent = hover;
    t.accent_foreground = ink;
    t.drop_target = color(ACCENT).opacity(0.12);
    t.ring = color(LEADER);
    t.caret = ink;
    t.selection = color(0xf0c4c6);
    t.popover = paper;
    t.radius = px(4.);
}

/// 引用の見本に使う書体。画面の書体には斜体がないので、斜体のある書体にする。
pub fn preview_font() -> &'static str {
    if cfg!(windows) {
        "Segoe UI"
    } else if cfg!(target_os = "macos") {
        "Helvetica Neue"
    } else {
        "Liberation Sans"
    }
}

/// 言語に合う書体にする。日本語の漢字が中国語の字形で出るようなことを防ぐ。
pub fn set_language(locale: &str, cx: &mut App) {
    let pick = |windows, macos, linux| {
        if cfg!(windows) {
            windows
        } else if cfg!(target_os = "macos") {
            macos
        } else {
            linux
        }
    };
    let family = match locale.split('-').next() {
        Some("ko") => pick("Malgun Gothic", "Apple SD Gothic Neo", "Noto Sans CJK KR"),
        Some("zh") if locale.ends_with("TW") || locale.ends_with("HK") => {
            pick("Microsoft JhengHei UI", "PingFang TC", "Noto Sans CJK TC")
        }
        Some("zh") => pick("Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC"),
        _ => JAPANESE,
    };
    Theme::global_mut(cx).font_family = family.into();
    cx.refresh_windows();
}
