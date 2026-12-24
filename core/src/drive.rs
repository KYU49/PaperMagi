//! 利用者自身のGoogle Cloudの設定で、Google Driveに接続するための部品。
//!
//! 設定の検証と、ログインで送る内容と、応答の読み取りだけを行う。通信はしない。
//! ファイルの読み書きは [`crate::storage::drive`]。背景は `docs/decisions/0018-google-drive.md`。

use crate::{Error, Result, storage::drive::escape};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const CLIENT_SUFFIX: &str = ".apps.googleusercontent.com";
const SCOPE: &str = "https://www.googleapis.com/auth/drive";
const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// 秘密でない設定。ほかの端末に渡すファイルにも、これだけを書く。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DriveSettings {
    /// Web版のクライアントID。Googleでは、アプリの種類ごとに別のクライアントになる。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub desktop_client_id: String,
    /// Web版のログインに使うCloudflare Workerの場所。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub worker_url: String,
}

impl DriveSettings {
    /// ほかの端末で書き出したファイルを読む。空の項目は、まだ設定していないもの。
    pub fn import(data: &[u8]) -> Result<Self> {
        let mut s: Self = serde_json::from_slice(data).map_err(|_| Self::missing())?;
        if s == Self::default() {
            return Err(Self::missing());
        }
        for id in [&mut s.client_id, &mut s.desktop_client_id] {
            if !id.is_empty() {
                *id = check_client_id(id)?;
            }
        }
        if !s.worker_url.is_empty() {
            s.worker_url = check_worker_url(&s.worker_url)?;
        }
        Ok(s)
    }

    /// 使える設定が、ファイルに入っていないとき。
    pub fn missing() -> Error {
        Error::Invalid(t!("drive_error.settings_file").into_owned())
    }

    pub fn export(&self) -> String {
        let json = serde_json::to_string_pretty(self).expect("文字列だけなので失敗しない");
        format!("{json}\n")
    }
}

/// 前後の空白を除いたクライアントID。
pub fn check_client_id(text: &str) -> Result<String> {
    let id = text.trim();
    let name = id.strip_suffix(CLIENT_SUFFIX).unwrap_or_default();
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if name.is_empty() || !name.chars().all(ok) {
        return Err(Error::Invalid(t!("drive_error.client_id").into_owned()));
    }
    Ok(id.to_owned())
}

/// WorkerのURL。`/auth/callback` まで貼り付けても、場所だけを取り出す。
pub fn check_worker_url(text: &str) -> Result<String> {
    let invalid = || Error::Invalid(t!("drive_error.worker_url").into_owned());
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").ok_or_else(invalid)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.to_ascii_lowercase();
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    // 手元で動かしたWorker（`wrangler dev`）でも試せるようにする
    let local = host == "localhost" || host.starts_with("localhost:");
    let ok = match scheme {
        // 独自のドメインを割り当てることもできる
        "https" => host.contains('.') && host.split('.').all(label),
        "http" => local,
        _ => false,
    };
    if !ok {
        return Err(invalid());
    }
    Ok(format!("{scheme}://{host}"))
}

// ---- ログイン（デスクトップ版） ----

fn base64url(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..=c.len() {
            out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn random() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn form(fields: &[(&str, &str)]) -> String {
    let fields = fields.iter().map(|(k, v)| format!("{k}={}", escape(v)));
    fields.collect::<Vec<_>>().join("&")
}

/// `application/x-www-form-urlencoded` の値。
fn unescape(s: &str) -> String {
    let mut out = vec![];
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let hex = [bytes.next(), bytes.next()].map(|b| b.unwrap_or_default() as char);
                let hex: String = hex.iter().collect();
                u8::from_str_radix(&hex, 16).unwrap_or(b'?')
            }
            b => b,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// ブラウザで進めているログイン。
pub struct Login {
    /// ブラウザで開くURL。
    pub url: String,
    client_id: String,
    redirect: String,
    state: String,
    verifier: String,
}

impl Login {
    /// `redirect` は、応答を受け取るアドレス（`http://127.0.0.1:<ポート>/callback`）。
    pub fn new(client_id: &str, redirect: &str) -> Self {
        let (state, verifier) = (random(), random());
        let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
        let query = form(&[
            ("client_id", client_id),
            ("redirect_uri", redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        Self {
            url: format!("{AUTHORIZE}?{query}"),
            client_id: client_id.into(),
            redirect: redirect.into(),
            state,
            verifier,
        }
    }

    /// ブラウザが開いたアドレスの `?` より後ろから、トークンと引き換える番号を取り出す。
    /// このログインへの応答でなければ `None`。
    pub fn code(&self, query: &str) -> Option<Result<String>> {
        let get = |key: &str| {
            let mut pairs = query.split('&').filter_map(|p| p.split_once('='));
            pairs.find(|(k, _)| *k == key).map(|(_, v)| unescape(v))
        };
        if get("state")? != self.state {
            return None;
        }
        Some(match (get("code"), get("error")) {
            (Some(code), None) => Ok(code),
            (_, error) => Err(oauth_error(&error.unwrap_or_default(), "")),
        })
    }

    /// 番号をトークンと引き換えるために、[`TOKEN_URL`] に送る内容。
    pub fn exchange(&self, code: &str, secret: &str) -> String {
        form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("client_secret", secret),
            ("redirect_uri", &self.redirect),
            ("code", code),
            ("code_verifier", &self.verifier),
        ])
    }
}

/// アクセストークンを取り直すために、[`TOKEN_URL`] に送る内容。
pub fn refresh(client_id: &str, secret: &str, refresh_token: &str) -> String {
    form(&[
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("client_secret", secret),
        ("refresh_token", refresh_token),
    ])
}

#[derive(Deserialize)]
pub struct Tokens {
    pub access_token: String,
    /// 使える時間（秒）。
    pub expires_in: i64,
    /// 初めてログインしたときだけ入る。
    pub refresh_token: Option<String>,
    scope: Option<String>,
}

impl Tokens {
    /// [`TOKEN_URL`] の応答。
    pub fn parse(body: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Failure {
            error: String,
            #[serde(default)]
            error_description: String,
        }
        if let Ok(f) = serde_json::from_slice::<Failure>(body) {
            return Err(oauth_error(&f.error, &f.error_description));
        }
        let t: Self = serde_json::from_slice(body).map_err(|e| Error::Http(e.to_string()))?;
        // ログインの画面では、Driveの許可だけを外して進める
        if t.scope
            .as_ref()
            .is_some_and(|s| !s.split(' ').any(|s| s == SCOPE))
        {
            return Err(Error::Invalid(t!("drive_error.scope").into_owned()));
        }
        Ok(t)
    }
}

/// Googleのログインのエラー。直す場所を知らせる。
pub fn oauth_error(code: &str, detail: &str) -> Error {
    let text = match code {
        "redirect_uri_mismatch" => t!("drive_error.redirect_uri_mismatch"),
        "access_denied" => t!("drive_error.access_denied"),
        "invalid_grant" => t!("drive_error.invalid_grant"),
        // ここから3つは、Web版の通信（`web/app/src/worker/drive.ts`）が付ける
        "expired" => t!("drive_error.expired"),
        "cookie" => t!("drive_error.cookie"),
        "origin" => t!("drive_error.origin"),
        "invalid_client" | "unauthorized_client" => t!("drive_error.invalid_client"),
        "scope" => t!("drive_error.scope"),
        _ => t!(
            "drive_error.login",
            detail = format!("{code} {detail}").trim()
        ),
    };
    Error::Invalid(text.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_what_users_paste() {
        let id = "123-abc.apps.googleusercontent.com";
        assert_eq!(check_client_id(&format!(" {id}\n")).unwrap(), id);
        for bad in ["", "123", ".apps.googleusercontent.com", "GOCSPX-secret"] {
            assert!(check_client_id(bad).is_err(), "{bad}");
        }
        let url = "https://papermagi.me-1.workers.dev";
        for text in [url, &format!(" {url}/ "), &format!("{url}/auth/callback")] {
            assert_eq!(check_worker_url(text).unwrap(), url);
        }
        for bad in [
            "",
            "papermagi.me.workers.dev",
            "http://papermagi.me.workers.dev",
            "https://",
            "https://.workers.dev",
            "https://user@x.workers.dev",
            "http://localhost.evil.example",
        ] {
            assert!(check_worker_url(bad).is_err(), "{bad}");
        }
        assert!(check_worker_url("http://localhost:8787/").is_ok());
    }

    #[test]
    fn settings_files_never_hold_secrets() {
        let s = DriveSettings {
            client_id: "1.apps.googleusercontent.com".into(),
            worker_url: String::new(),
            desktop_client_id: "456.apps.googleusercontent.com".into(),
        };
        let text = s.export();
        assert_eq!(DriveSettings::import(text.as_bytes()).unwrap(), s);
        assert!(!text.contains("worker_url"));
        for bad in ["{}", "[]", "x", r#"{"client_id":"x"}"#] {
            assert!(DriveSettings::import(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn login_uses_pkce_and_checks_state() {
        // RFC 7636 の例
        let hash = Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(
            base64url(&hash),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let login = Login::new("id", "http://127.0.0.1:5/callback");
        assert!(
            login
                .url
                .contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2Fcallback")
        );
        let state = &login.state;
        let code = login.code(&format!("state={state}&code=4%2F0A+b&scope=x"));
        assert_eq!(code.unwrap().unwrap(), "4/0A b");
        assert!(login.code("state=other&code=1").is_none());
        assert!(login.code("code=1").is_none());
        let denied = login.code(&format!("error=access_denied&state={state}"));
        assert!(denied.unwrap().is_err());
        assert!(login.exchange("c", "s").contains(&login.verifier));
    }

    #[test]
    fn tokens_without_drive_are_refused() {
        let ok = format!(r#"{{"access_token":"a","expires_in":3599,"scope":"openid {SCOPE}"}}"#);
        assert_eq!(Tokens::parse(ok.as_bytes()).unwrap().access_token, "a");
        let no = br#"{"access_token":"a","expires_in":3599,"scope":"openid"}"#;
        assert!(Tokens::parse(no).is_err());
        assert!(Tokens::parse(br#"{"error":"invalid_grant"}"#).is_err());
    }
}
