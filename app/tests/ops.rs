//! 画面からの操作を、画面と同じJSONで試す。

use papermagi_app::{App, EngineReader};
use papermagi_core::{
    Error, Result,
    cache::Cache,
    library::Library,
    metadata::HttpClient,
    storage::{StorageBackend, memory::MemoryBackend},
    sync::FolderSyncCoordinator,
};
use papermagi_pdf::PdfEngine;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

struct Offline;

#[async_trait::async_trait]
impl HttpClient for Offline {
    async fn get(&self, _: &str) -> Result<String> {
        Err(Error::Http("offline".into()))
    }
}

async fn app() -> (App, Arc<EngineReader>) {
    let storage: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::default());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let opened = Library::open(storage, sync, cache, Uuid::now_v7()).await;
    let reader = Arc::new(EngineReader::new(Some(PdfEngine::start().unwrap())));
    let app = App::new(opened.unwrap().0, Arc::new(Offline), reader.clone());
    (app, reader)
}

async fn run(app: &App, op: Value) -> Value {
    let result = app.run(&op.to_string()).await;
    serde_json::from_str(&result.unwrap_or_else(|e| panic!("{op}: {e}"))).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paper_from_import_to_highlight() {
    let (app, reader) = app().await;
    let pdf = include_bytes!("../../core/tests/fixtures/paper.pdf").to_vec();
    let added = app.import("paper.pdf", pdf.clone()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&added).unwrap()["added"],
        1,
        "{added}"
    );
    // 同じPDFは、扱いを聞く
    let again: Value = serde_json::from_str(&app.import("paper.pdf", pdf).await.unwrap()).unwrap();
    let token = &again["duplicate"]["token"];
    let skip = json!({ "op": "resolve_duplicate", "token": token, "choice": { "type": "skip" } });
    run(&app, skip).await;

    let list = json!({
        "op": "list", "scope": { "type": "all" }, "search": "", "sort": "added_at",
        "ascending": false,
    });
    let rows = run(&app, list).await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let id = &rows[0]["id"];
    run(
        &app,
        json!({ "op": "add_label", "ids": [id], "path": "RNA/siRNA" }),
    )
    .await;
    let state = run(&app, json!({ "op": "state" })).await;
    assert_eq!(state["counts"]["all"], 1);
    assert_eq!(state["labels"][1]["path"], "RNA/siRNA");

    let paper = run(&app, json!({ "op": "paper", "id": id })).await;
    let file = &paper["paper"]["files"][0]["id"];
    let open = json!({ "op": "open_pdf", "paper": id, "file": file });
    let opened = run(&app, open.clone()).await;
    let (doc, handle) = (&opened["doc"], opened["handle"].as_u64().unwrap() as u32);
    let image = reader.render(handle, 0, 200).await.unwrap();
    assert_eq!(image.bgra.len(), (image.width * image.height * 4) as usize);

    // 文字のある場所を選ぶ
    let lines = run(&app, json!({ "op": "lines", "doc": doc, "page": 0 })).await;
    let line: Vec<f64> = serde_json::from_value(lines[0].clone()).unwrap();
    let (x, y) = (line[0] + 3.0, line[1] + line[3] / 2.0);
    let word = run(
        &app,
        json!({ "op": "word", "doc": doc, "page": 0, "x": x, "y": y }),
    )
    .await;
    let text = word["text"].as_str().unwrap();
    assert!(!text.is_empty());
    let search = json!({
        "op": "search", "doc": doc, "page": 0, "query": text, "case_sensitive": false,
        "regex": false,
    });
    assert!(!run(&app, search).await.as_array().unwrap().is_empty());

    let title = lines[0].clone();
    let heading = json!({ "op": "heading", "doc": doc, "title": text, "page": 0, "y": title[1] });
    assert!(!run(&app, heading).await.as_array().unwrap().is_empty());
    let cited = run(&app, json!({ "op": "references", "doc": doc })).await;
    assert!(cited.is_array(), "{cited}");

    let now = "2026-12-25T00:00:00Z";
    let note = json!({
        "id": "n1", "file_id": file, "page": 1, "color": "#ffd400", "storage": "overlay",
        "kind": { "type": "highlight", "text": text,
                  "quads": [{ "x0": 50.0, "y0": 700.0, "x1": 120.0, "y1": 712.0 }] },
        "created_at": now, "updated_at": now,
    });
    let notes = run(&app, json!({ "op": "put_note", "paper": id, "note": note })).await;
    assert_eq!(notes[0]["kind"]["text"], text);
    let write = json!({ "op": "write_notes", "paper": id, "file": file, "reopen": true });
    let written = run(&app, write).await;
    assert!(written["drawn"]["n1"].is_string(), "{written}");

    run(&app, json!({ "op": "close_pdf", "doc": doc })).await;
    assert!(reader.render(handle, 0, 200).await.is_err());
    assert!(
        app.run(&json!({ "op": "ない操作" }).to_string())
            .await
            .is_err()
    );
}
