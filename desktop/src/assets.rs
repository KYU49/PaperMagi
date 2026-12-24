//! 埋め込みの画像。アイコンは部品集のもの、マークの形はこのアプリのもの。

use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// 選べるマークの形。`Mark::shape` に入る名前。
pub const SHAPES: [&str; 8] = [
    "star", "flag", "circle", "diamond", "square", "triangle", "heart", "cross",
];

/// 選べるマークの色。
pub const COLORS: [&str; 8] = [
    "#C28500", "#CF3F2E", "#2468CC", "#1D7F55", "#7A4FC0", "#C2417C", "#0F8294", "#5C6166",
];

/// 選べるハイライトの色。掛け合わせて塗るので、薄い色にする。
pub const HIGHLIGHTS: [&str; 5] = ["#FFE45C", "#BFE3FF", "#C9EFC0", "#FFCBDA", "#FFD6A0"];

pub struct Assets;

macro_rules! marks {
    ($path:expr, $($name:literal),*) => {
        match $path {
            $(concat!("marks/", $name, ".svg") => Some(
                include_bytes!(concat!("../assets/marks/", $name, ".svg")) as &'static [u8]
            ),)*
            _ => None,
        }
    };
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let mark = marks!(
            path, "star", "flag", "circle", "diamond", "square", "triangle", "heart", "cross",
            "none"
        );
        // 部品集にない、論文の入ったフォルダの絵
        let own = (path == "icons/library-folder.svg")
            .then_some(include_bytes!("../assets/icons/library-folder.svg") as &'static [u8]);
        match mark.or(own) {
            Some(data) => Ok(Some(Cow::Borrowed(data))),
            None => gpui_kit_assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit_assets::AllAssets.list(path)
    }
}
