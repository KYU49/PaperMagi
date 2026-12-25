//! Google Drive APIで同期フォルダを読み書きする [`StorageBackend`]。
//!
//! Driveのファイルは、パスではなくIDで区別する。フォルダの一覧を覚えておき、パスとIDを対応させる。
//! 一覧は初めに1回だけ全部読み、あとは変更の記録（Changes API）で直す。
//!
//! 通信とログインは [`DriveClient`] に任せる。Web版ではブラウザの `fetch`、デスクトップ版では
//! `crate::drive` の実装を使う。

use super::{FileMeta, MaybeSendSync, RelPath, StorageBackend};
use crate::{Error, Result, model::now};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, stream};
use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const CHANGES: &str = "https://www.googleapis.com/drive/v3/changes";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
const FOLDER: &str = "application/vnd.google-apps.folder";
const FIELDS: &str = "id,name,mimeType,parents,trashed,md5Checksum,size,modifiedTime";

/// これより大きいファイルは、分けて送る方法（resumable）を使う決まりになっている。
const SIMPLE_LIMIT: usize = 5_000_000;
/// 変更の記録を、続けて何度も読まないための間隔（ミリ秒）。
const POLL_INTERVAL: i64 = 1_500;
/// 失敗したときに、やり直す回数。
const RETRIES: u32 = 5;
/// 覚えておくPDFの大きさの合計。注釈を書き込むたびにダウンロードしないため。
const BLOBS: usize = 96 << 20;
/// 初めにまとめて読むフォルダの数。
const PARALLEL: usize = 6;

/// 新しく作るときのフォルダの名前。
pub const FOLDER_NAME: &str = "PaperLibrary";

pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub content_type: Option<String>,
    pub body: Option<Vec<u8>>,
}

pub struct Response {
    pub status: u16,
    /// `Location` ヘッダー。
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Driveとの通信とログイン。
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait DriveClient: MaybeSendSync {
    /// アクセストークン。`renew` なら、手元のものは使えないので取り直す。
    async fn token(&self, renew: bool) -> Result<String>;
    /// 応答があれば、エラーの状態コードでも `Ok`。
    async fn send(&self, token: &str, request: &Request) -> Result<Response>;
    async fn sleep(&self, millis: u64);
}

/// Driveにあるライブラリのフォルダ。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct DriveFolder {
    pub id: String,
    pub name: String,
}

// ---- 応答の形 ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime_type: String,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    trashed: bool,
    md5_checksum: Option<String>,
    size: Option<String>,
    #[serde(default)]
    modified_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    file_id: Option<String>,
    #[serde(default)]
    removed: bool,
    file: Option<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeList {
    next_page_token: Option<String>,
    new_start_page_token: Option<String>,
    #[serde(default)]
    changes: Vec<Change>,
}

// ---- 覚えておく一覧 ----

#[derive(Clone)]
struct Entry {
    id: String,
    name: String,
    size: u64,
    revision: String,
    modified: String,
}

impl Entry {
    /// Googleドキュメントなど、中身をそのまま読めないものは `None`。
    fn new(f: File) -> Option<Self> {
        if f.mime_type.starts_with("application/vnd.google-apps") {
            return None;
        }
        Some(Self {
            revision: f.md5_checksum.unwrap_or_else(|| f.modified_time.clone()),
            id: f.id,
            name: f.name,
            size: f.size.and_then(|s| s.parse().ok()).unwrap_or_default(),
            modified: f.modified_time,
        })
    }

    fn meta(&self, path: RelPath) -> FileMeta {
        FileMeta {
            path,
            size: self.size,
            revision: self.revision.clone(),
        }
    }
}

struct Dir {
    id: String,
    files: HashMap<String, Entry>,
    /// 名前とID。同じ名前のフォルダは、IDの小さい方だけを使う。
    dirs: Vec<(String, String)>,
    /// 名前からID。ファイルが変わったら作り直す。
    names: Option<HashMap<String, String>>,
}

impl Dir {
    /// Driveには、同じ名前のファイルをいくつも置ける。2つ目からは、同期サービスの競合コピーと
    /// 同じ形の名前（`x (1).json`）に見せて、`sync::conflict` に統合してもらう。
    ///
    /// いちばん新しいものを元の名前にする。同期クライアントは、上書きを「新しいファイルを作って
    /// 古いものを消す」形で行うことがあり、古い方に書くと、書いたものが一緒に消えるため。
    fn names(&mut self) -> &HashMap<String, String> {
        let files = &self.files;
        self.names.get_or_insert_with(|| {
            let mut sorted: Vec<&Entry> = files.values().collect();
            sorted.sort_by(|a, b| (&b.modified, &b.id).cmp(&(&a.modified, &a.id)));
            let mut names: HashMap<String, String> = HashMap::new();
            let mut extra = vec![];
            for e in sorted {
                if names.contains_key(&e.name) {
                    extra.push(e);
                } else {
                    names.insert(e.name.clone(), e.id.clone());
                }
            }
            for e in extra {
                let (stem, extension) = match e.name.rsplit_once('.') {
                    Some((s, x)) => (s, format!(".{x}")),
                    None => (e.name.as_str(), String::new()),
                };
                let name = (1..)
                    .map(|n| format!("{stem} ({n}){extension}"))
                    .find(|n| !names.contains_key(n))
                    .expect("終わりのない列なので必ず見つかる");
                names.insert(name, e.id.clone());
            }
            names
        })
    }

    fn find(&mut self, name: &str) -> Option<&Entry> {
        let id = self.names().get(name)?.clone();
        self.files.get(&id)
    }

    fn put(&mut self, e: Entry) {
        self.files.insert(e.id.clone(), e);
        self.names = None;
    }

    fn take(&mut self, id: &str) {
        if self.files.remove(id).is_some() {
            self.names = None;
        }
    }
}

#[derive(Default)]
struct Index {
    /// 読み終わったフォルダ。パスで引く。
    dirs: HashMap<String, Dir>,
    /// 次に変更の記録を読む位置。
    page: Option<String>,
    polled: Option<DateTime<Utc>>,
}

fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

impl Index {
    /// 変更の記録を1件反映する。ライブラリのフォルダそのものがなくなったら `false`。
    fn apply(&mut self, change: Change) -> bool {
        let Some(id) = change
            .file_id
            .or(change.file.as_ref().map(|f| f.id.clone()))
        else {
            return true;
        };
        let file = change.file.filter(|f| !change.removed && !f.trashed);
        if self.dirs.get("").is_some_and(|d| d.id == id) {
            return file.is_some();
        }
        for d in self.dirs.values_mut() {
            d.take(&id);
            d.dirs.retain(|(_, i)| *i != id);
        }
        let moved = self.dirs.iter().find(|(_, d)| d.id == id);
        let moved = moved.map(|(path, _)| path.clone());
        let parent = file.as_ref().and_then(|f| {
            let mut found = self.dirs.iter().filter(|(_, d)| f.parents.contains(&d.id));
            found.next().map(|(path, _)| path.clone())
        });
        // フォルダの名前や場所が変わったら、その中は次に使うときに読み直す
        if let Some(old) = moved {
            let same = match (&file, &parent) {
                (Some(f), Some(p)) => child(p, &f.name) == old,
                _ => false,
            };
            if !same {
                let inside = format!("{old}/");
                self.dirs
                    .retain(|path, _| *path != old && !path.starts_with(&inside));
            }
        }
        let (Some(f), Some(parent)) = (file, parent) else {
            return true;
        };
        let Some(d) = self.dirs.get_mut(&parent) else {
            return true;
        };
        if f.mime_type == FOLDER {
            add_dir(&mut d.dirs, f.name, f.id);
        } else if let Some(e) = Entry::new(f) {
            d.put(e);
        }
        true
    }
}

fn add_dir(dirs: &mut Vec<(String, String)>, name: String, id: String) {
    match dirs.iter_mut().find(|(n, _)| *n == name) {
        Some(d) => d.1 = std::cmp::min(std::mem::take(&mut d.1), id),
        None => dirs.push((name, id)),
    }
}

// ---- 通信 ----

/// URLの引数に入れるためのエスケープ。
pub(crate) fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn url(base: &str, query: &[(&str, &str)]) -> String {
    let query: Vec<_> = query
        .iter()
        .map(|(k, v)| format!("{k}={}", escape(v)))
        .collect();
    format!("{base}?{}", query.join("&"))
}

/// 検索の条件に入れる文字列。
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, x)| x) {
        Some("json") => "application/json",
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "csl") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// Googleが返すエラーの種類（`accessNotConfigured` など）。
fn reasons(body: &[u8]) -> (String, String) {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let e = &v["error"];
    let mut all = vec![];
    for list in [&e["errors"], &e["details"]] {
        for x in list.as_array().into_iter().flatten() {
            all.extend(x["reason"].as_str().map(str::to_owned));
        }
    }
    let message = e["message"].as_str().unwrap_or_default().to_owned();
    (all.join(" "), message)
}

fn limited(reasons: &str) -> bool {
    ["rateLimitExceeded", "userRateLimitExceeded"]
        .iter()
        .any(|r| reasons.contains(r))
}

fn api_error(r: &Response) -> Error {
    let (reasons, message) = reasons(&r.body);
    let has = |list: &[&str]| list.iter().any(|x| reasons.contains(x));
    let text = if has(&["accessNotConfigured", "SERVICE_DISABLED"]) {
        t!("drive_error.api_disabled")
    } else if has(&["insufficientPermissions", "ACCESS_TOKEN_SCOPE_INSUFFICIENT"]) {
        t!("drive_error.scope")
    } else if has(&["storageQuotaExceeded"]) {
        t!("drive_error.full")
    } else if r.status == 401 {
        t!("drive_error.expired")
    } else {
        let detail = if message.is_empty() {
            format!("HTTP {}", r.status)
        } else {
            message
        };
        t!("drive_error.other", detail = detail)
    };
    Error::Invalid(text.into_owned())
}

/// 失敗したらやり直す通信。
#[derive(Clone)]
struct Api(Arc<dyn DriveClient>);

impl Api {
    /// 状態コードが2xxでなければエラー。404は `None`。
    ///
    /// `repeatable` でなければ、届いたかどうか分からない失敗ではやり直さない。
    async fn send(&self, request: Request, repeatable: bool) -> Result<Option<Response>> {
        let mut renewed = false;
        let mut attempt = 0;
        loop {
            let token = self.0.token(false).await?;
            let result = self.0.send(&token, &request).await;
            attempt += 1;
            let again = match &result {
                Ok(r) if (200..300).contains(&r.status) => return result.map(Some),
                Ok(r) if r.status == 404 => return Ok(None),
                Ok(r) if r.status == 401 && !renewed => {
                    renewed = true;
                    self.0.token(true).await?;
                    continue;
                }
                Ok(r) if r.status == 429 => true,
                Ok(r) if r.status == 403 => limited(&reasons(&r.body).0),
                Ok(r) => r.status >= 500 && repeatable,
                Err(_) => repeatable,
            };
            if !again || attempt >= RETRIES {
                return Err(match result {
                    Ok(r) => api_error(&r),
                    Err(e) => e,
                });
            }
            self.0.sleep(400 << attempt).await;
        }
    }

    async fn json<T: for<'a> Deserialize<'a>>(
        &self,
        request: Request,
        repeatable: bool,
    ) -> Result<T> {
        let r = self.send(request, repeatable).await?;
        let r = r.ok_or_else(|| Error::NotFound(FOLDER_NAME.into()))?;
        parse(&r)
    }

    async fn get<T: for<'a> Deserialize<'a>>(&self, url: String) -> Result<T> {
        let request = Request {
            method: "GET",
            url,
            content_type: None,
            body: None,
        };
        self.json(request, true).await
    }

    async fn query(&self, q: &str) -> Result<Vec<File>> {
        let fields = format!("nextPageToken,files({FIELDS})");
        let mut out = vec![];
        let mut page = String::new();
        loop {
            let mut query = vec![("q", q), ("fields", &*fields), ("pageSize", "1000")];
            if !page.is_empty() {
                query.push(("pageToken", &page));
            }
            let list: FileList = self.get(url(FILES, &query)).await?;
            out.extend(list.files);
            match list.next_page_token {
                Some(next) => page = next,
                None => return Ok(out),
            }
        }
    }

    async fn create_folder(&self, parent: &str, name: &str) -> Result<String> {
        let body = json!({ "name": name, "mimeType": FOLDER, "parents": [parent] });
        let request = metadata_request("POST", url(FILES, &[("fields", "id")]), &body);
        let f: File = self.json(request, false).await?;
        Ok(f.id)
    }

    async fn download(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let request = Request {
            method: "GET",
            url: url(&format!("{FILES}/{}", escape(id)), &[("alt", "media")]),
            content_type: None,
            body: None,
        };
        Ok(self.send(request, true).await?.map(|r| r.body))
    }

    /// 内容を送る。`id` があれば上書き、なければ `metadata` のファイルを作る。
    /// 上書きするファイルがなくなっていたら `None`。
    async fn upload(
        &self,
        id: Option<&str>,
        metadata: &Value,
        kind: &'static str,
        data: &[u8],
    ) -> Result<Option<File>> {
        let (method, base) = match id {
            Some(id) => ("PATCH", format!("{UPLOAD}/{}", escape(id))),
            None => ("POST", UPLOAD.to_owned()),
        };
        let target = |how| url(&base, &[("uploadType", how), ("fields", FIELDS)]);
        let result = if data.len() > SIMPLE_LIMIT {
            let start = metadata_request(method, target("resumable"), metadata);
            // 始めるだけなら、やり直しても余分なファイルはできない
            let Some(started) = self.send(start, true).await? else {
                return Ok(None);
            };
            let session = started
                .location
                .ok_or_else(|| Error::Http("Location".into()))?;
            let request = Request {
                method: "PUT",
                url: session,
                content_type: Some(kind.into()),
                body: Some(data.to_vec()),
            };
            self.send(request, id.is_some()).await?
        } else if id.is_some() {
            let request = Request {
                method,
                url: target("media"),
                content_type: Some(kind.into()),
                body: Some(data.to_vec()),
            };
            self.send(request, true).await?
        } else {
            let boundary = format!("papermagi-{}", uuid::Uuid::new_v4().simple());
            let mut body = format!(
                "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n\
                 --{boundary}\r\nContent-Type: {kind}\r\n\r\n"
            )
            .into_bytes();
            body.extend_from_slice(data);
            body.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
            let request = Request {
                method,
                url: target("multipart"),
                content_type: Some(format!("multipart/related; boundary={boundary}")),
                body: Some(body),
            };
            self.send(request, false).await?
        };
        result.map(|r| parse(&r)).transpose()
    }
}

fn metadata_request(method: &'static str, url: String, body: &Value) -> Request {
    Request {
        method,
        url,
        content_type: Some("application/json; charset=UTF-8".into()),
        body: Some(body.to_string().into_bytes()),
    }
}

fn parse<T: for<'a> Deserialize<'a>>(r: &Response) -> Result<T> {
    serde_json::from_slice(&r.body).map_err(|e| Error::Http(e.to_string()))
}

// ---- ライブラリを探す ----

/// Driveにあるライブラリ。新しく使われたものから並べる。
///
/// 同期クライアントを使うデスクトップ版が、好きな名前のフォルダに作ったものも見つける。
pub async fn find_libraries(client: Arc<dyn DriveClient>) -> Result<Vec<DriveFolder>> {
    let api = Api(client);
    let q = "name = 'library.json' and trashed = false and 'me' in owners";
    let mut out: Vec<DriveFolder> = vec![];
    for f in api.query(q).await? {
        let Some(parent) = f.parents.first() else {
            continue;
        };
        if out.iter().any(|x| x.id == *parent) {
            continue;
        }
        // 他のソフトの `library.json` かもしれない
        let data = api.download(&f.id).await?.unwrap_or_default();
        let info: Value = serde_json::from_slice(&data).unwrap_or_default();
        if !info["library_id"].is_string() {
            continue;
        }
        let base = format!("{FILES}/{}", escape(parent));
        let folder: File = api
            .get(url(&base, &[("fields", "id,name,trashed")]))
            .await?;
        if !folder.trashed {
            out.push(DriveFolder {
                id: folder.id,
                name: folder.name,
            });
        }
    }
    Ok(out)
}

/// マイドライブの直下の `PaperLibrary`。なければ作る。
pub async fn default_folder(client: Arc<dyn DriveClient>) -> Result<DriveFolder> {
    let api = Api(client);
    let q = format!(
        "name = {} and mimeType = '{FOLDER}' and 'root' in parents and trashed = false",
        quote(FOLDER_NAME)
    );
    let found = api.query(&q).await?.into_iter().map(|f| f.id).min();
    let id = match found {
        Some(id) => id,
        None => api.create_folder("root", FOLDER_NAME).await?,
    };
    Ok(DriveFolder {
        id,
        name: FOLDER_NAME.into(),
    })
}

// ---- 読み書き ----

/// 取得したPDFを、アプリを終了しても残しておく場所。いつ消えてもよい。
pub trait BlobStore: MaybeSendSync {
    fn get(&self, revision: &str) -> Option<Vec<u8>>;
    fn put(&self, revision: &str, data: &[u8]);
}

pub struct DriveBackend {
    api: Api,
    root: String,
    index: async_lock::Mutex<Index>,
    /// 使ったばかりのPDF。`revision` で引く。
    blobs: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
    store: Option<Box<dyn BlobStore>>,
}

impl DriveBackend {
    /// `root` は、ライブラリのフォルダのID。
    pub fn new(client: Arc<dyn DriveClient>, root: String) -> Self {
        Self {
            api: Api(client),
            root,
            index: Default::default(),
            blobs: Default::default(),
            store: None,
        }
    }

    /// 使ったPDFを `store` にも残す。
    pub fn with_store(mut self, store: impl BlobStore + 'static) -> Self {
        self.store = Some(Box::new(store));
        self
    }

    async fn list(&self, id: &str) -> Result<Dir> {
        let q = format!("{} in parents and trashed = false", quote(id));
        let mut dir = Dir {
            id: id.to_owned(),
            files: HashMap::new(),
            dirs: vec![],
            names: None,
        };
        for f in self.api.query(&q).await? {
            if f.mime_type == FOLDER {
                add_dir(&mut dir.dirs, f.name, f.id);
            } else if let Some(e) = Entry::new(f) {
                dir.put(e);
            }
        }
        Ok(dir)
    }

    /// 初めて使うとき、直下のフォルダまでまとめて読む。
    async fn start(&self, index: &mut Index) -> Result<()> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Start {
            start_page_token: String,
        }
        if index.dirs.contains_key("") {
            return Ok(());
        }
        // 一覧を読む間の変更を見落とさないように、先に位置を聞いておく
        let page: Start = self.api.get(format!("{CHANGES}/startPageToken")).await?;
        // 捨てられたフォルダの中身は「何もない」と見えるので、先に確かめる
        let base = format!("{FILES}/{}", escape(&self.root));
        let root: File = self
            .api
            .get(url(&base, &[("fields", "id,trashed")]))
            .await
            .map_err(|e| match e {
                Error::NotFound(_) => missing_root(),
                e => e,
            })?;
        if root.trashed {
            return Err(missing_root());
        }
        let root = self.list(&self.root).await?;
        let jobs = root.dirs.iter().map(async |(name, id)| {
            let dir = self.list(id).await?;
            Ok::<_, Error>((name.clone(), dir))
        });
        let jobs: Vec<_> = jobs.collect();
        let dirs: Vec<_> = stream::iter(jobs).buffered(PARALLEL).collect().await;
        let mut all = dirs.into_iter().collect::<Result<HashMap<_, _>>>()?;
        all.insert(String::new(), root);
        *index = Index {
            dirs: all,
            page: Some(page.start_page_token),
            polled: Some(now()),
        };
        Ok(())
    }

    /// 他の端末での変更を、覚えている一覧に反映する。
    async fn poll(&self, index: &mut Index) -> Result<()> {
        self.start(index).await?;
        let recent = |t: DateTime<Utc>| (now() - t).num_milliseconds().abs() < POLL_INTERVAL;
        if index.polled.is_some_and(recent) {
            return Ok(());
        }
        let fields =
            format!("nextPageToken,newStartPageToken,changes(fileId,removed,file({FIELDS}))");
        while let Some(page) = index.page.clone() {
            let query = [
                ("pageToken", &*page),
                ("pageSize", "1000"),
                ("restrictToMyDrive", "true"),
                ("fields", &*fields),
            ];
            let list: ChangeList = self.api.get(url(CHANGES, &query)).await?;
            for c in list.changes {
                if !index.apply(c) {
                    *index = Index::default();
                    return Err(missing_root());
                }
            }
            match (list.next_page_token, list.new_start_page_token) {
                (Some(next), _) => index.page = Some(next),
                (None, next) => {
                    index.page = next.or(Some(page));
                    break;
                }
            }
        }
        index.polled = Some(now());
        Ok(())
    }

    /// 中身を読み終わったフォルダ。`create` でなければ、ないときは `None`。
    async fn dir<'a>(
        &self,
        index: &'a mut Index,
        path: &str,
        create: bool,
    ) -> Result<Option<&'a mut Dir>> {
        self.start(index).await?;
        let mut at = String::new();
        for name in path.split('/').filter(|n| !n.is_empty()) {
            let next = child(&at, name);
            if !index.dirs.contains_key(&next) {
                let parent = index.dirs.get_mut(&at).expect("上から順にたどっている");
                let known = parent.dirs.iter().find(|(n, _)| n == name);
                let dir = match known.map(|(_, id)| id.clone()) {
                    Some(id) => self.list(&id).await?,
                    None if !create => return Ok(None),
                    None => {
                        let id = self.api.create_folder(&parent.id, name).await?;
                        parent.dirs.push((name.to_owned(), id.clone()));
                        Dir {
                            id,
                            files: HashMap::new(),
                            dirs: vec![],
                            names: None,
                        }
                    }
                };
                index.dirs.insert(next.clone(), dir);
            }
            at = next;
        }
        Ok(index.dirs.get_mut(&at))
    }

    /// ファイルを探す。`fresh` なら、他の端末での変更を取り込んでから探す。
    async fn find(&self, path: &RelPath, fresh: bool) -> Result<Option<Entry>> {
        let mut index = self.index.lock().await;
        if fresh {
            self.poll(&mut index).await?;
        }
        let dir = self.dir(&mut index, path.parent().as_str(), false).await?;
        Ok(dir.and_then(|d| d.find(path.file_name()).cloned()))
    }

    fn blob(&self, revision: &str) -> Option<Arc<Vec<u8>>> {
        let mut blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        let i = blobs.iter().position(|(r, _)| r == revision)?;
        let found = blobs.remove(i)?;
        let data = found.1.clone();
        blobs.push_back(found);
        Some(data)
    }

    fn keep(&self, revision: &str, data: &[u8]) {
        if self.blob(revision).is_some() {
            return;
        }
        if let Some(s) = &self.store {
            s.put(revision, data);
        }
        let mut blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        blobs.push_back((revision.to_owned(), Arc::new(data.to_vec())));
        // いちばん新しいものは、大きくても残す
        while blobs.len() > 1 && blobs.iter().map(|(_, d)| d.len()).sum::<usize>() > BLOBS {
            blobs.pop_front();
        }
    }

    /// 名前、場所、ゴミ箱などを変える。ファイルがなければ `None`。
    async fn patch(&self, id: &str, query: &[(&str, &str)], body: Value) -> Result<Option<File>> {
        let mut query = query.to_vec();
        query.push(("fields", FIELDS));
        let target = url(&format!("{FILES}/{}", escape(id)), &query);
        let request = metadata_request("PATCH", target, &body);
        let r = self.api.send(request, true).await?;
        r.map(|r| parse(&r)).transpose()
    }
}

fn missing_root() -> Error {
    Error::Invalid(t!("drive_error.no_folder").into_owned())
}

fn is_pdf(path: &RelPath) -> bool {
    path.as_str().ends_with(".pdf")
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl StorageBackend for DriveBackend {
    async fn read(&self, path: &RelPath) -> Result<Vec<u8>> {
        // 覚えているPDFを使うときは、他の端末が変えていないか先に確かめる
        for fresh in [is_pdf(path), true] {
            let Some(e) = self.find(path, fresh).await? else {
                continue;
            };
            if is_pdf(path) {
                if let Some(data) = self.blob(&e.revision) {
                    return Ok(data.to_vec());
                }
                if let Some(data) = self.store.as_ref().and_then(|s| s.get(&e.revision)) {
                    self.keep(&e.revision, &data);
                    return Ok(data);
                }
            }
            if let Some(data) = self.api.download(&e.id).await? {
                if is_pdf(path) {
                    self.keep(&e.revision, &data);
                }
                return Ok(data);
            }
            // 一覧を読んだ後に、作り直されたか消された
            self.index.lock().await.polled = None;
        }
        Err(Error::NotFound(path.to_string()))
    }

    async fn write_atomic(&self, path: &RelPath, data: &[u8]) -> Result<FileMeta> {
        let kind = content_type(path.file_name());
        let mut existing = self.find(path, false).await?;
        loop {
            let parent = {
                let mut index = self.index.lock().await;
                let dir = self.dir(&mut index, path.parent().as_str(), true).await?;
                dir.ok_or_else(missing_root)?.id.clone()
            };
            let metadata = match &existing {
                Some(_) => json!({}),
                None => json!({ "name": path.file_name(), "parents": [parent] }),
            };
            let id = existing.as_ref().map(|e| e.id.as_str());
            let sent = self.api.upload(id, &metadata, kind, data).await?;
            let Some(file) = sent else {
                if existing.take().is_none() {
                    // 書き込む先のフォルダがなくなっている
                    self.index.lock().await.dirs.clear();
                    return Err(missing_root());
                }
                continue;
            };
            let entry = Entry::new(file).ok_or_else(|| Error::Http("mimeType".into()))?;
            if is_pdf(path) {
                self.keep(&entry.revision, data);
            }
            let meta = entry.meta(path.clone());
            let mut index = self.index.lock().await;
            if let Some(d) = self.dir(&mut index, path.parent().as_str(), false).await? {
                d.put(entry);
            }
            return Ok(meta);
        }
    }

    async fn list_files(&self, dir: &RelPath) -> Result<Vec<FileMeta>> {
        let mut index = self.index.lock().await;
        self.poll(&mut index).await?;
        let Some(d) = self.dir(&mut index, dir.as_str(), false).await? else {
            return Ok(vec![]);
        };
        let names = d.names().clone();
        let mut out: Vec<_> = names
            .into_iter()
            .filter(|(name, _)| !name.starts_with('.'))
            // Windowsで使えない文字の入った名前など
            .filter_map(|(name, id)| Some(d.files.get(&id)?.meta(dir.join(&name).ok()?)))
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    async fn list_dirs(&self, dir: &RelPath) -> Result<Vec<RelPath>> {
        let mut index = self.index.lock().await;
        self.poll(&mut index).await?;
        let found = self.dir(&mut index, dir.as_str(), false).await?;
        let mut out: Vec<_> = found
            .into_iter()
            .flat_map(|d| &d.dirs)
            .filter(|(name, _)| !name.starts_with('.'))
            .filter_map(|(name, _)| dir.join(name).ok())
            .collect();
        out.sort();
        Ok(out)
    }

    async fn metadata(&self, path: &RelPath) -> Result<Option<FileMeta>> {
        let mut found = self.find(path, false).await?;
        if found.is_none() {
            found = self.find(path, true).await?;
        }
        Ok(found.map(|e| e.meta(path.clone())))
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if self.find(to, true).await?.is_some() {
            return Err(Error::Io {
                path: to.to_string(),
                message: t!("error.file_exists").into_owned(),
            });
        }
        let missing = || Error::NotFound(from.to_string());
        let entry = self.find(from, false).await?.ok_or_else(missing)?;
        let (old, new) = {
            let mut index = self.index.lock().await;
            let old = self.dir(&mut index, from.parent().as_str(), false).await?;
            let old = old.ok_or_else(missing)?.id.clone();
            let new = self.dir(&mut index, to.parent().as_str(), true).await?;
            (old, new.ok_or_else(missing_root)?.id.clone())
        };
        let query = [("addParents", &*new), ("removeParents", &*old)];
        let query = if old == new { &[][..] } else { &query[..] };
        let file = self
            .patch(&entry.id, query, json!({ "name": to.file_name() }))
            .await?
            .ok_or_else(missing)?;
        let mut index = self.index.lock().await;
        for (path, _) in [(from, ()), (to, ())] {
            if let Some(d) = self.dir(&mut index, path.parent().as_str(), false).await? {
                d.take(&entry.id);
            }
        }
        if let Some(d) = self.dir(&mut index, to.parent().as_str(), false).await?
            && let Some(e) = Entry::new(file)
        {
            d.put(e);
        }
        Ok(())
    }

    /// Driveのゴミ箱に入れる。30日たつと、Driveが自動で消す。
    async fn remove(&self, path: &RelPath) -> Result<()> {
        let Some(e) = self.find(path, false).await? else {
            return Ok(());
        };
        self.patch(&e.id, &[], json!({ "trashed": true })).await?;
        let mut index = self.index.lock().await;
        if let Some(d) = self.dir(&mut index, path.parent().as_str(), false).await? {
            d.take(&e.id);
        }
        Ok(())
    }

    async fn trash(&self, path: &RelPath) -> Result<()> {
        self.remove(path).await
    }
}
