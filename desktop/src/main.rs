//! PaperMagi デスクトップ版。

mod config;
mod pdf_view;
mod session;
mod ui;
mod workspace;

use config::Config;
use gpui::*;
use gpui_component::{Root, Theme, ThemeMode};
use papermagi_pdf::PdfEngine;
use std::path::PathBuf;
use workspace::{CloseTab, FocusSearch, Workspace};

fn main() {
    let runtime = tokio::runtime::Runtime::new().expect("処理用のスレッドを作れません");
    let handle = runtime.handle().clone();
    // 引数でフォルダを指定できる。なければ前回のフォルダを開く
    let folder = std::env::args_os().nth(1).map(PathBuf::from);
    let (pdf, pdf_error) = match PdfEngine::start() {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e.to_string())),
    };

    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            gpui_component::set_locale("ja");
            Theme::change(ThemeMode::Light, None, cx);
            // 日本語の漢字が、中国語の字形で表示されるのを防ぐ
            Theme::global_mut(cx).font_family = if cfg!(windows) {
                "Yu Gothic UI"
            } else if cfg!(target_os = "macos") {
                "Hiragino Sans"
            } else {
                "Noto Sans CJK JP"
            }
            .into();
            let mac = cfg!(target_os = "macos");
            cx.bind_keys([
                KeyBinding::new(if mac { "cmd-f" } else { "ctrl-f" }, FocusSearch, None),
                KeyBinding::new(if mac { "cmd-w" } else { "ctrl-w" }, CloseTab, None),
            ]);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1360.), px(860.)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("PaperMagi".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                let view = cx.new(|cx| {
                    let mut w = Workspace::new(Config::load(), handle, pdf, window, cx);
                    if let Some(e) = pdf_error {
                        w.set_status(e, cx);
                    }
                    if let Some(f) = folder.or_else(|| w.last_folder()) {
                        w.open_folder(f, cx);
                    }
                    w
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
