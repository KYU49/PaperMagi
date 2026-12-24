//! 実際に起動して、標準入出力でやり取りする。

use papermagi_core::{
    cache::Cache,
    library::{ImportAction, Library},
    model::Paper,
    storage::{StorageBackend, local_fs::LocalFsBackend},
    sync::FolderSyncCoordinator,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Arc,
};
use uuid::Uuid;

/// ラベル「遺伝子/RNA」を付けた論文が1件ある同期フォルダを作る。
async fn library(folder: &Path) -> Paper {
    std::fs::create_dir_all(folder).unwrap();
    let storage: Arc<dyn StorageBackend> = Arc::new(LocalFsBackend::new(folder).unwrap());
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let (lib, _) = Library::open(storage, sync, cache, Uuid::new_v4())
        .await
        .unwrap();
    let pdf = format!(
        "{}/../core/tests/fixtures/paper.pdf",
        env!("CARGO_MANIFEST_DIR")
    );
    let c = lib
        .prepare_import(std::fs::read(pdf).unwrap(), "paper.pdf", None)
        .await
        .unwrap();
    let paper = lib.commit_import(c, ImportAction::CreateNew).await.unwrap();
    lib.add_label(paper.id, "遺伝子/RNA").await.unwrap();
    paper
}

/// フォルダの中の全てのファイルと内容。
fn contents(dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            contents(&path, out);
        } else {
            out.insert(path.display().to_string(), std::fs::read(&path).unwrap());
        }
    }
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u32,
    /// 2026-07-28版では、版と相手の情報を毎回送る。
    meta: Option<Value>,
}

impl Client {
    fn start(folder: &Path, data: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_papermagi-mcp"))
            .args(["--library".as_ref(), folder.as_os_str()])
            .args(["--data-dir".as_ref(), data.as_os_str()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            id: 0,
            meta: None,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn request(&mut self, method: &str, mut params: Value) -> Value {
        self.id += 1;
        if let Some(meta) = &self.meta {
            params["_meta"] = meta.clone();
        }
        self.send(json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params }));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], self.id, "{answer}");
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    /// ツールを呼び、失敗したかどうかと、返ってきた文を返す。
    fn call(&mut self, name: &str, arguments: Value) -> (bool, String) {
        let r = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let text = r["content"][0]["text"].as_str().unwrap().to_owned();
        (r["isError"] == true, text)
    }

    fn json(&mut self, name: &str, arguments: Value) -> Value {
        let (failed, text) = self.call(name, arguments);
        assert!(!failed, "{text}");
        serde_json::from_str(&text).unwrap()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn agents_can_search_and_read() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, data) = (dir.path().join("lib"), dir.path().join("data"));
    let paper = library(&folder).await;
    let mut before = BTreeMap::new();
    contents(&folder, &mut before);

    let mut c = Client::start(&folder, &data);
    let info = c.request(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        }),
    );
    assert_eq!(info["protocolVersion"], "2025-06-18");
    assert_eq!(info["serverInfo"]["name"], "papermagi");
    assert!(info["instructions"].as_str().unwrap().contains("DOI"));
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    let tools = c.request("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    let expected = [
        "get_paper_metadata",
        "list_labels",
        "read_paper_content",
        "search_papers",
    ];
    assert_eq!(names, expected);
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );

    let found = c.json("search_papers", json!({ "query": "siRNA" }));
    assert_eq!(found["total"], 1);
    assert_eq!(found["papers"][0]["paper_id"], paper.id.to_string());
    let passage = &found["papers"][0]["passages"][0];
    assert_eq!(passage["page"], 1);
    assert!(passage["text"].as_str().unwrap().contains("siRNA"));
    let none = c.json(
        "search_papers",
        json!({ "query": "siRNA", "year_from": 2999 }),
    );
    assert_eq!(none["total"], 0);

    let id = json!({ "paper_id": paper.id });
    let meta = c.json("get_paper_metadata", id.clone());
    assert_eq!(meta["biblio"]["doi"], "10.1234/papermagi.2026.001");
    assert_eq!(meta["files"][0]["readable"], true);
    let (failed, text) = c.call("read_paper_content", id);
    assert!(!failed && text.contains("[1ページ / 全") && text.contains("siRNA"));

    // 間違いは、AIが直せるように文で返す
    for (tool, arguments) in [
        ("get_paper_metadata", json!({ "paper_id": "x" })),
        ("get_paper_metadata", json!({ "paper_id": Uuid::nil() })),
        (
            "read_paper_content",
            json!({ "paper_id": paper.id, "start_page": 99 }),
        ),
        (
            "read_paper_content",
            json!({ "paper_id": paper.id, "translated": true }),
        ),
        ("search_papers", json!({ "label": "ない" })),
    ] {
        let (failed, text) = c.call(tool, arguments);
        assert!(failed, "{tool}: {text}");
    }

    let mut after = BTreeMap::new();
    contents(&folder, &mut after);
    assert!(before == after, "同期フォルダに書き込んでいる");
}

#[tokio::test]
async fn works_without_initialize() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, data) = (dir.path().join("lib"), dir.path().join("data"));
    library(&folder).await;
    let mut c = Client::start(&folder, &data);
    c.meta = Some(json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    }));
    let info = c.request("server/discover", json!({}));
    let versions = info["supportedVersions"].as_array().unwrap();
    assert!(versions.contains(&json!("2026-07-28")));
    let labels = c.json("list_labels", json!({}));
    assert_eq!(
        labels,
        json!([
            { "label": "遺伝子", "papers": 1 },
            { "label": "遺伝子/RNA", "papers": 1 },
        ])
    );
    let found = c.json("search_papers", json!({ "label": "rna" }));
    assert_eq!(found["total"], 1);
}

/// 間違ったフォルダに、ライブラリを作らない。
#[test]
fn refuses_other_folders() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_papermagi-mcp"))
        .args(["--library".as_ref(), dir.path().as_os_str()])
        .args(["--data-dir".as_ref(), dir.path().join("data").as_os_str()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!dir.path().join("library.json").exists());
}
