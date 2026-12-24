//! 実際のCrossrefの応答を使ったモックテスト。通信はしない。
//!
//! 応答は https://api.crossref.org/works/10.1038/nature12373 の内容を、
//! `core/tests/fixtures/crossref/10.1038_nature12373.json` に保存して使う。
//! 論文のデータなので `.gitignore` の対象にしている。cloneした直後はないので、各自で保存する。
//!
//! 取り込んだ結果を表示する:
//! `cargo test -p papermagi-core --test crossref_real -- --ignored --nocapture`

use async_trait::async_trait;
use papermagi_core::{
    Error, Result,
    cache::{Cache, ListQuery},
    filename, identifiers,
    library::Library,
    metadata::HttpClient,
    model::{Author, FileRole},
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use std::sync::Arc;
use uuid::Uuid;

const DOI: &str = "10.1038/nature12373";
const FILE: &str = "tests/fixtures/crossref/10.1038_nature12373.json";

/// Crossrefへの問い合わせにだけ、保存した応答を返す。
struct SavedResponse(String);

#[async_trait]
impl HttpClient for SavedResponse {
    async fn get(&self, url: &str) -> Result<String> {
        if url == format!("https://api.crossref.org/works/{DOI}") {
            Ok(self.0.clone())
        } else {
            Err(Error::MetadataNotFound(url.to_owned()))
        }
    }
}

#[tokio::test]
#[ignore = "応答のJSONはGitに含めないので、手元に置いてから実行する"]
async fn registers_and_shows_paper_from_saved_response() {
    let path = format!("{}/{FILE}", env!("CARGO_MANIFEST_DIR"));
    let body = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("Crossrefの応答を {path} に保存してください: {e}"));
    let http = SavedResponse(body);

    let storage: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let (lib, _) = Library::open(storage, sync, Cache::in_memory().unwrap(), Uuid::new_v4())
        .await
        .unwrap();

    // 利用者がDOIのURLを貼り付けたときと同じ流れ
    let id = identifiers::parse(&format!("https://doi.org/{DOI}")).unwrap();
    let paper = lib
        .add_by_identifier(&http, &id)
        .await
        .unwrap()
        .expect("重複はないはず");
    let b = &paper.biblio;

    let show = |s: &Option<String>| s.clone().unwrap_or_else(|| "（なし）".into());
    let authors: Vec<String> = b.authors.iter().map(Author::display).collect();
    println!("題名      : {}", b.title);
    println!("著者      : {}", authors.join(", "));
    println!("掲載誌    : {}", show(&b.container_title));
    println!("略誌名    : {}", show(&b.container_title_short));
    println!("出版日    : {:?}", b.issued);
    println!(
        "巻/号/頁  : {} / {} / {}",
        show(&b.volume),
        show(&b.issue),
        show(&b.page)
    );
    println!("出版社    : {}", show(&b.publisher));
    println!("種別      : {}", show(&b.csl_type));
    println!("DOI       : {}", show(&b.doi));
    println!("Abstract  : {}", show(&b.abstract_text));
    for (name, template) in filename::PRESETS {
        let stem = filename::stem(template, b, FileRole::Main).unwrap();
        println!("PDFの名前 : {stem}.pdf  ({name})");
    }

    assert_eq!(b.doi.as_deref(), Some(DOI));
    assert!(
        !b.title.is_empty() && !b.title.contains(['<', '>']),
        "{}",
        b.title
    );
    assert!(!authors.is_empty() && authors.iter().all(|a| !a.is_empty()));
    assert!(b.container_title.is_some() && b.issued.is_some());

    // 登録した論文が一覧に出て、題名で検索できる
    let rows = lib
        .list(&ListQuery {
            search: b.title.clone(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [paper.id]);
    if let Some(short) = &b.container_title_short {
        let q = ListQuery {
            search: short.clone(),
            ..Default::default()
        };
        assert_eq!(lib.list(&q).unwrap().len(), 1, "略誌名で検索できる");
    }
    // 同じDOIは二重に登録しない
    assert!(lib.add_by_identifier(&http, &id).await.unwrap().is_err());
}
