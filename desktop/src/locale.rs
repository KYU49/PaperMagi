//! 表示する言語の選択と、言語で変わる表記。文言は `locales/` にある。

use chrono::{DateTime, Datelike, Local};
use gpui::SharedString;
use papermagi_core::{locales, model::Mark};
use rust_i18n::t;

/// 画面に出す文言。値は `tr!("list.count", n = 3)` のように渡す。
#[macro_export]
macro_rules! tr {
    ($($arg:tt)*) => {
        gpui::SharedString::from(rust_i18n::t!($($arg)*).into_owned())
    };
}

/// 設定に合う言語。設定がなければ、OSが日本語のときだけ日本語、それ以外は英語。
pub fn resolve(setting: Option<&str>) -> String {
    match setting.filter(|s| locales().iter().any(|l| l == s)) {
        Some(s) => s.to_owned(),
        None => default_for(&sys_locale::get_locale().unwrap_or_default()).to_owned(),
    }
}

fn default_for(os: &str) -> &'static str {
    match os.split(['-', '_']).next() {
        Some(l) if l.eq_ignore_ascii_case("ja") => "ja",
        _ => "en",
    }
}

/// 言語の、その言語での名前。
pub fn native_name(locale: &str) -> SharedString {
    SharedString::from(t!("language.name", locale = locale).into_owned())
}

pub fn mark_name(m: &Mark) -> SharedString {
    match (&m.name, m.builtin()) {
        (Some(n), _) => n.clone().into(),
        (None, Some(key)) => t!(format!("mark.{key}")).into_owned().into(),
        (None, None) => "".into(),
    }
}

/// 一覧に出す短い日付。
pub fn short_date(at: DateTime<Local>) -> SharedString {
    let now = Local::now();
    if at.date_naive() == now.date_naive() {
        tr!("date.today")
    } else if at.year() == now.year() {
        at.format(&t!("date.this_year")).to_string().into()
    } else {
        at.format(&t!("date.other_year")).to_string().into()
    }
}

/// キャッシュにある日時（UTCの文字列）から。
pub fn short_date_from(s: &str) -> SharedString {
    DateTime::parse_from_rfc3339(s)
        .map_or_else(|_| "".into(), |d| short_date(d.with_timezone(&Local)))
}

#[cfg(test)]
mod tests {
    use super::default_for;

    #[test]
    fn only_japanese_systems_start_in_japanese() {
        for (os, expected) in [
            ("ja-JP", "ja"),
            ("ja_JP.UTF-8", "ja"),
            ("en-US", "en"),
            ("ko-KR", "en"),
            ("zh-Hans-CN", "en"),
            ("", "en"),
        ] {
            assert_eq!(default_for(os), expected, "{os}");
        }
    }
}
