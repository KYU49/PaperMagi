//! PaperMagi デスクトップ版。

// 配布用では、黒いウィンドウを出さない
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod assets;
mod config;
#[cfg(windows)]
mod gpu;
mod ime;
mod llama;
#[macro_use]
mod locale;
mod pdf_view;
mod proxy;
mod secrets;
mod session;
mod theme;
mod ui;
#[cfg(windows)]
mod word;
mod workspace;

use config::Config;
use gpui::*;
use gpui_component::Root;
use papermagi_pdf::PdfEngine;
use pdf_view::{ClearSelection, CopySelection, Undo};
use std::path::PathBuf;
use workspace::{
    CloseDialog, CloseTab, CopyReferences, DeleteLabel, FocusSearch, OpenPalette, RenameLabel,
    Workspace,
};

rust_i18n::i18n!("../locales", fallback = "en");

/// 黒いウィンドウがないと、異常終了の理由がどこにも残らない。ファイルにも書く。
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!("{}\n{info}\n", chrono::Local::now().to_rfc3339());
        let _ = std::fs::write(config::data_dir().join("crash.log"), text);
        default(info);
    }));
}

fn main() {
    log_panics();
    let config = Config::load();
    let language = locale::resolve(config.language.as_deref());
    papermagi_core::set_locale(&language);
    let runtime = tokio::runtime::Runtime::new().expect("処理用のスレッドを作れません");
    let handle = runtime.handle().clone();
    // 引数でフォルダを指定できる。なければ前回のフォルダを開く
    let folder = std::env::args_os().nth(1).map(PathBuf::from);
    let (pdf, pdf_error) = match PdfEngine::start() {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e.to_string())),
    };
    papermagi_app::secrets::use_vault(secrets::OsVault);
    // 最初の通信から使えるように、画面を出す前に決める
    let proxy_error = match runtime.block_on(proxy::resolve(&config.proxy, None)) {
        Ok(p) => {
            papermagi_core::net::set_proxy(p);
            None
        }
        Err(e) => Some(e.to_string()),
    };
    let start_error = pdf_error.or(proxy_error);

    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            theme::init(cx);
            theme::set_language(&language, cx);
            let mac = cfg!(target_os = "macos");
            cx.bind_keys([
                KeyBinding::new(if mac { "cmd-f" } else { "ctrl-f" }, FocusSearch, None),
                KeyBinding::new(if mac { "cmd-w" } else { "ctrl-w" }, CloseTab, None),
                KeyBinding::new(
                    if mac { "cmd-c" } else { "ctrl-c" },
                    CopySelection,
                    Some("PdfView"),
                ),
                KeyBinding::new(if mac { "cmd-z" } else { "ctrl-z" }, Undo, Some("PdfView")),
                KeyBinding::new(
                    if mac { "cmd-shift-c" } else { "ctrl-shift-c" },
                    CopyReferences,
                    None,
                ),
                KeyBinding::new(if mac { "cmd-k" } else { "ctrl-k" }, OpenPalette, None),
                KeyBinding::new("f2", RenameLabel, Some("Workspace")),
                KeyBinding::new("escape", CloseDialog, Some("Workspace")),
                KeyBinding::new("escape", ClearSelection, Some("PdfView")),
                // 範囲を `None` にすると、入力欄で文字を消す操作より優先されてしまう
                KeyBinding::new(
                    if mac { "backspace" } else { "delete" },
                    DeleteLabel,
                    Some("Workspace"),
                ),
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
                    size(px(1440.), px(900.)),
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
                    let mut w = Workspace::new(config, handle, pdf, window, cx);
                    if let Some(e) = start_error {
                        w.fail(e, cx);
                    }
                    match folder {
                        Some(f) => w.open_folder(f, cx),
                        None => w.open_last(cx),
                    }
                    w
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
