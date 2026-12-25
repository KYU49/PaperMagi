//! 外部と通信するときの共通の設定。プロキシと証明書。
//!
//! プロキシは、OSの設定を使うか、画面で指定する。証明書は、組み込みのものとOSに登録された
//! ものの両方を信用する（通信の中身を検査するプロキシは、独自の証明書を使うため）。

use crate::{Error, Result};
use reqwest::{Client, ClientBuilder, Url};
use rust_i18n::t;
use std::{
    error::Error as _,
    sync::{Mutex, PoisonError, RwLock},
    time::Duration,
};

#[derive(Clone, Default, PartialEq)]
pub enum Proxy {
    /// 環境変数（`HTTPS_PROXY` など）、なければOSの設定。
    #[default]
    System,
    None,
    Manual(Route),
}

/// どのプロキシを通すか。
#[derive(Clone, Default, PartialEq)]
pub struct Route {
    http: Option<Url>,
    https: Option<Url>,
    /// 通さない相手。`*` を使える。`<local>` は、名前に「.」のない相手。
    bypass: Vec<String>,
}

static PROXY: RwLock<Proxy> = RwLock::new(Proxy::System);

/// 以後の通信に使うプロキシを決める。[`SharedClient`] にも効く。
pub fn set_proxy(proxy: Proxy) {
    *PROXY.write().unwrap_or_else(PoisonError::into_inner) = proxy;
}

/// 今の設定で通信するための準備。
pub fn builder() -> ClientBuilder {
    prepare(current().as_ref())
}

/// 長く使う `Client`。プロキシの設定が変わったら、次に使うときに作り直す。
pub struct SharedClient {
    setup: Box<dyn Fn(ClientBuilder) -> ClientBuilder + Send + Sync>,
    made: Mutex<Option<(Option<Route>, Client)>>,
}

impl SharedClient {
    pub fn new(
        setup: impl Fn(ClientBuilder) -> ClientBuilder + Send + Sync + 'static,
    ) -> Result<Self> {
        let shared = Self {
            setup: Box::new(setup),
            made: Mutex::new(None),
        };
        shared.get()?;
        Ok(shared)
    }

    pub fn get(&self) -> Result<Client> {
        let route = current();
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((r, client)) = &*made
            && *r == route
        {
            return Ok(client.clone());
        }
        let client = (self.setup)(prepare(route.as_ref()))
            .build()
            .map_err(error)?;
        *made = Some((route, client.clone()));
        Ok(client)
    }
}

/// `proxy` で外部につながるかを確かめる。
pub async fn check(proxy: &Proxy) -> Result<()> {
    let client = prepare(proxy.route().as_ref())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(error)?;
    // 返事の内容は問わない。返ってくれば、プロキシも証明書も使えている
    let request = client.get("https://api.crossref.org/types/journal-article");
    request.send().await.map_err(error)?;
    Ok(())
}

fn current() -> Option<Route> {
    PROXY.read().unwrap_or_else(PoisonError::into_inner).route()
}

/// `None` は、`reqwest` に任せる（環境変数とmacOSの設定を使う）。
fn prepare(route: Option<&Route>) -> ClientBuilder {
    let builder = Client::builder();
    let Some(route) = route.cloned() else {
        return builder;
    };
    if route.http.is_none() && route.https.is_none() {
        return builder.no_proxy();
    }
    builder.proxy(reqwest::Proxy::custom(move |to| route.pick(to)))
}

impl Proxy {
    /// 画面で指定したもの。アドレスが正しくなければ `None`。
    pub fn manual(address: &str, bypass: &str, login: Option<(&str, &str)>) -> Option<Self> {
        let mut url = address_url(address)?;
        if let Some((user, password)) = login {
            url.set_username(user).ok()?;
            url.set_password(Some(password)).ok()?;
        }
        Some(Self::Manual(Route {
            http: Some(url.clone()),
            https: Some(url),
            bypass: list(bypass),
        }))
    }

    fn route(&self) -> Option<Route> {
        match self {
            Self::System => system_route(),
            Self::None => Some(Route::default()),
            Self::Manual(route) => Some(route.clone()),
        }
    }
}

impl Route {
    fn pick(&self, to: &Url) -> Option<Url> {
        let host = to.host_str()?;
        if is_local(host) {
            return None;
        }
        let with_port = format!("{host}:{}", to.port_or_known_default()?);
        let skip = self.bypass.iter().any(|b| match b.as_str() {
            "<local>" => !host.contains(['.', ':']),
            b => glob(b, host) || glob(b, &with_port),
        });
        let through = match to.scheme() {
            "http" => &self.http,
            _ => &self.https,
        };
        through.clone().filter(|_| !skip)
    }
}

/// この端末の中。プロキシは通さない。
pub(crate) fn is_local(host: &str) -> bool {
    host == "localhost" || host == "[::1]" || host.starts_with("127.")
}

/// `*` は、どんな文字の並びにも当てはまる。
fn glob(pattern: &str, text: &str) -> bool {
    let Some((head, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    text.strip_prefix(head).is_some_and(|text| {
        let mut starts = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        rest.is_empty() || starts.any(|i| glob(rest, &text[i..]))
    })
}

fn list(bypass: &str) -> Vec<String> {
    bypass
        .split([',', ';', ' ', '\n'])
        .map(|b| b.rsplit("://").next().unwrap_or(b).to_lowercase())
        .filter(|b| !b.is_empty())
        // 「.example.com」は「*.example.com」と同じ
        .map(|b| {
            if b.starts_with('.') {
                format!("*{b}")
            } else {
                b
            }
        })
        .collect()
}

/// `proxy.example.com:8080` のような書き方を読む。
fn address_url(address: &str) -> Option<Url> {
    let address = address.trim();
    let url = if address.contains("://") {
        Url::parse(address)
    } else {
        Url::parse(&format!("http://{address}"))
    };
    url.ok().filter(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.host_str().is_some_and(|h| !h.is_empty())
            // 平文で残る場所に、パスワードを書かせない
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == "/"
            && u.query().is_none()
    })
}

/// Windowsの設定を読む。`server` は `host:port` か、`http=host:port;https=host:port`。
#[cfg(any(windows, test))]
fn windows_route(server: &str, bypass: &str) -> Route {
    let of = |scheme: &str| {
        let found = server
            .split([';', ' '])
            .find_map(|s| match s.split_once('=') {
                Some((name, address)) => {
                    name.trim().eq_ignore_ascii_case(scheme).then_some(address)
                }
                None => Some(s).filter(|s| !s.is_empty()),
            });
        found.and_then(address_url)
    };
    Route {
        http: of("http"),
        https: of("https"),
        bypass: list(bypass),
    }
}

#[cfg(windows)]
fn internet_settings() -> Option<windows_registry::Key> {
    windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()
}

/// プロキシを使わない設定なら `None`。
#[cfg(windows)]
fn read_route(key: &windows_registry::Key) -> Option<Route> {
    if key.get_u32("ProxyEnable").ok()? == 0 {
        return None;
    }
    let bypass = key.get_string("ProxyOverride").unwrap_or_default();
    Some(windows_route(&key.get_string("ProxyServer").ok()?, &bypass))
}

fn from_environment() -> bool {
    let names = ["https_proxy", "http_proxy", "all_proxy"];
    names.iter().any(|n| {
        [n.to_string(), n.to_uppercase()]
            .iter()
            .any(|n| std::env::var_os(n).is_some_and(|v| !v.is_empty()))
    })
}

fn system_route() -> Option<Route> {
    if from_environment() {
        return None;
    }
    #[cfg(windows)]
    {
        let route = internet_settings().and_then(|key| read_route(&key));
        Some(route.unwrap_or_default())
    }
    #[cfg(not(windows))]
    None
}

/// OSで、対応していない自動構成スクリプト（PAC）だけを指定している。
pub fn needs_script() -> bool {
    #[cfg(windows)]
    {
        let script = internet_settings().and_then(|k| k.get_string("AutoConfigURL").ok());
        script.is_some_and(|s| !s.is_empty()) && system_route() == Some(Route::default())
    }
    #[cfg(not(windows))]
    false
}

/// 失敗した原因を、いちばん元までたどって伝える。アドレスは、秘密を含むことがあるので出さない。
pub fn error(e: reqwest::Error) -> Error {
    let e = e.without_url();
    Error::Http(proxy_error(&e).unwrap_or_else(|| {
        let cause = causes(&e).pop().unwrap_or_default();
        if cause.starts_with("invalid peer certificate") {
            t!("error.certificate").into_owned()
        } else {
            cause
        }
    }))
}

fn causes(e: &reqwest::Error) -> Vec<String> {
    let mut causes = vec![e.to_string()];
    let mut next = e.source();
    while let Some(e) = next {
        causes.push(e.to_string());
        next = e.source();
    }
    causes
}

/// プロキシで失敗したときの説明。型では見分けられないので、文で見分ける（下のテストで確かめている）。
pub(crate) fn proxy_error(e: &reqwest::Error) -> Option<String> {
    let causes = causes(e);
    let tunnel = causes.iter().find_map(|c| c.strip_prefix("tunnel error: "));
    let text = match tunnel? {
        "proxy authorization required" => t!("error.proxy_login"),
        "unsuccessful" => t!("error.proxy_refused"),
        _ => t!("error.proxy_connect"),
    };
    Some(text.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };

    fn picked(route: &Route, to: &str) -> Option<String> {
        let url = route.pick(&Url::parse(to).unwrap())?;
        Some(url.as_str().trim_end_matches('/').to_owned())
    }

    #[test]
    fn reads_windows_settings() {
        let one = windows_route("proxy.local:8080", "*.example.com;192.168.*;<local>");
        let through = Some("http://proxy.local:8080".to_owned());
        assert_eq!(picked(&one, "https://api.crossref.org/a"), through);
        assert_eq!(picked(&one, "http://example.com"), through);
        for direct in [
            "https://www.example.com",
            "http://192.168.1.5:1234/v1",
            "http://server/",
            "http://localhost:8080",
            "http://127.0.0.1:1",
            "http://[::1]:1",
        ] {
            assert_eq!(picked(&one, direct), None, "{direct}");
        }

        let each = windows_route("http=a:80;https=http://b:3128;socks=c:1080", "");
        assert_eq!(picked(&each, "http://x.jp"), Some("http://a".into()));
        assert_eq!(picked(&each, "https://x.jp"), Some("http://b:3128".into()));
        let socks = windows_route("socks=c:1080", "");
        assert_eq!(picked(&socks, "https://x.jp"), None);
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_registry() {
        let path = format!(r"Software\PaperMagi-test-{}", std::process::id());
        let key = windows_registry::CURRENT_USER.create(&path).unwrap();
        let read = |enable| {
            key.set_u32("ProxyEnable", enable).unwrap();
            read_route(&key)
        };
        key.set_string("ProxyServer", "p.jp:3128").unwrap();
        let (off, on) = (read(0), read(1));
        key.set_string("ProxyOverride", "<local>;*.b.jp").unwrap();
        let with_bypass = read(1);
        windows_registry::CURRENT_USER.remove_tree(&path).unwrap();
        assert!(off.is_none());
        let through = Some("http://p.jp:3128".to_owned());
        assert_eq!(picked(&on.unwrap(), "https://a.b.jp"), through);
        assert_eq!(picked(&with_bypass.unwrap(), "https://a.b.jp"), None);
    }

    #[test]
    fn reads_manual_settings() {
        for bad in [
            "",
            "  ",
            "socks5://a:1",
            "http://",
            "u:p@a:1",
            "a:1/x",
            "a b",
        ] {
            assert!(Proxy::manual(bad, "", None).is_none(), "{bad}");
        }
        let Some(Proxy::Manual(r)) = Proxy::manual(" a.jp:81 ", ".b.jp, c.jp:8443", None) else {
            panic!()
        };
        assert_eq!(picked(&r, "https://x.jp"), Some("http://a.jp:81".into()));
        assert_eq!(picked(&r, "https://w.b.jp"), None);
        assert_eq!(picked(&r, "https://c.jp:8443"), None);
        assert!(picked(&r, "https://c.jp").is_some());
    }

    /// 1回だけ答えるプロキシ。受け取った依頼を返す。
    async fn proxy(answer: &'static str) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut got = vec![];
            while !got.ends_with(b"\r\n\r\n") {
                got.push(socket.read_u8().await.unwrap());
            }
            socket.write_all(answer.as_bytes()).await.unwrap();
            String::from_utf8(got).unwrap()
        });
        (address, served)
    }

    async fn failed(proxy: &Proxy) -> String {
        check(proxy).await.unwrap_err().to_string()
    }

    #[tokio::test]
    async fn goes_through_the_proxy_with_the_password() {
        let (address, served) = proxy("HTTP/1.1 407 No\r\nContent-Length: 0\r\n\r\n").await;
        // 区切りに使う文字が入っていても、そのまま届く
        let manual = Proxy::manual(&address, "", Some(("me", "p@s:s/%"))).unwrap();
        let message = failed(&manual).await;
        assert!(message.contains(&*t!("error.proxy_login")), "{message}");
        let request = served.await.unwrap().to_lowercase();
        assert!(
            request.starts_with("connect api.crossref.org:443 "),
            "{request}"
        );
        // me:p@s:s/%
        assert!(
            request.contains(&"Basic bWU6cEBzOnMvJQ==".to_lowercase()),
            "{request}"
        );
    }

    #[tokio::test]
    async fn explains_proxy_failures() {
        let (address, _served) = proxy("HTTP/1.1 403 No\r\nContent-Length: 0\r\n\r\n").await;
        let message = failed(&Proxy::manual(&address, "", None).unwrap()).await;
        assert!(message.contains(&*t!("error.proxy_refused")), "{message}");

        // 誰も待っていない
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = closed.local_addr().unwrap().to_string();
        drop(closed);
        let message = failed(&Proxy::manual(&address, "", None).unwrap()).await;
        assert!(message.contains(&*t!("error.proxy_connect")), "{message}");
    }

    /// 全体の設定を変えるのは、このテストだけ。
    #[tokio::test]
    async fn shared_client_follows_the_setting() {
        let shared = SharedClient::new(|b| b).unwrap();
        let (address, served) = proxy("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
        set_proxy(Proxy::manual(&address, "", None).unwrap());
        let client = shared.get().unwrap();
        set_proxy(Proxy::System);
        let response = client.get("http://papers.invalid/a").send().await.unwrap();
        assert_eq!(response.text().await.unwrap(), "ok");
        let request = served.await.unwrap();
        assert!(
            request.starts_with("GET http://papers.invalid/a "),
            "{request}"
        );
    }
}
