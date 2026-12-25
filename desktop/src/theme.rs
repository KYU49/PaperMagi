//! 画面全体で使う色と書体。画面ごとに色を書かず、必ずここから使う。

use crate::config::Appearance;
use gpui::*;
use gpui_component::{Theme, ThemeMode, scroll::ScrollbarMode};
use std::{borrow::Cow, sync::OnceLock};

/// 明るい配色と暗い配色。画面では、[`apply`] が移した先の `cx.theme()` の色を使う。
struct Palette {
    ink: u32,
    muted: u32,
    line: u32,
    /// 論文リスト、ダイアログ、入力欄。
    base: u32,
    /// 上のタブの帯。`title_bar`。
    bar: u32,
    /// 左の欄。`sidebar`。
    side: u32,
    /// 操作の帯と右の欄。`group_box`。
    panel: u32,
    /// 表の見出し。`table_head`。
    head: u32,
    popover: u32,
    /// PDFの紙の外側。`muted`。
    desk: u32,
    /// 選んでいる項目（左の欄、メニュー、ボタン）。`sidebar_accent`。
    picked: u32,
    /// 一覧で選んでいる行。面積が広いので、`picked` より控えめにする。`list_active`。
    selected: u32,
    /// 選んでいるタブなどの下線。`drag_border`。
    accent: u32,
    /// 重要なボタン。
    primary_hover: u32,
    danger: u32,
    danger_button: u32,
    danger_hover: u32,
    /// 入力欄で選んでいる文字。
    selection: u32,
    /// マークが付いていないことを示す丸。`skeleton`。
    faint: u32,
}

const LIGHT: Palette = Palette {
    ink: 0x17191c,
    muted: 0x5b6167,
    line: 0xcfd5d8,
    base: 0xffffff,
    bar: 0xd5dbde,
    side: 0xe9edef,
    panel: 0xf4f6f7,
    head: 0xe3e8ea,
    popover: 0xffffff,
    desk: 0xdde2e5,
    picked: 0xf3d3d5,
    selected: 0xfbe9ea,
    accent: 0xab1c23,
    primary_hover: 0x2e3237,
    danger: 0xb3261e,
    danger_button: 0xb3261e,
    danger_hover: 0x8f1e18,
    selection: 0xf0c4c6,
    faint: 0xc3c9cd,
};

const DARK: Palette = Palette {
    ink: 0xe4e6e8,
    muted: 0xa0a7ad,
    line: 0x3b4044,
    base: 0x1f2224,
    bar: 0x101213,
    side: 0x17191b,
    panel: 0x282c2f,
    head: 0x323739,
    popover: 0x2c3033,
    desk: 0x131516,
    picked: 0x5a2a2e,
    selected: 0x40272a,
    accent: 0xe0565e,
    primary_hover: 0xffffff,
    danger: 0xf2857d,
    danger_button: 0xb3261e,
    danger_hover: 0xcc3a31,
    selection: 0x6d3438,
    faint: 0x565d62,
};

/// PDFの上に重ねる文字。紙は白いままなので、配色を変えても変えない。
pub const INK: u32 = LIGHT.ink;
/// PDFで選んでいる文字。
pub const SELECTION: u32 = 0x2468cc;
/// 注釈の引き出し線。
pub const LEADER: u32 = 0x858b90;
/// 日本語の書体。
const EMBEDDED: &str = "Zen Kaku Gothic New";
/// OSに入っている、読みやすい日本語の書体。WindowsはBIZ UDPゴシック、macOSはヒラギノ、LinuxはNoto。
const INSTALLED: [&str; 6] = [
    "BIZ UDPGothic",
    "BIZ UDPゴシック",
    "Hiragino Sans",
    "ヒラギノ角ゴシック",
    "Noto Sans CJK JP",
    "Noto Sans JP",
];
static JAPANESE: OnceLock<&str> = OnceLock::new();

/// 日本語と英語の書体。
pub fn japanese() -> &'static str {
    JAPANESE.get().copied().unwrap_or(EMBEDDED)
}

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
    // 名前は、OSの言語で返る
    let names = cx.text_system().all_font_names();
    let found = INSTALLED.into_iter().find(|u| names.iter().any(|n| n == u));
    let _ = JAPANESE.set(found.unwrap_or(EMBEDDED));
    apply(false, cx);
}

/// 配色を切り替える。
pub fn apply(dark: bool, cx: &mut App) {
    let font = cx
        .has_global::<Theme>()
        .then(|| Theme::global(cx).font_family.clone());
    let (mode, p) = if dark {
        (ThemeMode::Dark, &DARK)
    } else {
        (ThemeMode::Light, &LIGHT)
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |t| {
        let (ink, base) = (color(p.ink), color(p.base));
        // どの色の上でも同じ見え方になるように、透かす
        let hover = ink.opacity(0.07);
        t.background = base;
        t.foreground = ink;
        t.border = color(p.line);
        t.input = t.border;
        t.title_bar = color(p.bar);
        t.sidebar = color(p.side);
        t.group_box = color(p.panel);
        t.table_head = color(p.head);
        t.muted = color(p.desk);
        t.muted_foreground = color(p.muted);
        t.sidebar_accent = color(p.picked);
        t.list_active = color(p.selected);
        t.list_hover = hover;
        t.accent = hover;
        t.accent_foreground = ink;
        t.drag_border = color(p.accent);
        t.drop_target = t.drag_border.opacity(0.18);
        t.skeleton = color(p.faint);
        t.link = ink;
        t.primary = ink;
        t.primary_hover = color(p.primary_hover);
        t.primary_active = t.primary_hover;
        t.primary_foreground = base;
        t.button_primary = t.primary;
        t.button_primary_hover = t.primary_hover;
        t.button_primary_active = t.primary_active;
        t.button_primary_foreground = base;
        t.danger = color(p.danger);
        t.button_danger = color(p.danger_button);
        t.button_danger_hover = color(p.danger_hover);
        t.button_danger_active = t.button_danger_hover;
        t.button_danger_foreground = white();
        t.ring = color(LEADER);
        t.caret = ink;
        t.selection = color(p.selection);
        t.popover = color(p.popover);
        t.popover_foreground = ink;
        t.scrollbar = transparent_black();
        t.scrollbar_thumb = t.muted_foreground.opacity(0.55);
        t.scrollbar_thumb_hover = t.muted_foreground;
        t.scrollbar_mode = ScrollbarMode::Always;
        t.radius = px(4.);
        if let Some(font) = font {
            t.font_family = font;
        }
    });
}

/// 選んだ配色か。`System` はOSに合わせる。
pub fn is_dark(appearance: Appearance, window: &Window) -> bool {
    match appearance {
        Appearance::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
        Appearance::Light => false,
        Appearance::Dark => true,
    }
}

/// 設定に合わせて、画面とウィンドウの題名の帯の配色をそろえる。
pub fn follow(appearance: Appearance, window: &Window, cx: &mut App) {
    let dark = is_dark(appearance, window);
    if dark != Theme::global(cx).is_dark() {
        apply(dark, cx);
    }
    #[cfg(windows)]
    dark_title_bar(window, dark);
}

/// 題名の帯はOSの設定に合わせて描かれるので、選んだ配色に変える。
#[cfg(windows)]
fn dark_title_bar(window: &Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::Win32(h) = handle.as_raw() {
        let on = i32::from(dark);
        // SAFETY: 開いているウィンドウに、4バイトの真偽値を渡している
        let _ = unsafe {
            DwmSetWindowAttribute(
                HWND(h.hwnd.get() as _),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&on).cast(),
                size_of::<i32>() as u32,
            )
        };
    }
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
        _ => japanese(),
    };
    Theme::global_mut(cx).font_family = family.into();
    cx.refresh_windows();
}
