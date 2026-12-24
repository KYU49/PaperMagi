//! 翻訳に使う `llama-server` を探し、使う間だけ動かす。

use crate::config::{TranslateConfig, data_dir};
use papermagi_core::{
    chat::Server,
    download::{self, Family},
};
use rust_i18n::t;
use std::{
    fs::File,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};
use uuid::Uuid;

/// llama.cppの配布ページ。`MODELS` のモデルが動くことを確かめた版。
pub const PAGE: &str = "https://github.com/ggml-org/llama.cpp/releases/tag/b13368";
/// モデルを読み込むのを待つ時間。
const START_LIMIT: Duration = Duration::from_secs(300);

/// この端末にある、翻訳に必要なもの。
#[derive(Clone, Default)]
pub struct Found {
    pub models: Vec<PathBuf>,
    /// 使うモデル。
    pub model: Option<PathBuf>,
    pub family: Option<Family>,
    pub program: Option<PathBuf>,
}

pub fn models_dir(config: &TranslateConfig) -> PathBuf {
    let dir = config.models_dir.clone();
    dir.unwrap_or_else(|| data_dir().join("models"))
}

/// `llama-server` のファイルか。
pub fn is_program(path: &Path) -> bool {
    path.is_file() && path.file_stem().is_some_and(|n| n == "llama-server")
}

/// ファイルを調べるので、画面のスレッドでは呼ばない。
pub fn find(config: &TranslateConfig) -> Found {
    let models = download::find_models(&models_dir(config));
    let chosen = config.model.clone().filter(|m| models.contains(m));
    let name = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let program = config.program.clone().filter(|p| is_program(p));
    let model = chosen.or_else(|| models.first().cloned());
    Found {
        family: model.as_deref().and_then(Family::of),
        model,
        models,
        program: program.or_else(|| {
            let mut dirs = std::env::split_paths(&path);
            dirs.find_map(|d| Some(d.join(&name)).filter(|p| p.is_file()))
        }),
    }
}

/// 動いている `llama-server`。捨てると止まる。
pub struct Llama {
    pub server: Server,
    _child: Child,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

impl Llama {
    /// モデルを読み込み、使えるようになるまで待つ。
    pub async fn start(program: &Path, model: &Path) -> Result<Self, String> {
        let failed = |e: std::io::Error| t!("error.llama", detail = e).into_owned();
        // 空いている番号を調べてから渡す
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr());
        let port = port.map_err(failed)?.port();
        // 手元のほかのプログラムやWebページから使われないようにする
        let key = Uuid::new_v4().to_string();
        let log = data_dir().join("llama-server.log");
        let out = File::create(&log).map_err(failed)?;
        let mut command = Command::new(program);
        command
            .arg("-m")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["-c", "8192", "-np", "1", "--jinja"])
            .env("LLAMA_API_KEY", &key)
            .stdin(Stdio::null())
            .stdout(out.try_clone().map_err(failed)?)
            .stderr(out)
            .kill_on_drop(true);
        // 黒いウィンドウを出さない（CREATE_NO_WINDOW）
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        let mut child = command.spawn().map_err(failed)?;
        #[cfg(windows)]
        let job = child.raw_handle().and_then(job::Job::new);
        let server = Server {
            url: format!("http://127.0.0.1:{port}/v1"),
            model: String::new(),
            key: Some(key),
        };
        let start = Instant::now();
        loop {
            // 読み込みが終わるまでは、エラーが返る
            if server.models().await.is_ok() {
                return Ok(Self {
                    server,
                    _child: child,
                    #[cfg(windows)]
                    _job: job,
                });
            }
            let ended = !matches!(child.try_wait(), Ok(None));
            if ended || start.elapsed() > START_LIMIT {
                let log = std::fs::read(&log).unwrap_or_default();
                return Err(reason(&String::from_utf8_lossy(&log)));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

/// 起動できなかった理由を、記録から探す。
fn reason(log: &str) -> String {
    let old = [
        "unknown model architecture",
        "unknown tokenizer",
        "unknown pre-tokenizer",
    ];
    if old.iter().any(|o| log.contains(o)) {
        return t!("error.llama_old").into_owned();
    }
    let error = log
        .lines()
        .rfind(|l| l.contains(" E ") || l.contains("error"));
    let line = error.or_else(|| log.lines().last()).unwrap_or_default();
    t!("error.llama", detail = line.trim()).into_owned()
}

/// アプリが異常終了したときも、`llama-server` が残らないようにする。
#[cfg(windows)]
mod job {
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
    };

    /// 閉じると、入っているプロセスも終わる。アプリが終わるとOSが閉じる。
    pub struct Job(#[allow(dead_code)] OwnedHandle);

    impl Job {
        pub fn new(process: RawHandle) -> Option<Self> {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `process` は起動したばかりで、まだ閉じていない。作ったハンドルは
            // `OwnedHandle` が1回だけ閉じる。`info` は呼び出しの間、生きている
            unsafe {
                let job = CreateJobObjectW(None, None).ok()?;
                let owned = Self(OwnedHandle::from_raw_handle(job.0));
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of_val(&info) as u32,
                )
                .ok()?;
                AssignProcessToJobObject(job, HANDLE(process)).ok()?;
                Some(owned)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_reason() {
        let old = "0.35 E llama_model_load: unknown tokenizer: 'plamo3'\n0.44 E srv exiting";
        assert_eq!(reason(old), t!("error.llama_old"));
        let other = "loading\n0.44 E srv out of memory\nbye";
        assert!(reason(other).contains("out of memory"));
    }
}
