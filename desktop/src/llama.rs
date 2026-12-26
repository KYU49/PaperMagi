//! 翻訳と質問に使う `llama-server` を探し、使う間だけ動かす。

use crate::config::{Config, data_dir};
use papermagi_core::{
    Error,
    chat::Server,
    download::{self, Family, Kind},
};
use rust_i18n::t;
use std::{
    fs::File,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
};
use uuid::Uuid;

/// llama.cppの配布ページ。`MODELS` のモデルが動くことを確かめた版。
pub const PAGE: &str = "https://github.com/ggml-org/llama.cpp/releases/tag/b13368";
/// モデルを読み込むのを待つ時間。
const START_LIMIT: Duration = Duration::from_secs(300);

/// この端末にある、AIを動かすのに必要なもの。
#[derive(Clone, Default)]
pub struct Found {
    /// 用途ごとに、小さい順。
    pub models: Vec<(PathBuf, Kind)>,
    pub program: Option<PathBuf>,
}

impl Found {
    /// 使うモデル。選んだものがなければ、おすすめ（[`download::MODELS`] の順）か、一番小さいもの。
    fn pick(&self, chosen: Option<&PathBuf>, wanted: impl Fn(Kind) -> bool) -> Option<&PathBuf> {
        let list = || self.models.iter().filter(|m| wanted(m.1)).map(|m| &m.0);
        list()
            .find(|p| Some(*p) == chosen)
            .or_else(|| {
                let mut known = download::MODELS.iter();
                known.find_map(|m| list().find(|p| m.is(p)))
            })
            .or_else(|| list().next())
    }

    pub fn translator(&self, chosen: Option<&PathBuf>) -> Option<(PathBuf, Family)> {
        let path = self.pick(chosen, |k| k != Kind::Chat)?;
        let kind = self.models.iter().find(|(p, _)| p == path)?.1;
        match kind {
            Kind::Translate(family) => Some((path.clone(), family)),
            Kind::Chat => None,
        }
    }

    /// 質問に使うモデル。
    pub fn chat(&self, chosen: Option<&PathBuf>) -> Option<PathBuf> {
        self.pick(chosen, |k| k == Kind::Chat).cloned()
    }
}

/// モデルの保存先。選んでいなければ、アプリのデータの中。
pub fn folder(chosen: &Option<PathBuf>) -> PathBuf {
    let chosen = chosen.clone();
    chosen.unwrap_or_else(|| data_dir().join("models"))
}

/// モデルを探す場所と、`llama-server` の場所。
pub struct Places {
    translate: PathBuf,
    chat: PathBuf,
    program: Option<PathBuf>,
}

impl Places {
    pub fn new(config: &Config) -> Self {
        Self {
            translate: folder(&config.translate.models_dir),
            chat: folder(&config.ai.models_dir),
            program: config.translate.program.clone(),
        }
    }

    /// その用途のモデルの保存先。
    pub fn models(&self, kind: Kind) -> &Path {
        match kind {
            Kind::Translate(_) => &self.translate,
            Kind::Chat => &self.chat,
        }
    }
}

/// `llama-server` のファイルか。
pub fn is_program(path: &Path) -> bool {
    path.is_file() && path.file_stem().is_some_and(|n| n == "llama-server")
}

/// ファイルを調べるので、画面のスレッドでは呼ばない。
pub fn find(places: &Places) -> Found {
    let name = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let program = places.program.clone().filter(|p| is_program(p));
    // それぞれの保存先から、その用途のモデルだけを取る
    let mut models = download::find_models(&places.translate);
    models.retain(|m| m.1 != Kind::Chat);
    let chat = download::find_models(&places.chat).into_iter();
    models.extend(chat.filter(|m| m.1 == Kind::Chat));
    Found {
        models,
        program: program.or_else(|| {
            let mut dirs = std::env::split_paths(&path);
            dirs.find_map(|d| Some(d.join(&name)).filter(|p| p.is_file()))
        }),
    }
}

/// 質問用に動かしておく `llama-server`。読み込みに時間がかかるので、続けて質問する間は止めない。
#[derive(Clone, Default)]
pub struct ChatServer(Arc<Mutex<Option<Started>>>);

struct Started {
    model: PathBuf,
    context: u32,
    llama: Llama,
}

impl ChatServer {
    /// `tokens` を読める大きさで動かし、接続先を返す。
    pub async fn ready(
        &self,
        places: Places,
        chosen: Option<PathBuf>,
        tokens: usize,
    ) -> papermagi_core::Result<Server> {
        let invalid = |s: std::borrow::Cow<str>| Error::Invalid(s.into_owned());
        let files = tokio::task::spawn_blocking(move || find(&places)).await;
        let found = files.map_err(|e| Error::Invalid(e.to_string()))?;
        let model = found.chat(chosen.as_ref());
        let model = model.ok_or_else(|| invalid(t!("error.ai_no_model")))?;
        let program = found.program;
        let program = program.ok_or_else(|| invalid(t!("error.ai_no_program")))?;

        let mut slot = self.0.lock().await;
        if let Some(s) = &*slot
            && s.model == model
            && s.context as usize >= tokens
            && s.llama.server.models().await.is_ok()
        {
            return Ok(s.llama.server.clone());
        }
        // 前のモデルのメモリを空けてから読み込む
        *slot = None;
        let context = context(tokens);
        let llama = Llama::start(&program, &model, context).await;
        let llama = llama.map_err(Error::Invalid)?;
        let server = llama.server.clone();
        *slot = Some(Started {
            model,
            context,
            llama,
        });
        Ok(server)
    }

    /// 止めてメモリを空ける。答えている途中なら何もしない。
    pub fn stop(&self) {
        if let Ok(mut slot) = self.0.try_lock() {
            *slot = None;
        }
    }
}

/// 読み込める長さ。長いほどメモリを使うので、足りる中で一番短くする。
fn context(tokens: usize) -> u32 {
    let sizes = [16_384, 32_768, 49_152, 65_536, 98_304, 131_072];
    let fits = sizes.into_iter().find(|n| *n as usize >= tokens);
    fits.unwrap_or(131_072)
}

/// 計算に使うCPUのスレッドの数。
fn threads(cores: usize) -> usize {
    (cores / 4).clamp(4, 8).min(cores)
}

/// 文章のおよそのトークン数。足りないと質問できないので、多めに見積もる。
pub fn tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    let other = text.chars().filter(|c| !c.is_ascii()).count();
    ascii / 3 + other
}

/// 動いている `llama-server`。捨てると止まる。
pub struct Llama {
    pub server: Server,
    _child: Child,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

impl Llama {
    /// モデルを読み込み、使えるようになるまで待つ。`context` は、1回に読み書きできるトークン数。
    pub async fn start(program: &Path, model: &Path, context: u32) -> Result<Self, String> {
        let failed = |e: std::io::Error| t!("error.llama", detail = e).into_owned();
        // 空いている番号を調べてから渡す
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr());
        let port = port.map_err(failed)?.port();
        // 手元のほかのプログラムやWebページから使われないようにする
        let key = Uuid::new_v4().to_string();
        let log = data_dir().join(format!(
            "llama-server-{}.log",
            model.file_stem().unwrap_or_default().to_string_lossy()
        ));
        let out = File::create(&log).map_err(failed)?;
        let mut command = Command::new(program);
        command
            .arg("-m")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["-c", &context.to_string(), "-np", "1", "--jinja"])
            .env("LLAMA_API_KEY", &key)
            .stdin(Stdio::null())
            .stdout(out.try_clone().map_err(failed)?)
            .stderr(out)
            .kill_on_drop(true);
        // 前の質問の結果をためるメモリ。初期値（8GB）では大きすぎる。引数で渡すと、対応していない
        // 版が起動しなくなる
        command.env("LLAMA_ARG_CACHE_RAM", "1024");
        // 増やしても速くならず、CPUを使い切ってほかのアプリが遅くなる
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        command.env("LLAMA_ARG_THREADS", threads(cores).to_string());
        if context > 16_384 {
            // 読んだ内容をためるメモリを、およそ半分にする
            command.env("LLAMA_ARG_CACHE_TYPE_K", "q8_0");
            command.env("LLAMA_ARG_CACHE_TYPE_V", "q8_0");
        }
        // 入らない分は、CPUで動く
        #[cfg(windows)]
        if let Ok(Some(margin)) = tokio::task::spawn_blocking(crate::gpu::margin).await {
            command.env("LLAMA_ARG_FIT_TARGET", margin.to_string());
        }
        // 黒いウィンドウを出さない（CREATE_NO_WINDOW）。ほかのアプリの処理を優先する
        // （BELOW_NORMAL_PRIORITY_CLASS）
        #[cfg(windows)]
        command.creation_flags(0x0800_0000 | 0x4000);
        let mut child = command.spawn().map_err(failed)?;
        #[cfg(windows)]
        let job = child.raw_handle().and_then(job::Job::new);
        let server = Server {
            url: format!("http://127.0.0.1:{port}/v1"),
            model: String::new(),
            key: Some(key),
            progress: true,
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

    #[test]
    fn context_fits_the_paper() {
        assert_eq!(tokens("abc 日本"), 3);
        assert_eq!(context(100), 16_384);
        assert_eq!(context(16_385), 32_768);
        assert_eq!(context(1_000_000), 131_072);
    }

    #[test]
    fn leaves_cpu_for_other_apps() {
        assert_eq!([2, 8, 16, 24, 32, 64].map(threads), [2, 4, 4, 6, 8, 8]);
    }
}
