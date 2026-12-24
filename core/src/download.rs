//! 翻訳モデルの一覧と、ダウンロード。
//!
//! 保存先は端末ローカルなので `std::fs` を使ってよい。

use crate::{Error, Result};
use rust_i18n::t;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// 翻訳モデルの種類。頼み方と利用条件が違う。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// PLaMo 3 Translate。商用利用に制限がある。
    Plamo,
    /// TencentのHy-MT。Apache License 2.0。
    HyMt,
}

impl Family {
    /// ファイルの先頭に書いてあるモデルの名前から調べる。翻訳用でなければ `None`。
    pub fn of(path: &Path) -> Option<Self> {
        let mut head = vec![];
        let read = File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head));
        if read.is_err() || !head.starts_with(b"GGUF") {
            return None;
        }
        let head = head.to_ascii_lowercase();
        let has = |word: &[u8]| head.windows(word.len()).any(|w| w == word);
        if has(b"plamo3") && has(b"translate") {
            Some(Self::Plamo)
        } else if has(b"hunyuan-dense") && (has(b"hy-mt") || has(b"hy mt")) {
            Some(Self::HyMt)
        } else {
            None
        }
    }

    /// 使う前に、利用条件への同意が要るか。
    pub fn needs_agreement(self) -> bool {
        self == Self::Plamo
    }
}

/// PLaMoの利用条件。
pub const LICENSE_URL: &str = "https://plamo.preferredai.jp/info/plamo-community-license-ja";

/// 配布されているモデル。
pub struct Model {
    pub name: &'static str,
    pub family: Family,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// 種類ごとに小さい順。先頭がおすすめ。
pub const MODELS: [Model; 5] = [
    Model {
        name: "PLaMo 3 Translate 0.8B",
        family: Family::Plamo,
        url: "https://huggingface.co/pfnet/plamo-3-translate-0.8b-GGUF/resolve/437115d67f543bcf630eac1cdc0735f8cdee4b2e/plamo-3-translate-0.8b-Q4_K_M.gguf",
        size: 573_126_848,
        sha256: "70891ec70dc7ab4205745a38307867c2881b99239f20327927633abfe4bc9ec6",
    },
    Model {
        name: "PLaMo 3 Translate 2B",
        family: Family::Plamo,
        url: "https://huggingface.co/pfnet/plamo-3-translate-2b-GGUF/resolve/784723518cc5a92bdca184a79b4b9934c9543b2d/plamo-3-translate-2b-Q4_K_M.gguf",
        size: 1_807_203_040,
        sha256: "1ffd9073afcc70e35ccc942428aa2b73d7aa2b9ea779bf504b775369e0276c13",
    },
    Model {
        name: "PLaMo 3 Translate 8B",
        family: Family::Plamo,
        url: "https://huggingface.co/pfnet/plamo-3-translate-8b-GGUF/resolve/ac627e5679d01c716bddea731fa310a1b57f1d43/plamo-3-translate-8b-Q4_K_M.gguf",
        size: 5_280_445_728,
        sha256: "94e5d3f91b421f7c8900ddaac27b11a19f7441426c954bbb25a2fd60a1640187",
    },
    Model {
        name: "Hy-MT3 1.8B",
        family: Family::HyMt,
        url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
        size: 1_348_432_160,
        sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
    },
    Model {
        name: "Hy-MT3 7B",
        family: Family::HyMt,
        url: "https://huggingface.co/tencent/Hy-MT3-7B-GGUF/resolve/4447cb3fa166b0a9b7219fe942a7fa979ac46423/Hy-MT3-7B-Q4_K_M.gguf",
        size: 5_145_531_232,
        sha256: "e08a5098918c6615e1a84fbe714637237bfdc832e17761bdde4bb65878eb17c9",
    },
];

fn io(path: &Path) -> impl Fn(std::io::Error) -> Error {
    let path = path.display().to_string();
    move |e| Error::Io {
        path: path.clone(),
        message: e.to_string(),
    }
}

impl Model {
    pub fn file_name(&self) -> &'static str {
        self.url.rsplit('/').next().unwrap_or(self.url)
    }

    /// `path` が、このモデルのファイルか。
    pub fn is(&self, path: &Path) -> bool {
        path.file_name().is_some_and(|n| n == self.file_name())
    }

    /// `dir` に保存する。`on` には、届いた量（バイト）を渡す。
    ///
    /// 途中でやめても、次は続きから始める。
    pub async fn download(&self, dir: &Path, mut on: impl FnMut(u64) + Send) -> Result<PathBuf> {
        let path = dir.join(self.file_name());
        let part = dir.join(format!("{}.part", self.file_name()));
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let mut file = File::options()
            .create(true)
            .append(true)
            .read(true)
            .open(&part)
            .map_err(io(&part))?;
        let mut hash = Sha256::new();
        let mut done = read_into(&mut file, &mut hash).map_err(io(&part))?;
        let failed = |e: reqwest::Error| Error::Http(e.to_string());
        if done < self.size {
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(20))
                .read_timeout(Duration::from_secs(60))
                .build()
                .map_err(failed)?;
            let request = client
                .get(self.url)
                .header("range", format!("bytes={done}-"));
            let mut res = request.send().await.map_err(failed)?;
            res.error_for_status_ref().map_err(failed)?;
            // 続きから送れないサーバーは、最初から送ってくる
            if done > 0 && res.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                file.set_len(0).map_err(io(&part))?;
                (hash, done) = (Sha256::new(), 0);
            }
            on(done);
            while let Some(bytes) = res.chunk().await.map_err(failed)? {
                file.write_all(&bytes).map_err(io(&part))?;
                hash.update(&bytes);
                done += bytes.len() as u64;
                on(done);
                if done > self.size {
                    break;
                }
            }
        }
        drop(file);
        if done < self.size {
            return Err(Error::Http(t!("error.download_stopped").into_owned()));
        }
        if format!("{:x}", hash.finalize()) != self.sha256 {
            std::fs::remove_file(&part).map_err(io(&part))?;
            return Err(Error::Invalid(t!("error.download_broken").into_owned()));
        }
        std::fs::rename(&part, &path).map_err(io(&path))?;
        Ok(path)
    }
}

fn read_into(file: &mut File, hash: &mut Sha256) -> std::io::Result<u64> {
    let mut buffer = vec![0; 1 << 20];
    let mut done = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(done);
        }
        hash.update(&buffer[..n]);
        done += n as u64;
    }
}

/// `dir` と、その中のフォルダにある、翻訳に使えるモデル。
pub fn find_models(dir: &Path) -> Vec<PathBuf> {
    let list = |d: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(d).into_iter().flatten().flatten();
        entries.map(|e| e.path()).collect()
    };
    let mut files = list(dir);
    let inside: Vec<PathBuf> = files.iter().filter(|p| p.is_dir()).cloned().collect();
    files.extend(inside.iter().flat_map(|d| list(d)));
    files.retain(|p| p.extension().is_some_and(|e| e == "gguf") && Family::of(p).is_some());
    let size = |p: &PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
    files.sort_by_key(size);
    files
}
