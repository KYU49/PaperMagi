//! Google Driveとの通信とログイン。
//!
//! クライアントシークレットとリフレッシュトークンは、OSの保管庫にだけ置く。

use crate::secrets;
use async_trait::async_trait;
use papermagi_core::{
    Error, Result,
    drive::{self, Login, TOKEN_URL, Tokens, oauth_error},
    storage::drive::{DriveClient, Request, Response},
};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Mutex, mpsc, oneshot},
    time::timeout,
};

/// 1回の通信を待つ時間。大きなPDFのアップロードにも使う。
const TIMEOUT: Duration = Duration::from_secs(300);
/// 期限のこの時間前に、取り直す。
const MARGIN: Duration = Duration::from_secs(60);
/// 同時に送った通信が一緒に失敗しても、取り直すのは1回にする。
const JUST_NOW: Duration = Duration::from_secs(5);
/// ログインの応答の、読む大きさの上限。
const HEAD: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
struct Credentials {
    secret: String,
    /// ログアウトすると空になる。
    refresh_token: Option<String>,
}

impl Credentials {
    fn name(client_id: &str) -> String {
        format!("google-drive:{client_id}")
    }

    async fn load(client_id: &str) -> Result<Option<Self>> {
        let saved = secrets::get(Self::name(client_id)).await?;
        Ok(saved.and_then(|s| serde_json::from_str(&s).ok()))
    }

    async fn save(&self, client_id: &str) -> Result<()> {
        let text = serde_json::to_string(self).map_err(|e| Error::Invalid(e.to_string()))?;
        secrets::set(Self::name(client_id), Some(text)).await
    }
}

/// クライアントシークレットを保存してあるか。
pub async fn has_secret(client_id: &str) -> bool {
    matches!(Credentials::load(client_id).await, Ok(Some(_)))
}

/// 次に使うときに、ログインがいるようにする。
pub async fn log_out(client_id: &str) -> Result<()> {
    let Some(mut c) = Credentials::load(client_id).await? else {
        return Ok(());
    };
    c.refresh_token = None;
    c.save(client_id).await
}

/// 送り先。開発用のビルドだけ、`tools/fake_google.ts` に向けられる。
fn target(url: &str) -> Cow<'_, str> {
    if let Some(fake) = fake_google() {
        for real in [
            "https://www.googleapis.com",
            "https://oauth2.googleapis.com",
            "https://accounts.google.com",
        ] {
            if let Some(rest) = url.strip_prefix(real) {
                return format!("{fake}{rest}").into();
            }
        }
    }
    url.into()
}

fn fake_google() -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var("PAPERMAGI_GOOGLE").ok())
        .flatten()
}

fn http_error(e: reqwest::Error) -> Error {
    // アドレスには、フォルダの名前などが入る
    Error::Http(e.without_url().to_string())
}

fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("PaperMagi/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .timeout(TIMEOUT)
        .build()
        .map_err(http_error)
}

/// トークンをもらう。
async fn ask(client: &reqwest::Client, form: String) -> Result<(u16, Vec<u8>)> {
    let sent = client
        .post(&*target(TOKEN_URL))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form)
        .send();
    let response = sent.await.map_err(http_error)?;
    let status = response.status().as_u16();
    let body = response.bytes().await.map_err(http_error)?;
    Ok((status, body.to_vec()))
}

pub struct DesktopDrive {
    http: reqwest::Client,
    client_id: String,
    access: Mutex<Option<Access>>,
    signed_out: AtomicBool,
}

struct Access {
    token: String,
    at: Instant,
    lasts: Duration,
}

impl DesktopDrive {
    pub fn new(client_id: &str) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            http: http()?,
            client_id: client_id.into(),
            access: Mutex::new(None),
            signed_out: AtomicBool::new(false),
        }))
    }

    /// ログインし直さないと使えない。
    pub fn signed_out(&self) -> bool {
        self.signed_out.load(Ordering::Relaxed)
    }

    /// ログインし直した後に呼ぶ。
    pub fn signed_in(&self) {
        self.signed_out.store(false, Ordering::Relaxed);
    }
}

#[async_trait]
impl DriveClient for DesktopDrive {
    async fn token(&self, renew: bool) -> Result<String> {
        let mut access = self.access.lock().await;
        if let Some(a) = &*access {
            let age = a.at.elapsed();
            if age < JUST_NOW || (!renew && age + MARGIN < a.lasts) {
                return Ok(a.token.clone());
            }
        }
        *access = None;
        let saved = Credentials::load(&self.client_id).await?;
        let Some((secret, refresh)) = saved.and_then(|c| Some((c.secret, c.refresh_token?))) else {
            self.signed_out.store(true, Ordering::Relaxed);
            return Err(oauth_error("expired", ""));
        };
        let form = drive::refresh(&self.client_id, &secret, &refresh);
        let (status, body) = ask(&self.http, form).await?;
        if matches!(status, 400 | 401) {
            self.signed_out.store(true, Ordering::Relaxed);
        }
        let tokens = Tokens::parse(&body)?;
        *access = Some(Access {
            token: tokens.access_token.clone(),
            at: Instant::now(),
            lasts: Duration::from_secs(tokens.expires_in.max(0) as u64),
        });
        Ok(tokens.access_token)
    }

    async fn send(&self, token: &str, request: &Request) -> Result<Response> {
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|e| Error::Http(e.to_string()))?;
        let mut sending = self
            .http
            .request(method, &*target(&request.url))
            .bearer_auth(token);
        if let Some(t) = &request.content_type {
            sending = sending.header("Content-Type", t);
        }
        if let Some(b) = &request.body {
            sending = sending.body(b.clone());
        }
        let response = sending.send().await.map_err(http_error)?;
        let location = response.headers().get("Location");
        Ok(Response {
            status: response.status().as_u16(),
            location: location.and_then(|l| l.to_str().ok()).map(Into::into),
            body: response.bytes().await.map_err(http_error)?.to_vec(),
        })
    }

    async fn sleep(&self, millis: u64) {
        tokio::time::sleep(Duration::from_millis(millis)).await;
    }
}

/// ブラウザでログインする。開くアドレスを `url` に渡し、終わるまで待つ。
///
/// `secret` が `None` なら、保存してあるものを使う。
pub async fn log_in(
    client_id: String,
    secret: Option<String>,
    url: oneshot::Sender<String>,
) -> Result<()> {
    let secret = match secret {
        Some(s) => s,
        None => {
            let saved = Credentials::load(&client_id).await?;
            saved
                .ok_or_else(|| oauth_error("invalid_client", ""))?
                .secret
        }
    };
    let failed = |e: std::io::Error| oauth_error(&e.to_string(), "");
    // ほかの端末からは届かない、この端末の中だけのアドレス
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
    let port = listener.local_addr().map_err(failed)?.port();
    let login = Arc::new(Login::new(&client_id, &format!("http://127.0.0.1:{port}")));
    let _ = url.send(target(&login.url).into_owned());

    let (tx, mut rx) = mpsc::channel(1);
    let code = loop {
        tokio::select! {
            Ok((stream, _)) = listener.accept() => {
                // ブラウザは、使わない接続を先に開くことがある。待たされないように、別々に読む
                tokio::spawn(answer(stream, login.clone(), tx.clone()));
            }
            Some(code) = rx.recv() => break code?,
        }
    };
    let (_, body) = ask(&http()?, login.exchange(&code, &secret)).await?;
    let refresh_token = Tokens::parse(&body)?.refresh_token;
    if refresh_token.is_none() {
        return Err(oauth_error("expired", ""));
    }
    let saved = Credentials {
        secret,
        refresh_token,
    };
    saved.save(&client_id).await
}

/// ログインを終えたブラウザに返事をする。関係のないアクセスは断る。
async fn answer(mut stream: TcpStream, login: Arc<Login>, tx: mpsc::Sender<Result<String>>) {
    let mut head = vec![0; HEAD];
    let mut len = 0;
    while !head[..len].windows(4).any(|w| w == b"\r\n\r\n") && len < HEAD {
        match timeout(Duration::from_secs(10), stream.read(&mut head[len..])).await {
            Ok(Ok(n)) if n > 0 => len += n,
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head[..len]);
    let path = head.strip_prefix("GET ").and_then(|h| h.split(' ').next());
    let query = path.and_then(|p| p.split_once('?')).map(|(_, q)| q);
    let code = query.and_then(|q| login.code(q));
    let (status, text) = match &code {
        Some(_) => ("200 OK", t!("drive.finished")),
        None => ("404 Not Found", Cow::default()),
    };
    let page = format!("<!doctype html><meta charset=\"utf-8\"><title>PaperMagi</title><p>{text}");
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
    if let Some(code) = code {
        let _ = tx.send(code).await;
    }
}

/// ログインの画面を既定のブラウザで開く。模擬のGoogleで試すときは、画面を出さずに済ませる。
pub fn open_browser(url: String, runtime: &tokio::runtime::Handle, cx: &gpui::App) {
    if fake_google().is_some() {
        runtime.spawn(reqwest::get(url));
    } else {
        cx.open_url(&url);
    }
}
