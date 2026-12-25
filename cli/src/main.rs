//! coreの動作確認用CLI。

use clap::{Parser, Subcommand};
use papermagi_core::{
    Error, Result,
    cache::{Cache, ListQuery, Scope},
    citation::{self, ExportFormat},
    filename, identifiers,
    library::{self, ImportAction, Library, SyncReport},
    mendeley,
    metadata::ReqwestClient,
    model::FileRole,
    paths,
    repository::Repository,
    storage::{StorageBackend, local_fs::LocalFsBackend},
    sync::FolderSyncCoordinator,
};
use papermagi_pdf::PdfEngine;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "papermagi", version, about = "PaperMagi 動作確認用CLI")]
struct Cli {
    /// 同期フォルダ
    #[arg(short, long, env = "PAPERMAGI_LIBRARY")]
    library: PathBuf,
    /// 端末ローカルのデータの置き場所（省略時はOSの標準の場所）
    #[arg(long, env = "PAPERMAGI_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// Crossrefに伝える連絡先メールアドレス
    #[arg(long, env = "PAPERMAGI_MAILTO")]
    mailto: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// PDFを取り込む。重複があれば取り込まずに知らせる
    Import {
        files: Vec<PathBuf>,
        /// 書誌情報を取得しない
        #[arg(long)]
        offline: bool,
        /// 重複していても新しい論文として取り込む
        #[arg(long, conflicts_with_all = ["merge", "attach"])]
        force: bool,
        /// 重複していたら、その論文に統合する
        #[arg(long, conflicts_with = "attach")]
        merge: bool,
        /// 指定した論文のSupporting Informationとして追加する
        #[arg(long)]
        attach: Option<Uuid>,
    },
    /// DOI / PMIDから登録する（複数可）
    Add { ids: Vec<String> },
    /// 文献ファイル（BibTeX / RIS / CSL-JSON）から登録する。登録済みの論文は増やさない
    AddFile {
        files: Vec<PathBuf>,
        /// 登録済みの論文にまだ入っていない情報がファイルにあれば、書き足す
        #[arg(long)]
        fill: bool,
    },
    /// 一覧と検索
    List {
        search: Option<String>,
        #[arg(long)]
        trash: bool,
    },
    /// 1件の内容をJSONで表示する
    Show { id: Uuid },
    /// ラベルを付ける（例: RNA/siRNA）
    Label { id: Uuid, path: String },
    /// 参考文献を整形して表示する
    Cite {
        ids: Vec<Uuid>,
        /// 書式の名前（省略時はACS）
        #[arg(long, default_value = citation::DEFAULT_STYLE)]
        style: String,
    },
    /// 文献ファイルの形で表示する（bib / ris / json）
    Export { format: String, ids: Vec<Uuid> },
    /// ゴミ箱に入れる
    Trash { id: Uuid },
    /// ゴミ箱から戻す
    Restore { id: Uuid },
    /// PDFの名前の書式を表示・変更する（プリセット名か、[{year}_]{title} のような書式）
    Filename { template: Option<String> },
    /// 既存のPDFの名前を、今の書式に合わせる。--apply がなければ予定を表示するだけ
    RenamePdfs {
        #[arg(long)]
        apply: bool,
    },
    /// 本文を取り出せていないPDFから、もう一度取り出す
    ExtractMissing,
    /// 無料で公開されているPDFを探して追加する
    FindPdf { ids: Vec<Uuid> },
    /// 重複していそうな論文を表示する。--merge を付けると、確実なものをまとめて統合する
    Duplicates {
        #[arg(long)]
        merge: bool,
    },
    /// 重複した論文を統合する。注釈やメモは両方のものを残す
    Merge {
        /// 残す論文
        keep: Uuid,
        #[arg(required = true)]
        others: Vec<Uuid>,
    },
    /// Mendeley Desktopの論文、PDF、注釈を取り込む。--apply がなければ数を表示するだけ
    ImportMendeley {
        /// データベースか、それが入っているフォルダ（省略時は標準の場所）
        path: Option<PathBuf>,
        /// 未読の論文を「あとで読む」に入れる
        #[arg(long)]
        unread: bool,
        #[arg(long)]
        apply: bool,
    },
    /// 撤回された論文がないかを調べる
    CheckRetractions,
    /// 同期フォルダの変更を取り込む
    Sync,
    /// キャッシュDBの場所を表示する
    CachePath,
}

#[tokio::main]
async fn main() {
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

fn print_report(r: &SyncReport) {
    println!(
        "更新 {} / 削除 {} / 競合の統合 {}",
        r.updated, r.removed, r.conflicts_resolved
    );
}

fn read(file: &Path) -> Result<Vec<u8>> {
    std::fs::read(file).map_err(|e| Error::Io {
        path: file.display().to_string(),
        message: e.to_string(),
    })
}

async fn run(cli: Cli) -> Result<()> {
    // 開発用なので、CLI自体の表示は日本語だけにしている
    papermagi_core::set_locale("ja");
    let storage: Arc<dyn StorageBackend> = Arc::new(LocalFsBackend::new(&cli.library)?);
    let data_dir = cli.data_dir.map_or_else(paths::default_data_dir, Ok)?;
    let info = Repository::new(storage.clone()).open_library().await?;
    let cache_path = paths::cache_path(&data_dir, info.library_id);
    let sync = Arc::new(FolderSyncCoordinator::new(storage.clone()));
    let (lib, report) = Library::open(
        storage,
        sync,
        Cache::open(&cache_path)?,
        paths::device_id(&data_dir)?,
    )
    .await?;
    let lib = match PdfEngine::start() {
        Ok(engine) => lib.with_text_extractor(Arc::new(engine)),
        Err(e) => {
            eprintln!("警告: {e}。日本語PDFの一部は本文を検索できません");
            lib
        }
    };
    for e in &report.errors {
        eprintln!("警告: {e}");
    }
    let http = || ReqwestClient::new(cli.mailto.as_deref());

    match cli.command {
        Command::Import {
            files,
            offline,
            force,
            merge,
            attach,
        } => {
            let client = if offline { None } else { Some(http()?) };
            for file in files {
                let data = read(&file)?;
                let name = file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let c = lib
                    .prepare_import(data, &name, client.as_ref().map(|c| c as _))
                    .await?;
                if let Some(e) = &c.metadata_error {
                    eprintln!("警告: {name}: 書誌情報を取得できませんでした: {e}");
                }
                if c.analysis.pages.iter().all(|p| p.trim().is_empty()) {
                    eprintln!(
                        "警告: {name}: テキストを取り出せませんでした（全文検索の対象になりません）"
                    );
                }
                let action = if let Some(paper_id) = attach {
                    ImportAction::AttachTo {
                        paper_id,
                        role: FileRole::Supporting,
                    }
                } else if let (Some(d), false) = (c.duplicates.first(), force) {
                    if !merge {
                        println!(
                            "重複のため取り込みません: {name} = {} {} {:?}",
                            d.paper_id, d.title, d.reasons
                        );
                        continue;
                    }
                    ImportAction::MergeInto {
                        paper_id: d.paper_id,
                    }
                } else {
                    ImportAction::CreateNew
                };
                let p = lib.commit_import(c, action).await?;
                println!("{}  {}", p.id, p.biblio.title);
            }
        }
        Command::Add { ids } => {
            let client = http()?;
            for raw in ids {
                let Some(id) = identifiers::parse(&raw) else {
                    eprintln!("警告: DOIでもPMIDでもありません: {raw}");
                    continue;
                };
                match lib.add_by_identifier(&client, &id).await {
                    Ok(Ok(p)) => println!("{}  {}", p.id, p.biblio.title),
                    Ok(Err(d)) => println!("登録済みです: {} {}", d[0].paper_id, d[0].title),
                    Err(e) => eprintln!("警告: {raw}: {e}"),
                }
            }
        }
        Command::AddFile { files, fill } => {
            for file in files {
                let data = read(&file)?;
                let r = lib.import_references(&data, file.parent()).await?;
                let mut pdfs = r.pdfs;
                for m in &r.missing {
                    eprintln!("警告: ファイルが見つかりません: {} ({})", m.path, m.title);
                }
                for p in &r.problems {
                    eprintln!("警告: {p}");
                }
                println!("追加 {} / 登録済み {}", r.added, r.known);
                if fill {
                    pdfs.extend(r.fillable.iter().flat_map(|k| k.pdfs.clone()));
                    let n = lib.fill_references(r.fillable).await?;
                    println!("{n}件の論文に情報を追加しました");
                } else if !r.fillable.is_empty() {
                    println!("ファイルには、登録済みの論文にない情報があります（--fill で追加）:");
                    for k in &r.fillable {
                        println!("  {}: {}", k.title, k.fields.join("、"));
                    }
                }
                for p in &pdfs {
                    match lib.attach_pdf(p).await {
                        Ok(()) => println!("PDFを追加: {}", p.path.display()),
                        Err(e) => eprintln!("警告: {e}"),
                    }
                }
            }
        }
        Command::List { search, trash } => {
            let q = ListQuery {
                scope: if trash { Scope::Trash } else { Scope::All },
                search: search.unwrap_or_default(),
                ..Default::default()
            };
            for r in lib.list(&q)? {
                let year = r.year.map_or("----".into(), |y| y.to_string());
                println!(
                    "{}  {year}  {}  {}",
                    r.id,
                    if r.has_pdf { "PDF" } else { "---" },
                    r.title
                );
            }
        }
        Command::Show { id } => {
            let p = lib.repository().paper(id).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&p).map_err(|e| Error::Invalid(e.to_string()))?
            );
        }
        Command::Label { id, path } => drop(lib.add_label(id, &path).await?),
        Command::Cite { ids, style } => {
            let papers = lib.papers(&ids).await?;
            print!("{}", lib.cite(&papers, &style).await?.entries_plain());
        }
        Command::Export { format, ids } => {
            let format = ExportFormat::ALL
                .into_iter()
                .find(|f| f.extension() == format)
                .ok_or_else(|| Error::Invalid(format!("使えない形式です: {format}")))?;
            let papers = lib.papers(&ids).await?;
            print!(
                "{}",
                citation::export(&papers.iter().collect::<Vec<_>>(), format)
            );
        }
        Command::Trash { id } => drop(lib.trash(id).await?),
        Command::Restore { id } => drop(lib.restore(id).await?),
        Command::Filename { template } => {
            let s = match template {
                Some(t) => lib.set_filename_template(&t).await?,
                None => lib.repository().settings().await?,
            };
            println!("現在の書式: {}\n\nプリセット:", s.pdf_filename_template);
            for (name, t) in filename::PRESETS {
                println!("  {name:<32} {t}");
            }
        }
        Command::RenamePdfs { apply } => {
            let (list, errors) = lib.rename_all_pdfs(!apply).await?;
            for r in &list {
                println!("{} -> {}", r.from.file_name(), r.to.file_name());
            }
            for e in errors {
                eprintln!("警告: {e}");
            }
            println!(
                "{}件{}",
                list.len(),
                if apply {
                    "の名前を変えました"
                } else {
                    "が対象です（--apply で実行）"
                }
            );
        }
        Command::ExtractMissing => {
            println!(
                "{}件の本文を取り出しました",
                lib.extract_missing_texts().await?
            );
        }
        Command::FindPdf { ids } => {
            let r = lib.find_open_pdfs(&http()?, &ids).await?;
            println!("{}", r.summary());
            for l in r.links {
                println!("{}\t{}", l.url, l.title);
            }
        }
        Command::Duplicates { merge } => {
            if merge {
                let (done, error) = lib.merge_certain().await?;
                println!("{}組を統合しました", done.len());
                if let Some(e) = error {
                    println!("統合できなかったものがあります: {e}");
                }
            }
            for g in lib.duplicate_groups()? {
                let c = lib.duplicate_choices(&g.ids).await?;
                let sure = if g.certain { "確実" } else { "要確認" };
                println!("[{sure}] {:?}", g.reasons);
                for p in c.papers {
                    let mark = if p.id == c.keep { "*" } else { " " };
                    println!("{mark} {}\t{}\t{}", p.id, p.source, p.title);
                }
            }
        }
        Command::Merge { keep, others } => {
            for id in others {
                lib.merge_papers(keep, id).await?;
            }
            println!("統合しました");
        }
        Command::ImportMendeley {
            path,
            unread,
            apply,
        } => {
            let path = path.or_else(mendeley::find);
            let path = path.ok_or_else(|| Error::NotFound("Mendeley Desktop".into()))?;
            let contents = mendeley::open(&path)?;
            println!("{:#?}", contents.summary());
            if apply {
                let r = lib.import_mendeley(contents, unread).await?;
                let (added, known, waiting) = (r.added, r.known, r.waiting);
                println!("追加 {added} / 登録済み {known} / PDFのない注釈 {waiting}");
                let mut notes = 0;
                for p in &r.files {
                    match lib.attach_mendeley(p).await {
                        Ok((n, problems)) => {
                            notes += n;
                            problems.iter().for_each(|p| eprintln!("警告: {p}"));
                        }
                        Err(e) => eprintln!("警告: {e}"),
                    }
                }
                println!("ファイルのある論文 {} / 付けた注釈 {notes}", r.files.len());
            }
        }
        Command::CheckRetractions => {
            let http = http()?;
            let mut found = 0;
            loop {
                let r = lib.check_retractions(&http).await?;
                found += r.found;
                if !r.more {
                    break;
                }
                tokio::time::sleep(library::RETRACTION_INTERVAL).await;
            }
            println!("撤回された論文: 新しく{found}件");
        }
        Command::Sync => print_report(&report),
        Command::CachePath => println!("{}", cache_path.display()),
    }
    Ok(())
}
