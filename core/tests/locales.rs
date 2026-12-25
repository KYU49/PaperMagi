//! どの言語でも文言が揃っていて、差し込む値の名前が一致していることを確かめる。

use std::collections::{BTreeMap, BTreeSet};

type Messages = BTreeMap<String, String>;

fn load() -> BTreeMap<String, Messages> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../locales");
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .map(|p| {
            let table: BTreeMap<String, Messages> =
                toml::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            let messages = table
                .into_iter()
                .flat_map(|(s, m)| m.into_iter().map(move |(k, v)| (format!("{s}.{k}"), v)))
                .collect();
            (p.file_stem().unwrap().to_string_lossy().into(), messages)
        })
        .collect()
}

fn placeholders(s: &str) -> BTreeSet<&str> {
    s.split("%{")
        .skip(1)
        .filter_map(|p| p.split('}').next())
        .collect()
}

#[test]
fn every_language_matches_japanese() {
    let all = load();
    let ja = &all["ja"];
    for (lang, messages) in &all {
        for (key, text) in messages {
            let base = ja
                .get(key)
                .unwrap_or_else(|| panic!("{lang}: {key} は ja.toml にない"));
            assert_eq!(placeholders(text), placeholders(base), "{lang}: {key}");
        }
    }
    // 英語は、ほかの言語に訳がないときにも使うので、必ず全部そろえる
    assert!(
        ja.keys().eq(all["en"].keys()),
        "ja.toml と en.toml の項目が違う"
    );
}

/// コードで使っている項目が、文言のファイルにすべてあること。
#[test]
fn every_key_in_code_exists() {
    let ja = &load()["ja"];
    let key = regex::Regex::new(r#"\b(?:tr?!|tr)\(\s*"([a-z_]+\.[a-z_]+)""#).unwrap();
    let mut used = BTreeSet::new();
    let mut dirs: Vec<std::path::PathBuf> = [
        "core/src",
        "pdf/src",
        "desktop/src",
        "app/src",
        "web/src",
        "web/app/src",
    ]
    .iter()
    .map(|d| concat!(env!("CARGO_MANIFEST_DIR"), "/../").to_owned() + d)
    .map(Into::into)
    .collect();
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            // `web/app/src/worker/pkg` は、ビルドで作られるもの
            if path.is_dir() && !path.ends_with("worker/pkg") {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e == "rs" || e == "ts" || e == "tsx")
            {
                let code = std::fs::read_to_string(&path).unwrap();
                used.extend(key.captures_iter(&code).map(|c| c[1].to_owned()));
            }
        }
    }
    let missing: Vec<_> = used.iter().filter(|k| !ja.contains_key(*k)).collect();
    assert!(missing.is_empty(), "文言がない: {missing:?}");
    // 名前を組み立てて使う項目
    let built = |k: &str| {
        ["mark.", "field.", "language.", "scope.recently_added"]
            .iter()
            .any(|p| k.starts_with(p))
    };
    let unused: Vec<_> = ja
        .keys()
        .filter(|k| !used.contains(*k) && !built(k))
        .collect();
    assert!(unused.is_empty(), "使っていない文言: {unused:?}");
}

#[test]
fn errors_follow_the_language() {
    let e = papermagi_core::Error::NotFound("a.pdf".into());
    papermagi_core::set_locale("ja");
    assert_eq!(e.to_string(), "ファイルが見つかりません: a.pdf");
    papermagi_core::set_locale("en");
    assert_eq!(e.to_string(), "File not found: a.pdf");
    assert!(papermagi_core::locales().contains(&"ja".to_owned()));
}
