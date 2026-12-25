//! AIとの会話の保存と、APIキーの保管。どちらもこの端末だけに置き、同期しない。

use crate::{
    config::{self, AiConfig},
    secrets,
};
use papermagi_core::{
    Error, Result,
    chat::{Message, Server, base_url},
    paths,
};
use rust_i18n::t;
use serde_json::json;
use std::path::PathBuf;
use uuid::Uuid;

fn path(library: Uuid, paper: Uuid) -> PathBuf {
    paths::chat_path(&config::data_dir(), library, paper)
}

/// 保存した会話。読めなければ、ないものとして扱う。
pub fn load(library: Uuid, paper: Uuid) -> Vec<Message> {
    std::fs::read(path(library, paper))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// 会話を保存する。空なら消す。
pub fn save(library: Uuid, paper: Uuid, messages: &[Message]) -> Result<()> {
    let path = path(library, paper);
    let result = if messages.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        // 書いている途中で終わっても、前の内容が残るようにする
        let temporary = path.with_extension("tmp");
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&temporary, json!(messages).to_string()))
            .and_then(|_| std::fs::rename(&temporary, &path))
    };
    result.map_err(|e| Error::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

/// 統合した論文の会話を、残す論文の会話の後ろにつなげる。
pub fn merge(library: Uuid, keep: Uuid, other: Uuid) -> Result<()> {
    let (mut all, more) = (load(library, keep), load(library, other));
    // 元に戻してからもう一度統合しても、増やさない
    let known = |more: &[Message]| all.windows(more.len()).any(|w| json!(w) == json!(more));
    if more.is_empty() || known(&more) {
        return Ok(());
    }
    all.extend(more);
    save(library, keep, &all)
}

/// APIキーは接続先ごとに分ける。接続先を変えたときに、前のキーを別の相手に送らないため。
pub async fn store_key(url: String, key: Option<String>) -> Result<()> {
    secrets::set(url, key).await
}

/// 設定した接続先。`typed` は、まだ保存していないAPIキー。
pub async fn server(ai: AiConfig, typed: Option<String>) -> Result<Server> {
    let url = base_url(&ai.url)
        .ok_or_else(|| Error::Invalid(t!("error.ai_url", url = ai.url).into_owned()))?;
    let key = match typed {
        Some(key) => Some(key),
        None => secrets::get(url.clone()).await?,
    };
    let model = ai.model;
    Ok(Server {
        url,
        model,
        key,
        progress: false,
    })
}

/// 質問に使う接続先。モデルを選んでいなければ、使えるものを1つ選ぶ。
pub async fn ready_server(ai: AiConfig) -> Result<Server> {
    let mut server = server(ai, None).await?;
    if server.model.is_empty() {
        let first = server.models().await?.into_iter().next();
        server.model = first.ok_or_else(|| Error::Invalid(t!("error.ai_no_model").into_owned()))?;
    }
    Ok(server)
}

/// 外部のAIエージェントに登録するための情報。
pub struct Mcp {
    program: String,
    /// 標準と違う場所を使っているときだけ。
    data_dir: Option<String>,
}

impl Mcp {
    /// アプリと同じフォルダにあるMCPサーバー。
    pub fn find() -> Option<Self> {
        let name = format!("papermagi-mcp{}", std::env::consts::EXE_SUFFIX);
        let program = std::env::current_exe().ok()?.with_file_name(name);
        let data_dir = std::env::var_os("PAPERMAGI_DATA_DIR").map(|d| {
            let path = std::path::absolute(&d).unwrap_or_else(|_| d.into());
            path.display().to_string()
        });
        program.is_file().then(|| Self {
            program: program.display().to_string(),
            data_dir,
        })
    }

    /// Claude Codeに登録するコマンド。
    pub fn command(&self) -> String {
        let mut out = format!("claude mcp add papermagi \"{}\" -s user", self.program);
        if let Some(dir) = &self.data_dir {
            out.push_str(&format!(" -e \"PAPERMAGI_DATA_DIR={dir}\""));
        }
        out
    }

    /// ほかのアプリの設定ファイルに書く内容。
    pub fn json(&self) -> String {
        let mut server = json!({ "command": self.program });
        if let Some(dir) = &self.data_dir {
            server["env"] = json!({ "PAPERMAGI_DATA_DIR": dir });
        }
        format!("{:#}", json!({ "mcpServers": { "papermagi": server } }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_settings() {
        let mut m = Mcp {
            program: r"C:\Program Files\p.exe".into(),
            data_dir: None,
        };
        let command = r#"claude mcp add papermagi "C:\Program Files\p.exe" -s user"#;
        assert_eq!(m.command(), command);
        m.data_dir = Some("D:\\d".into());
        assert!(m.command().ends_with(r#" -e "PAPERMAGI_DATA_DIR=D:\d""#));
        let v: serde_json::Value = serde_json::from_str(&m.json()).unwrap();
        let server = &v["mcpServers"]["papermagi"];
        assert_eq!(server["command"], r"C:\Program Files\p.exe");
        assert_eq!(server["env"]["PAPERMAGI_DATA_DIR"], "D:\\d");
    }
}
