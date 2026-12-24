//! 外部のAIエージェントが、論文を検索して読むためのMCPサーバー（標準入出力）。
//!
//! 読み取り専用。標準出力は通信に使うので、`println!` で何も書かない。

mod server;

use clap::Parser;
use papermagi_core::{
    Error, Result,
    cache::Cache,
    library::Library,
    paths,
    repository::{Repository, layout},
    storage::{StorageBackend, local_fs::LocalFsBackend},
    sync::FolderSyncCoordinator,
};
use rmcp::ServiceExt;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Parser)]
#[command(version, about = "PaperMagiの論文をAIから読むためのMCPサーバー")]
struct Args {
    /// 同期フォルダ（省略時は、アプリで最後に開いたフォルダ）
    #[arg(short, long, env = "PAPERMAGI_LIBRARY")]
    library: Option<PathBuf>,
    /// 端末ローカルのデータの置き場所（省略時はOSの標準の場所）
    #[arg(long, env = "PAPERMAGI_DATA_DIR")]
    data_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    // 相手はAIなので、AGENTS.mdと同じく日本語だけにしている
    papermagi_core::set_locale("ja");
    if let Err(e) = run(Args::parse()).await {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

/// アプリの設定にある、最後に開いたフォルダ。
fn last_library(data_dir: &Path) -> Option<PathBuf> {
    let json = std::fs::read(data_dir.join("desktop.json")).ok()?;
    let config: serde_json::Value = serde_json::from_slice(&json).ok()?;
    Some(config.get("library")?.as_str()?.into())
}

async fn open(args: Args) -> Result<Library> {
    let data_dir = args.data_dir.map_or_else(paths::default_data_dir, Ok)?;
    let folder = args
        .library
        .or_else(|| last_library(&data_dir))
        .ok_or_else(|| Error::Invalid("--library で同期フォルダを指定してください".into()))?;
    // 間違ったフォルダに、新しいライブラリを作らないようにする
    if !folder.join(layout::library().as_str()).is_file() {
        return Err(Error::Invalid(format!(
            "PaperMagiの同期フォルダではありません: {}",
            folder.display()
        )));
    }
    let storage: Arc<dyn StorageBackend> = Arc::new(LocalFsBackend::new(&folder)?);
    let info = Repository::new(storage.clone()).open_library().await?;
    let cache = Cache::open_shared(&paths::cache_path(&data_dir, info.library_id))?;
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    Library::open_read_only(storage, sync, cache).await
}

async fn run(args: Args) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let server = server::Server::new(open(args).await?);
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
