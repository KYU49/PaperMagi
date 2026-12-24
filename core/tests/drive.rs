//! Google Driveでの読み書き。通信は、メモリの中の模擬のDriveに差し替える。

use async_trait::async_trait;
use papermagi_core::{
    Error, Result,
    cache::Cache,
    library::{ImportAction, Library},
    model::{Biblio, Paper, now},
    repository::layout,
    storage::{
        RelPath, StorageBackend,
        drive::{DriveBackend, DriveClient, Request, Response, default_folder, find_libraries},
    },
    sync::FolderSyncCoordinator,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

#[derive(Clone, Default)]
struct Item {
    name: String,
    parent: String,
    folder: bool,
    trashed: bool,
    data: Vec<u8>,
    modified: u32,
}

#[derive(Default)]
struct Google {
    items: HashMap<String, Item>,
    changes: Vec<String>,
    sessions: HashMap<String, (Option<String>, Value)>,
    clock: u32,
    log: Vec<String>,
    /// 次から返す失敗。
    failures: Vec<(u16, &'static str)>,
    renewed: usize,
    slept: usize,
}

impl Google {
    fn id(&mut self) -> String {
        self.clock += 1;
        format!("id{:05}", self.clock)
    }

    fn touch(&mut self, id: &str) {
        self.clock += 1;
        let clock = self.clock;
        self.items.get_mut(id).unwrap().modified = clock;
        self.changes.push(id.into());
    }

    fn put(&mut self, parent: &str, name: &str, folder: bool, data: &[u8]) -> String {
        let id = self.id();
        let item = Item {
            name: name.into(),
            parent: parent.into(),
            folder,
            data: data.into(),
            ..Default::default()
        };
        self.items.insert(id.clone(), item);
        self.touch(&id);
        id
    }

    fn file(&self, id: &str) -> Value {
        let i = &self.items[id];
        let kind = match (i.folder, i.name.ends_with(".gdoc")) {
            (true, _) => "application/vnd.google-apps.folder",
            (_, true) => "application/vnd.google-apps.document",
            _ => "text/plain",
        };
        let mut f = json!({
            "id": id, "name": i.name, "parents": [i.parent], "mimeType": kind,
            "trashed": i.trashed, "modifiedTime": format!("{:08}", i.modified),
        });
        if !i.folder {
            let hash = Sha256::digest(&i.data);
            f["md5Checksum"] = json!(format!("{hash:x}")[..32]);
            f["size"] = json!(i.data.len().to_string());
        }
        f
    }

    fn update(&mut self, id: Option<&str>, meta: &Value, data: Option<&[u8]>) -> Value {
        let id = match id {
            Some(id) => id.to_owned(),
            None => {
                let folder = meta["mimeType"]
                    .as_str()
                    .is_some_and(|m| m.contains("folder"));
                let parent = meta["parents"][0].as_str().unwrap().to_owned();
                self.put(&parent, meta["name"].as_str().unwrap(), folder, &[])
            }
        };
        let item = self.items.get_mut(&id).unwrap();
        if let Some(n) = meta["name"].as_str() {
            item.name = n.into();
        }
        if let Some(t) = meta["trashed"].as_bool() {
            item.trashed = t;
        }
        if let Some(d) = data {
            item.data = d.into();
        }
        self.touch(&id);
        self.file(&id)
    }

    fn matches(&self, id: &str, q: &str) -> bool {
        let i = &self.items[id];
        q.split(" and ").all(|c| {
            let value = c.split('\'').nth(1).unwrap_or_default();
            match c {
                "trashed = false" => !i.trashed,
                "'me' in owners" => true,
                _ if c.ends_with("in parents") => i.parent == value,
                _ if c.starts_with("name = ") => i.name == value,
                _ if c.starts_with("mimeType = ") => i.folder,
                _ => panic!("知らない条件: {c}"),
            }
        })
    }

    fn respond(&mut self, r: &Request) -> (u16, Option<String>, Vec<u8>) {
        let (path, query) = r.url.split_once('?').unwrap_or((&r.url, ""));
        let path = path.strip_prefix("https://www.googleapis.com/").unwrap();
        self.log.push(format!("{} {path}", r.method));
        if let Some((status, reason)) = self.failures.pop() {
            let body = json!({"error": {"message": reason, "errors": [{"reason": reason}]}});
            return (status, None, body.to_string().into_bytes());
        }
        let args: HashMap<&str, String> = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k, decode(v)))
            .collect();
        let body = r.body.clone().unwrap_or_default();
        let json = || serde_json::from_slice::<Value>(&body).unwrap_or_default();
        let ok = |v: Value| (200, None, v.to_string().into_bytes());
        if path == "drive/v3/changes/startPageToken" {
            return ok(json!({ "startPageToken": self.changes.len().to_string() }));
        }
        if path == "drive/v3/changes" {
            // 2件ずつ返して、続きの読み方も確かめる
            let from: usize = args["pageToken"].parse().unwrap();
            let to = (from + 2).min(self.changes.len());
            let list: Vec<Value> = self.changes[from..to]
                .iter()
                .map(|id| match self.items.contains_key(id) {
                    true => json!({"fileId": id, "removed": false, "file": self.file(id)}),
                    false => json!({"fileId": id, "removed": true}),
                })
                .collect();
            let next = if to < self.changes.len() {
                "nextPageToken"
            } else {
                "newStartPageToken"
            };
            return ok(json!({ "changes": list, next: to.to_string() }));
        }
        if let Some(session) = path.strip_prefix("session/") {
            let (id, meta) = self.sessions.remove(session).unwrap();
            return ok(self.update(id.as_deref(), &meta, Some(&body)));
        }
        let upload = path.starts_with("upload/");
        let id = path.rsplit_once("files/").map(|(_, id)| id.to_owned());
        if let Some(id) = &id
            && !self.items.contains_key(id)
        {
            return (404, None, vec![]);
        }
        match (r.method, id, args.get("uploadType").map(String::as_str)) {
            ("GET", None, _) => {
                let mut found: Vec<_> = self.items.keys().cloned().collect();
                found.retain(|id| self.matches(id, &args["q"]));
                found.sort();
                let from: usize = args.get("pageToken").map_or(0, |t| t.parse().unwrap());
                let page = found.iter().skip(from).take(3);
                let files: Vec<_> = page.map(|id| self.file(id)).collect();
                let mut out = json!({ "files": files });
                if from + 3 < found.len() {
                    out["nextPageToken"] = json!((from + 3).to_string());
                }
                ok(out)
            }
            ("GET", Some(id), _) if args.contains_key("alt") => {
                (200, None, self.items[&id].data.clone())
            }
            ("GET", Some(id), _) => ok(self.file(&id)),
            ("POST" | "PATCH", id, Some("resumable")) => {
                let key = self.id();
                self.sessions.insert(key.clone(), (id, json()));
                let at = format!("https://www.googleapis.com/session/{key}");
                (200, Some(at), vec![])
            }
            ("PATCH", id, Some("media")) => ok(self.update(id.as_deref(), &json!({}), Some(&body))),
            ("POST", None, Some("multipart")) => {
                let kind = r.content_type.as_deref().unwrap();
                let boundary = kind.split_once("boundary=").unwrap().1;
                let split =
                    |b: &[u8], at: &[u8]| b.windows(at.len()).position(|w| w == at).unwrap();
                let start = split(&body, b"\r\n\r\n") + 4;
                let end = start + split(&body[start..], b"\r\n--");
                let meta: Value = serde_json::from_slice(&body[start..end]).unwrap();
                let data = end + 2 + split(&body[end + 2..], b"\r\n\r\n") + 4;
                let last = body.len() - format!("\r\n--{boundary}--").len();
                ok(self.update(None, &meta, Some(&body[data..last])))
            }
            ("POST" | "PATCH", id, None) if !upload => {
                if let (Some(id), Some(to)) = (&id, args.get("addParents")) {
                    let item = self.items.get_mut(id).unwrap();
                    assert_eq!(item.parent, args["removeParents"]);
                    item.parent = to.clone();
                }
                ok(self.update(id.as_deref(), &json(), None))
            }
            other => panic!("知らない操作: {other:?} {path}"),
        }
    }
}

fn decode(s: &str) -> String {
    let mut out = vec![];
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[derive(Default)]
struct Fake(Mutex<Google>);

#[async_trait]
impl DriveClient for Fake {
    async fn token(&self, renew: bool) -> Result<String> {
        let mut g = self.0.lock().unwrap();
        g.renewed += usize::from(renew);
        Ok(format!("t{}", g.renewed))
    }
    async fn send(&self, _token: &str, r: &Request) -> Result<Response> {
        let (status, location, body) = self.0.lock().unwrap().respond(r);
        Ok(Response {
            status,
            location,
            body,
        })
    }
    async fn sleep(&self, _millis: u64) {
        self.0.lock().unwrap().slept += 1;
    }
}

impl Fake {
    fn with<T>(&self, f: impl FnOnce(&mut Google) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
    /// 名前からID。捨てたものは除く。
    fn ids(&self, name: &str) -> Vec<String> {
        self.with(|g| {
            let found = g.items.iter().filter(|(_, i)| i.name == name && !i.trashed);
            found.map(|(id, _)| id.clone()).collect()
        })
    }
}

fn path(s: &str) -> RelPath {
    RelPath::new(s).unwrap()
}

async fn setup() -> (Arc<Fake>, String) {
    let g = Arc::new(Fake::default());
    let folder = default_folder(g.clone()).await.unwrap();
    (g, folder.id)
}

fn backend(g: &Arc<Fake>, root: &str) -> Arc<DriveBackend> {
    Arc::new(DriveBackend::new(g.clone(), root.into()))
}

/// 変更の記録は、短い間には続けて読まない。
async fn later() {
    tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
}

async fn library(storage: Arc<DriveBackend>) -> Library {
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let cache = Cache::in_memory().unwrap();
    let (lib, report) = Library::open(storage, sync, cache, Uuid::new_v4())
        .await
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    lib
}

async fn names(s: &DriveBackend, dir: &str) -> Vec<String> {
    let files = s.list_files(&path(dir)).await.unwrap();
    files.iter().map(|f| f.path.file_name().into()).collect()
}

#[tokio::test]
async fn reads_and_writes_like_a_folder() {
    let (g, root) = setup().await;
    let s = backend(&g, &root);
    assert!(matches!(
        s.read(&path("papers/a.json")).await,
        Err(Error::NotFound(_))
    ));
    let m = s.write_atomic(&path("papers/a.json"), b"1").await.unwrap();
    assert_eq!(s.read(&path("papers/a.json")).await.unwrap(), b"1");
    assert_eq!(s.metadata(&path("papers/a.json")).await.unwrap(), Some(m));
    s.write_atomic(&path("papers/a.json"), b"22").await.unwrap();
    s.write_atomic(&path("state/x/b.json"), b"3").await.unwrap();
    assert_eq!(g.ids("a.json").len(), 1);
    assert_eq!(names(&s, "papers").await, ["a.json"]);
    assert_eq!(
        s.list_dirs(&path("state")).await.unwrap(),
        [path("state/x")]
    );
    assert!(names(&s, "none").await.is_empty());

    s.rename(&path("papers/a.json"), &path("trash/c'd.json"))
        .await
        .unwrap();
    assert!(names(&s, "papers").await.is_empty());
    assert_eq!(s.read(&path("trash/c'd.json")).await.unwrap(), b"22");
    let taken = s
        .rename(&path("state/x/b.json"), &path("trash/c'd.json"))
        .await;
    assert!(taken.is_err());
    s.remove(&path("trash/c'd.json")).await.unwrap();
    s.remove(&path("trash/c'd.json")).await.unwrap();
    assert!(names(&s, "trash").await.is_empty());
    // 完全には消さず、Driveのゴミ箱に入れる
    assert!(g.with(|g| g.items.values().any(|i| i.trashed && i.data == b"22")));

    // 別の端末から開いても同じ
    let other = backend(&g, &root);
    assert_eq!(other.read(&path("state/x/b.json")).await.unwrap(), b"3");
    assert_eq!(default_folder(g.clone()).await.unwrap().id, root);
}

#[tokio::test]
async fn large_files_are_sent_in_another_way() {
    let (g, root) = setup().await;
    let s = backend(&g, &root);
    let big = vec![7u8; 5_000_001];
    let p = path("pdfs/big.pdf");
    s.write_atomic(&p, &big).await.unwrap();
    let mut changed = big.clone();
    changed.push(1);
    s.write_atomic(&p, &changed).await.unwrap();
    assert_eq!(g.ids("big.pdf").len(), 1);
    assert_eq!(backend(&g, &root).read(&p).await.unwrap(), changed);
    // 書いたばかりのPDFは、ダウンロードし直さない
    g.with(|g| g.log.clear());
    assert_eq!(s.read(&p).await.unwrap(), changed);
    let downloads = g.with(|g| g.log.iter().filter(|l| l.contains("files/")).count());
    assert_eq!(downloads, 0);
}

#[tokio::test]
async fn follows_changes_made_elsewhere() {
    let (g, root) = setup().await;
    let (a, b) = (backend(&g, &root), backend(&g, &root));
    a.write_atomic(&path("papers/1.json"), b"1").await.unwrap();
    a.write_atomic(&path("pdfs/1.pdf"), b"old").await.unwrap();
    assert_eq!(names(&b, "papers").await, ["1.json"]);
    assert_eq!(b.read(&path("pdfs/1.pdf")).await.unwrap(), b"old");

    a.write_atomic(&path("papers/2.json"), b"2").await.unwrap();
    a.write_atomic(&path("pdfs/1.pdf"), b"new").await.unwrap();
    a.write_atomic(&path("texts/1.txt"), b"t").await.unwrap();
    a.remove(&path("papers/1.json")).await.unwrap();
    // 同期クライアントのような、作り直して置き換える書き方
    let pdf = g.ids("1.pdf")[0].clone();
    g.with(|g| {
        let parent = g.items[&pdf].parent.clone();
        g.items.remove(&pdf);
        g.changes.push(pdf.clone());
        g.put(&parent, "1.pdf", false, b"newer");
        g.put(&parent, "x.gdoc", false, b"");
    });
    later().await;
    g.with(|g| g.log.clear());
    assert_eq!(names(&b, "papers").await, ["2.json"]);
    assert_eq!(names(&b, "texts").await, ["1.txt"]);
    assert_eq!(names(&b, "pdfs").await, ["1.pdf"]);
    assert_eq!(b.read(&path("pdfs/1.pdf")).await.unwrap(), b"newer");
    // 一覧を全部は読み直さない（読むのは、新しくできた `texts` だけ）
    let lists = g.with(|g| g.log.iter().filter(|l| *l == "GET drive/v3/files").count());
    assert_eq!(lists, 1);

    // フォルダの名前が変わったら、中のファイルも見えなくなる
    let papers = g.ids("papers")[0].clone();
    g.with(|g| g.update(Some(&papers), &json!({"name": "old"}), None));
    later().await;
    assert!(names(&b, "papers").await.is_empty());
    assert_eq!(names(&b, "old").await, ["2.json"]);

    // ライブラリごと捨てられたら、空ではなくエラーにする
    g.with(|g| g.update(Some(&root), &json!({"trashed": true}), None));
    later().await;
    assert!(b.list_files(&RelPath::root()).await.is_err());
    assert!(b.list_files(&RelPath::root()).await.is_err());
}

#[tokio::test]
async fn retries_and_explains_errors() {
    let (g, root) = setup().await;
    let s = backend(&g, &root);
    s.write_atomic(&path("a.json"), b"1").await.unwrap();
    // 後ろから順に返す
    g.with(|g| {
        g.failures = vec![
            (500, "backendError"),
            (403, "userRateLimitExceeded"),
            (401, "authError"),
        ]
    });
    assert_eq!(s.read(&path("a.json")).await.unwrap(), b"1");
    assert_eq!(g.with(|g| (g.renewed, g.slept)), (1, 2));

    g.with(|g| g.failures = vec![(403, "accessNotConfigured")]);
    let e = s.read(&path("a.json")).await.unwrap_err().to_string();
    assert!(e.contains("Google Drive API"), "{e}");
    // 作る途中で失敗したら、二重に作らないように、やり直さない
    g.with(|g| g.failures = vec![(500, "backendError")]);
    assert!(s.write_atomic(&path("b.json"), b"1").await.is_err());
    assert!(g.ids("b.json").is_empty());
}

#[tokio::test]
async fn whole_library_works_on_drive() {
    let (g, root) = setup().await;
    let a = library(backend(&g, &root)).await;
    let data = std::fs::read(format!(
        "{}/tests/fixtures/paper.pdf",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let c = a.prepare_import(data, "paper.pdf", None).await.unwrap();
    let p = a.commit_import(c, ImportAction::CreateNew).await.unwrap();
    let b = library(backend(&g, &root)).await;
    assert_eq!(b.counts().unwrap().all, 1);
    b.add_label(p.id, "RNA").await.unwrap();
    later().await;
    a.sync().await.unwrap();
    assert_eq!(a.repository().labels().await.unwrap().labels.len(), 1);
    a.trash_file(p.id, p.files[0].id).await.unwrap();
    // Driveのゴミ箱に入れるので、`trash` フォルダは作らない
    assert!(g.ids("trash").is_empty());

    let found = find_libraries(g.clone()).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((&*found[0].id, &*found[0].name), (&*root, "PaperLibrary"));
}

#[tokio::test]
async fn files_with_the_same_name_are_merged() {
    let (g, root) = setup().await;
    let s = backend(&g, &root);
    let lib = library(s.clone()).await;
    let paper = Paper::new(Biblio {
        title: "a".into(),
        ..Default::default()
    });
    let file = layout::paper(paper.id);
    lib.repository().write_json(&file, &paper).await.unwrap();
    // 2台が同時に作ると、同じ名前のファイルが2つできる
    let mut other = paper.clone();
    other.is_read_later = true;
    other.updated_at = now() + chrono::Duration::seconds(5);
    let folder = g.ids("papers")[0].clone();
    let data = serde_json::to_vec(&other).unwrap();
    let new = g.with(|g| g.put(&folder, file.file_name(), false, &data));
    later().await;
    assert_eq!(names(&s, "papers").await.len(), 2);
    let r = lib.sync().await.unwrap();
    assert_eq!((r.conflicts_resolved, r.errors.len()), (1, 0));
    // 新しい方のファイルに統合する
    assert_eq!(g.ids(file.file_name()), [new]);
    assert!(
        lib.repository()
            .paper(paper.id)
            .await
            .unwrap()
            .is_read_later
    );
}
