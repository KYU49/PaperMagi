//! UI・CLI・MCPサーバーから呼ぶ操作の窓口。
//!
//! 変更は「同期フォルダに書く → キャッシュに反映する」の順で行う。途中で止まっても、
//! 次の [`Library::sync`] でキャッシュが追いつく。

use crate::{
    Error, Result, agents_md, annotations,
    cache::{Cache, Counts, DuplicateReason, ListQuery, PaperRow, Scope, title_key},
    citation::{self, Formatted, StyleInfo},
    filename,
    identifiers::{self, Identifier},
    metadata::{self, HttpClient},
    model::*,
    pdf::{self, PdfAnalysis, TextExtractor},
    references,
    repository::{Repository, layout},
    storage::{self, FileMeta, RelPath, StorageBackend},
    sync::{SyncCoordinator, conflict},
    translate::{Drafts, Field, Translation},
};
use futures_util::{StreamExt, stream};
use rust_i18n::t;
use serde::Serialize;
use serde_json::Map;
use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

mod cited;
mod duplicates;
mod files;
#[cfg(feature = "native")]
mod mendeley;

use files::Place;

pub use duplicates::{DuplicateChoices, DuplicateDetail, Merged};
#[cfg(feature = "native")]
pub use mendeley::{MendeleyFiles, MendeleyImport};

pub struct Library {
    repo: Repository,
    sync: Arc<dyn SyncCoordinator>,
    cache: Mutex<Cache>,
    /// 画面に出すために読む接続。作れない環境では `cache` を使う。
    reader: Option<Mutex<Cache>>,
    device_id: Uuid,
    extractor: Option<Arc<dyn TextExtractor>>,
    read_only: bool,
    /// 注釈の読み込みから保存までを、1つずつ行うための鍵。
    annotating: async_lock::Mutex<()>,
    /// JSONを読んで書き戻す間の鍵。ブラウザのように1件ごとの待ち時間が長い環境では、続けて操作すると
    /// 読み書きが重なり、先の変更が失われる。`annotating` と両方使うときは、`annotating` を先に取る。
    editing: async_lock::Mutex<()>,
    /// 同期を1つずつ行うための鍵。ほかの鍵より先に取る。
    syncing: async_lock::Mutex<()>,
    /// 論文を取り込むための鍵。`syncing` の次、`annotating` と `editing` より先に取る。
    reading: async_lock::Mutex<()>,
    /// 最初の同期が終わった。
    prepared: AtomicBool,
    /// 開いた後に、すべての論文を確かめた。
    loaded: AtomicBool,
    loading: Mutex<Option<Loading>>,
    stopped: AtomicBool,
}

#[derive(Debug, Default)]
pub struct SyncReport {
    pub updated: usize,
    pub removed: usize,
    pub conflicts_resolved: usize,
    /// 読めなかったファイル。同期の途中のこともあるので、次の同期でもう一度試す。
    pub errors: Vec<Error>,
}

/// 取り込む前のPDF。重複の扱いを利用者に選んでもらってから [`Library::commit_import`] に渡す。
#[derive(Debug)]
pub struct ImportCandidate {
    data: Vec<u8>,
    pub file_name: String,
    pub analysis: PdfAnalysis,
    pub biblio: Biblio,
    pub duplicates: Vec<Duplicate>,
    /// 書誌情報を取得できなかった理由。取り込み自体はできる。
    pub metadata_error: Option<Error>,
}

/// 続けて [`Library::check_retractions`] を呼ぶときに空ける時間。Crossrefは、続けて問い合わせると断る。
pub const RETRACTION_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1500);

/// [`Library::check_retractions`] の結果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct RetractionCheck {
    /// 新しく、撤回されていると分かった論文の数。
    pub found: usize,
    /// まだ調べていない論文がある。
    pub more: bool,
}

/// [`Library::find_open_pdfs`] の結果。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OpenPdfs {
    pub added: usize,
    /// `added` のうち、査読前の原稿の数。
    pub preprints: usize,
    /// 公開されているPDFが見つからなかった論文の数。
    pub missing: usize,
    /// 公開されているが、取得できなかった論文。ブラウザで開けば見られることが多い。
    pub links: Vec<OpenLink>,
    /// 途中でやめた理由。
    pub error: Option<String>,
}

impl OpenPdfs {
    /// 画面に出す知らせ。何もしていなければ空。
    pub fn summary(&self) -> String {
        let mut parts = vec![];
        if self.added > 0 {
            parts.push(t!("pdf.added", n = self.added));
        }
        if self.preprints > 0 {
            parts.push(t!("pdf.preprints", n = self.preprints));
        }
        if self.missing == 1 && self.added == 0 && self.links.is_empty() {
            parts.push(t!("pdf.none"));
        } else if self.missing > 0 {
            parts.push(t!("pdf.missing", n = self.missing));
        }
        parts.extend(self.error.as_deref().map(Into::into));
        parts.join(" / ")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OpenLink {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Duplicate {
    pub paper_id: Uuid,
    pub title: String,
    pub in_trash: bool,
    /// 本文のPDFがあるか。なければ、取り込むPDFを本文にできる。
    pub has_main: bool,
    pub reasons: Vec<DuplicateReason>,
}

/// 「スキップ」は、[`ImportCandidate`] を渡さずに捨てればよい。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImportAction {
    CreateNew,
    /// 既存の論文にPDFを追加する。書誌情報は変えない。
    AttachTo {
        paper_id: Uuid,
        role: FileRole,
    },
    /// 既存の論文にPDFを追加し、空いている書誌の項目も埋める。
    /// 本文のPDFがなければ本文、あれば補足資料にする。
    MergeInto {
        paper_id: Uuid,
    },
}

/// 文献ファイル（BibTeX / RIS / CSL-JSON）を取り込んだ結果。
#[derive(Debug, Default)]
pub struct ReferenceImport {
    pub added: usize,
    /// すでに登録されていた数。ファイルの中での重複も含む。
    pub known: usize,
    /// 登録済みの論文のうち、まだ入っていない情報がファイルにあるもの。
    /// 利用者が望めば [`Library::fill_references`] に渡す。
    pub fillable: Vec<KnownReference>,
    /// 追加した論文のPDF。[`Library::attach_pdf`] に渡す。時間がかかるので、論文の追加とは分けている。
    pub pdfs: Vec<LinkedPdf>,
    /// 読めなかった文献の説明。
    pub problems: Vec<String>,
    pub missing: Vec<MissingFile>,
}

/// 取り込むデータに書かれているのに、見つからなかったファイル。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MissingFile {
    pub paper_id: Uuid,
    /// 論文の題名。
    pub title: String,
    /// 書かれていた場所。分からなければ空。
    pub path: String,
}

/// 文献ファイルに書かれていて、実際にあったPDF。
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedPdf {
    pub paper_id: Uuid,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KnownReference {
    pub paper_id: Uuid,
    /// 登録済みの論文の題名。
    pub title: String,
    /// 書き足せる項目の名前（「DOI」「巻」など）。利用者が選ぶときに見せる。
    pub fields: Vec<String>,
    /// 論文にPDFが1つもないときに、足せるPDF。書誌情報と違い、[`Library::attach_pdf`] で足す。
    pub pdfs: Vec<LinkedPdf>,
    biblio: Biblio,
    memo: String,
}

/// `b` では空で、`other` には入っている項目の名前。
fn missing_fields(b: &Biblio, other: &Biblio) -> Vec<String> {
    let lacks = |a: &Option<String>, b: &Option<String>| a.is_none() && b.is_some();
    [
        (
            b.authors.is_empty() && !other.authors.is_empty(),
            t!("column.authors"),
        ),
        (
            lacks(&b.container_title, &other.container_title),
            t!("column.journal"),
        ),
        (
            lacks(&b.container_title_short, &other.container_title_short),
            t!("field.journal_short"),
        ),
        (
            b.issued.is_none() && other.issued.is_some(),
            t!("column.year"),
        ),
        (lacks(&b.volume, &other.volume), t!("edit.volume")),
        (lacks(&b.issue, &other.issue), t!("edit.issue")),
        (lacks(&b.page, &other.page), t!("edit.page")),
        (lacks(&b.publisher, &other.publisher), t!("edit.publisher")),
        (lacks(&b.doi, &other.doi), "DOI".into()),
        (lacks(&b.pmid, &other.pmid), "PMID".into()),
        (
            lacks(&b.abstract_text, &other.abstract_text),
            t!("paper.abstract"),
        ),
        (
            b.keywords.is_empty() && !other.keywords.is_empty(),
            t!("paper.keywords"),
        ),
    ]
    .into_iter()
    .filter(|(missing, _)| *missing)
    .map(|(_, name)| name.into_owned())
    .collect()
}

/// 登録済みの論文を、文献ファイルの内容から探すための索引。
///
/// 1件ごとにDBを調べると、登録したばかりでまだ反映していない論文が見つからない。
#[derive(Default)]
struct KnownPapers {
    ids: HashMap<Identifier, Uuid>,
    titles: HashMap<String, Vec<KnownPaper>>,
}

struct KnownPaper {
    id: Uuid,
    authors: String,
    year: Option<i32>,
    doi: Option<String>,
    pmid: Option<String>,
}

impl KnownPapers {
    fn insert(&mut self, title: &str, p: KnownPaper) {
        if let Some(d) = &p.doi {
            self.ids.entry(Identifier::Doi(d.clone())).or_insert(p.id);
        }
        if let Some(m) = &p.pmid {
            self.ids.entry(Identifier::Pmid(m.clone())).or_insert(p.id);
        }
        self.titles.entry(title_key(title)).or_default().push(p);
    }

    /// DOIかPMIDが同じか、題名・年・筆頭著者が同じ論文。古い論文や書籍にはDOIがないので、
    /// 題名でも見分けないと、同じファイルを取り込み直すたびに増えてしまう。
    fn find(&self, b: &Biblio) -> Option<Uuid> {
        let doi = b.doi.clone().map(Identifier::Doi);
        let pmid = b.pmid.clone().map(Identifier::Pmid);
        if let Some(id) = [doi, pmid].iter().flatten().find_map(|i| self.ids.get(i)) {
            return Some(*id);
        }
        fn conflict<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            matches!((a, b), (Some(a), Some(b)) if a != b)
        }
        let author = b.authors.first().map(|a| {
            let name = a.family.clone().unwrap_or_else(|| a.display());
            name.to_lowercase()
        });
        let same = |p: &&KnownPaper| {
            !conflict(&p.doi, &b.doi)
                && !conflict(&p.pmid, &b.pmid)
                && p.year == b.issued.map(|d| d.year)
                && match &author {
                    Some(a) => p.authors.to_lowercase().contains(a),
                    None => p.authors.is_empty(),
                }
        };
        let found = self.titles.get(&title_key(&b.title))?.iter().find(same);
        found.map(|p| p.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfChange {
    /// 取り込んだときのまま。
    Unmodified,
    /// 注釈だけが変わっている（このアプリか他のアプリで注釈を付けた）。
    AnnotationsOnly,
    /// ページの内容が変わっている。別のPDFに差し替えられた可能性がある。
    ContentChanged,
}

/// PDFの名前の変更（予定または結果）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub paper_id: Uuid,
    pub file_id: Uuid,
    pub from: RelPath,
    pub to: RelPath,
}

/// 同時に読むファイルの数。ブラウザやクラウドでは、1件ごとの待ち時間が長い。
const PARALLEL: usize = 16;

/// 一度に登録する論文の数。
const PAPERS_AT_ONCE: usize = 64;

/// 開いてから最初の同期の進み具合。`all` が0なら、まだ調べている。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Loading {
    pub done: usize,
    pub all: usize,
}

/// 論文を反映した後に、続けて反映するもの。
struct Rest {
    papers: Vec<Paper>,
    notes: Vec<Uuid>,
    states: Vec<Uuid>,
    bodies: Vec<Uuid>,
    /// 変わったファイル。論文は、もう反映したので含まない。
    done: Vec<FileMeta>,
    removed: Vec<RelPath>,
}

/// 途中で失敗したり、やめたりしても、最後に行う。
struct OnDrop<F: Fn()>(F);

impl<F: Fn()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// いくつかずつ同時に行い、結果を元の順に並べる。
async fn gather<F: Future>(jobs: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    stream::iter(jobs).buffered(PARALLEL).collect().await
}

impl Library {
    pub async fn open(
        storage: Arc<dyn StorageBackend>,
        sync: Arc<dyn SyncCoordinator>,
        cache: Cache,
        device_id: Uuid,
    ) -> Result<(Self, SyncReport)> {
        let lib = Self::attach(storage, sync, cache, device_id);
        lib.repo.open_library().await?;
        let report = lib.sync().await?;
        Ok((lib, report))
    }

    /// 同期フォルダを調べずに、キャッシュの内容だけですぐに開く。
    ///
    /// 開いたら [`Self::sync`] を裏で呼ぶ。論文が多いと、終わるまで時間がかかる。それまでは、一覧に
    /// 前に開いたときの内容が出る。論文がそろっていないと正しくできない操作は、そろうまで待つ。
    pub fn attach(
        storage: Arc<dyn StorageBackend>,
        sync: Arc<dyn SyncCoordinator>,
        cache: Cache,
        device_id: Uuid,
    ) -> Self {
        Self::new(Repository::new(storage), sync, cache, device_id)
    }

    /// 同期フォルダに何も書き込まずに開く。アプリと同時に動くMCPサーバーのため。
    ///
    /// 競合の統合も行わない。アプリと同時に統合すると、片方の結果を失うことがある。
    pub async fn open_read_only(
        storage: Arc<dyn StorageBackend>,
        sync: Arc<dyn SyncCoordinator>,
        cache: Cache,
    ) -> Result<Self> {
        let mut lib = Self::new(Repository::new(storage), sync, cache, Uuid::nil());
        lib.read_only = true;
        lib.sync().await?;
        Ok(lib)
    }

    fn new(
        repo: Repository,
        sync: Arc<dyn SyncCoordinator>,
        cache: Cache,
        device_id: Uuid,
    ) -> Self {
        Self {
            repo,
            sync,
            reader: cache.reader().map(Mutex::new),
            cache: Mutex::new(cache),
            prepared: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
            loading: Mutex::new(None),
            stopped: AtomicBool::new(false),
            syncing: async_lock::Mutex::new(()),
            reading: async_lock::Mutex::new(()),
            device_id,
            extractor: None,
            read_only: false,
            annotating: async_lock::Mutex::new(()),
            editing: async_lock::Mutex::new(()),
        }
    }

    /// PDFのテキスト抽出に使う処理を指定する。
    pub fn with_text_extractor(mut self, extractor: Arc<dyn TextExtractor>) -> Self {
        self.extractor = Some(extractor);
        self
    }

    pub fn repository(&self) -> &Repository {
        &self.repo
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        lock(&self.cache)
    }

    /// 画面に出すために読む。裏で多くの論文を取り込んでいる間も、待たずに読める。
    fn view(&self) -> MutexGuard<'_, Cache> {
        lock(self.reader.as_ref().unwrap_or(&self.cache))
    }

    /// 開いてから最初の同期の進み具合。終わっていれば `None`。
    pub fn loading(&self) -> Option<Loading> {
        *lock(&self.loading)
    }

    /// 途中の同期をやめる。別のフォルダを開くときと、アプリを終了するときに呼ぶ。
    ///
    /// 読み終えた分は残り、次に開いたときに続きから読む。
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    fn check_stopped(&self) -> Result<()> {
        match self.stopped.load(Ordering::Acquire) {
            true => Err(Error::Stopped),
            false => Ok(()),
        }
    }

    /// 論文がすべてそろうまで待つ。そろう前に重複を調べると見落とし、ほかの論文が使っているPDFを
    /// 消すと元に戻せない。`annotating` か `editing` の鍵を取る前に呼ぶ。
    async fn ready(&self) -> Result<()> {
        if self.loaded.load(Ordering::Acquire) {
            return Ok(());
        }
        let _reading = self.reading.lock().await;
        if self.loaded.load(Ordering::Acquire) {
            return Ok(());
        }
        // 本文などは、次の同期で読む
        self.sync_papers(&mut SyncReport::default()).await.map(drop)
    }

    async fn write_agents_md(&self) -> Result<()> {
        let path = layout::agents();
        // 内容が同じなら書かない。複数端末で起動するたびに同期が走るのを防ぐ
        if self.repo.text(&path).await?.as_deref() != Some(agents_md::CONTENT.as_str()) {
            self.repo
                .storage()
                .write_atomic(&path, agents_md::CONTENT.as_bytes())
                .await?;
        }
        Ok(())
    }

    /// 同期フォルダの変更をキャッシュに反映する。
    pub async fn sync(&self) -> Result<SyncReport> {
        let _syncing = self.syncing.lock().await;
        if self.prepared.load(Ordering::Acquire) {
            return self.sync_all().await;
        }
        *lock(&self.loading) = Some(Loading::default());
        let _end = OnDrop(|| *lock(&self.loading) = None);
        if !self.read_only {
            self.write_agents_md().await?;
        }
        let report = self.sync_all().await?;
        if !self.read_only {
            // 消せなくても困らない。次に開いたときにまた試す
            let _ = storage::empty_old_trash(self.repo.storage(), now()).await;
        }
        self.prepared.store(true, Ordering::Release);
        Ok(report)
    }

    async fn sync_all(&self) -> Result<SyncReport> {
        let mut report = SyncReport::default();
        let rest = {
            let _reading = self.reading.lock().await;
            self.sync_papers(&mut report).await?
        };
        self.apply_rest(rest, &mut report).await?;
        Ok(report)
    }

    /// 変更を調べ、論文とラベルなどを反映する。`reading` の鍵を取ってから呼ぶ。
    async fn sync_papers(&self, report: &mut SyncReport) -> Result<Rest> {
        let known = self.cache().known_files()?;
        let mut changes = self.sync.detect_changes(&known).await?;
        for c in changes.conflicts.iter().filter(|_| !self.read_only) {
            let _annotating = self.annotating.lock().await;
            let _editing = self.editing.lock().await;
            match conflict::resolve(&self.repo, c).await {
                Ok(()) => report.conflicts_resolved += 1,
                Err(e) => report.errors.push(e),
            }
        }
        if report.conflicts_resolved > 0 {
            changes = self.sync.detect_changes(&known).await?;
        }
        report.removed = changes.removed.len();
        if let Some(l) = lock(&self.loading).as_mut() {
            *l = Loading {
                done: 0,
                all: changes.changed.len(),
            };
        }
        let rest = self
            .apply_papers(changes.changed, changes.removed, report)
            .await?;
        self.loaded.store(true, Ordering::Release);
        Ok(rest)
    }

    /// 進み具合を進める。
    fn step(&self, n: usize) {
        if let Some(l) = lock(&self.loading).as_mut() {
            l.done = (l.done + n).min(l.all);
        }
    }

    /// 一覧に出すもの（論文、ラベル、マーク、題名の訳文）を反映し、残りを返す。
    async fn apply_papers(
        &self,
        changed: Vec<FileMeta>,
        removed: Vec<RelPath>,
        report: &mut SyncReport,
    ) -> Result<Rest> {
        let mut papers = vec![];
        let (mut labels, mut marks, mut titles) = (None, None, None);
        let (mut notes, mut bodies, mut states) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut gone = vec![];
        let mut done = vec![];

        for path in &removed {
            let Some(id) = paper_id(path) else { continue };
            match area(path) {
                layout::PAPERS => gone.push(id),
                layout::ANNOTATIONS => {
                    notes.insert(id);
                }
                layout::TEXTS => {
                    bodies.insert(id);
                }
                _ => {
                    states.insert(id);
                }
            }
        }
        if removed.contains(&layout::labels()) {
            labels = Some(LabelSet::default());
        }
        if removed.contains(&layout::marks()) {
            marks = Some(MarkSet::default());
        }
        if removed.contains(&layout::titles()) {
            titles = Some(TranslatedTitles::default());
        }
        let (mut paper_files, others): (Vec<FileMeta>, Vec<FileMeta>) = changed
            .into_iter()
            .partition(|m| area(&m.path) == layout::PAPERS && paper_id(&m.path).is_some());
        // UUIDは作った順に並ぶ。最近追加した論文から読む
        paper_files.sort_by(|a, b| b.path.cmp(&a.path));
        for meta in others {
            let path = &meta.path;
            let result = match (area(path), paper_id(path)) {
                (layout::ANNOTATIONS, Some(id)) => {
                    notes.insert(id);
                    Ok(())
                }
                (layout::TEXTS, Some(id)) => {
                    bodies.insert(id);
                    Ok(())
                }
                (layout::STATE, Some(id)) => {
                    states.insert(id);
                    Ok(())
                }
                _ if *path == layout::marks() => self.repo.marks().await.map(|m| marks = Some(m)),
                _ if *path == layout::titles() => {
                    self.repo.titles().await.map(|t| titles = Some(t))
                }
                _ => self.repo.labels().await.map(|l| labels = Some(l)),
            };
            match result {
                Ok(()) => done.push(meta),
                Err(e) => report.errors.push(e),
            }
        }

        // 題名の訳文だけが変わった論文も、一覧と検索に反映する
        if let Some(t) = &titles {
            let mut ids = self.cache().transaction(|c| c.set_titles(t))?;
            for meta in &paper_files {
                paper_id(&meta.path).map(|id| ids.remove(&id));
            }
            // まだ届いていない論文は、届いたときに反映する
            let read = ids.into_iter().map(|id| self.repo.paper(id));
            papers.extend(gather(read).await.into_iter().flatten());
        }
        self.cache().transaction(|c| {
            for id in &gone {
                c.remove_paper(*id)?;
                // 論文が同期で戻ってきたとき、本文やメモも取り込み直せるようにする
                c.forget_paper_files(*id)?;
            }
            for p in &papers {
                c.upsert_paper(p)?;
            }
            if let Some(l) = &labels {
                c.set_labels(l)?;
            }
            if let Some(m) = &marks {
                c.set_marks(m)?;
            }
            Ok(())
        })?;
        // 途中でやめても続きから読めるように、少しずつ登録する。画面にも、読めたものから出る
        for chunk in paper_files.chunks(PAPERS_AT_ONCE) {
            self.check_stopped()?;
            let read: Vec<_> = chunk
                .iter()
                .map(|m| self.repo.read_json::<Paper>(&m.path))
                .collect();
            let mut read_now = vec![];
            for (meta, paper) in chunk.iter().zip(gather(read).await) {
                match paper {
                    Ok(p) => read_now.push((meta, p)),
                    Err(e) => report.errors.push(e),
                }
            }
            self.cache().transaction(|c| {
                for (meta, p) in &read_now {
                    c.upsert_paper(p)?;
                    c.mark_synced(meta)?;
                }
                Ok(())
            })?;
            report.updated += read_now.len();
            papers.extend(read_now.into_iter().map(|(_, p)| p));
            self.step(chunk.len());
        }
        Ok(Rest {
            papers,
            notes: notes.into_iter().collect(),
            states: states.into_iter().collect(),
            bodies: bodies.into_iter().collect(),
            done,
            removed,
        })
    }

    /// 検索に使うメモと本文、最後に読んだ日を反映する。論文を先に登録しないと、結びつける先がない。
    async fn apply_rest(&self, rest: Rest, report: &mut SyncReport) -> Result<()> {
        // ファイルごとに、反映できたら「取り込み済み」にする。できなければ、次の同期で再び対象になる
        let mut waiting: HashMap<(&str, Uuid), Vec<&FileMeta>> = HashMap::new();
        let mut others = vec![];
        for m in &rest.done {
            match paper_id(&m.path) {
                Some(id) => waiting.entry((area(&m.path), id)).or_default().push(m),
                None => others.push(m),
            }
        }
        let mut updated = others.len();
        let mut finish = |c: &Cache, area: &str, id: Uuid| -> Result<()> {
            for m in waiting.get(&(area, id)).into_iter().flatten() {
                c.mark_synced(m)?;
                updated += 1;
            }
            Ok(())
        };
        for chunk in rest.notes.chunks(PAPERS_AT_ONCE) {
            self.check_stopped()?;
            let read: Vec<_> = chunk.iter().map(|id| self.repo.annotations(*id)).collect();
            let read = gather(read).await;
            self.cache().transaction(|c| {
                for (id, set) in chunk.iter().zip(read) {
                    match set {
                        Ok(set) if c.set_notes(*id, &note_text(&set))? => {
                            finish(c, layout::ANNOTATIONS, *id)?;
                        }
                        Ok(_) => {}
                        Err(e) => report.errors.push(e),
                    }
                }
                Ok(())
            })?;
            self.step(chunk.len());
        }
        for chunk in rest.states.chunks(PAPERS_AT_ONCE) {
            self.check_stopped()?;
            let read: Vec<_> = chunk
                .iter()
                .map(|id| self.repo.reading_state(*id))
                .collect();
            let read = gather(read).await;
            self.cache().transaction(|c| {
                for (id, state) in chunk.iter().zip(read) {
                    match state {
                        Ok(s) if c.set_last_read(*id, s.as_ref().map(|s| s.last_read_at))? => {
                            finish(c, layout::STATE, *id)?;
                        }
                        Ok(_) => {}
                        Err(e) => report.errors.push(e),
                    }
                }
                Ok(())
            })?;
            self.step(chunk.len());
        }
        // 本文は大きいので、まとめて持たずに一定数ずつ書き込む
        let known: HashMap<Uuid, &Paper> = rest.papers.iter().map(|p| (p.id, p)).collect();
        for chunk in rest.bodies.chunks(PARALLEL) {
            self.check_stopped()?;
            let read: Vec<_> = chunk
                .iter()
                .map(|id| self.body_text(*id, known.get(id).copied()))
                .collect();
            let read = gather(read).await;
            self.cache().transaction(|c| {
                for (id, text) in chunk.iter().zip(read) {
                    match text {
                        Ok(t) if c.set_body(*id, &t)? => finish(c, layout::TEXTS, *id)?,
                        Ok(_) => {}
                        Err(e) => report.errors.push(e),
                    }
                }
                Ok(())
            })?;
            self.step(chunk.len());
        }
        report.updated += updated;
        self.cache().transaction(|c| {
            for p in &rest.removed {
                c.forget_file(p)?;
            }
            for m in &others {
                c.mark_synced(m)?;
            }
            Ok(())
        })
    }

    /// 本文と補足のテキスト。`paper` は、もう読んであれば渡す。
    async fn body_text(&self, id: Uuid, paper: Option<&Paper>) -> Result<String> {
        let mut all = self.repo.text(&layout::text(id)).await?.unwrap_or_default();
        let read = match paper {
            Some(_) => None,
            None => self.repo.paper(id).await.ok(),
        };
        if let Some(paper) = paper.or(read.as_ref()) {
            for f in paper
                .active_files()
                .filter(|f| f.role == FileRole::Supporting)
            {
                if let Some(t) = self.repo.text(&layout::supporting_text(id, f.id)).await? {
                    all.push('\n');
                    all.push_str(&t);
                }
            }
        }
        Ok(all)
    }

    /// 自分で書いたファイルをキャッシュに反映する。
    async fn reflect(&self, changed: Vec<FileMeta>, removed: Vec<RelPath>) -> Result<()> {
        let mut report = SyncReport::default();
        let rest = self.apply_papers(changed, removed, &mut report).await?;
        self.apply_rest(rest, &mut report).await?;
        report.errors.into_iter().next().map_or(Ok(()), Err)
    }

    pub fn counts(&self) -> Result<Counts> {
        self.view().counts()
    }

    pub fn list(&self, query: &ListQuery) -> Result<Vec<PaperRow>> {
        self.view().list(query)
    }

    /// 最新のJSONを読み直してから変更する。他の端末の変更を上書きしにくくするため。
    pub async fn update_paper(&self, id: Uuid, f: impl FnOnce(&mut Paper)) -> Result<Paper> {
        let _editing = self.editing.lock().await;
        self.change_paper(id, f).await
    }

    /// `editing` の鍵を取ってから呼ぶ。
    async fn change_paper(&self, id: Uuid, f: impl FnOnce(&mut Paper)) -> Result<Paper> {
        let mut paper = self.repo.paper(id).await?;
        let before = paper.clone();
        f(&mut paper);
        if paper != before {
            self.save_paper(&mut paper).await?;
        }
        Ok(paper)
    }

    async fn save_paper(&self, paper: &mut Paper) -> Result<()> {
        // 他のアプリでPDFを開いていると、Windowsでは名前を変えられない。書誌情報の保存まで
        // 失敗させず、古い名前のまま保存する。次に保存するときか `rename_all_pdfs` で再び試す
        let _ = self.rename_pdfs(paper).await;
        self.write_paper(paper).await
    }

    async fn write_paper(&self, paper: &mut Paper) -> Result<()> {
        paper.updated_at = touch(paper.updated_at);
        let meta = self
            .repo
            .write_json(&layout::paper(paper.id), paper)
            .await?;
        self.reflect(vec![meta], vec![]).await
    }

    // ---- PDFの名前 ----

    /// 書誌情報に合う、他のPDFと重ならない名前を決める。`current` が条件を満たせばそのまま返す。
    async fn choose_name(
        &self,
        template: &str,
        paper: &Paper,
        role: FileRole,
        file_id: Uuid,
        current: Option<&RelPath>,
    ) -> Result<RelPath> {
        let stem = filename::stem(template, &paper.biblio, role)?;
        let plain = layout::pdf(&stem)?;
        let unique = layout::pdf(&filename::disambiguated(&stem, file_id))?;
        if let Some(c) = current.filter(|c| **c == plain || **c == unique) {
            return Ok(c.clone());
        }
        // 大文字と小文字だけが違う名前も、WindowsとmacOSでは同じファイルになる
        let same = |p: &str| p.to_lowercase() == plain.as_str().to_lowercase();
        let registered = self.cache().pdf_paths()?;
        let taken = registered.iter().any(|(id, _, path)| *id != file_id && same(path))
            // 同じ論文の、名前を決めたばかりでまだ保存していないPDF
            || paper.active_files().any(|f| f.id != file_id && same(&f.path))
            // 他の端末から届いたばかりで、まだ登録されていないPDF
            || (!current.is_some_and(|c| same(c.as_str()))
                && self.repo.storage().metadata(&plain).await?.is_some());
        Ok(if taken { unique } else { plain })
    }

    /// 論文のPDFの名前を書誌情報に合わせ、`paper` にも反映する。JSONはまだ書かない。
    async fn rename_pdfs(&self, paper: &mut Paper) -> Result<Vec<Rename>> {
        self.plan_renames(paper, false).await
    }

    async fn plan_renames(&self, paper: &mut Paper, dry_run: bool) -> Result<Vec<Rename>> {
        let mut plan = vec![];
        // 統合済みの論文は統合先とPDFを共有しているので、名前は統合先に合わせる
        if paper.merged_into.is_some() || paper.active_files().next().is_none() {
            return Ok(plan);
        }
        let template = self.repo.settings().await?.pdf_filename_template;
        for i in 0..paper.files.len() {
            let f = paper.files[i].clone();
            if f.deleted_at.is_some() {
                continue;
            }
            let Some(from) = self.locate_pdf(&f).await? else {
                continue;
            };
            let to = self
                .choose_name(&template, paper, f.role, f.id, Some(&from))
                .await?;
            if from != to && !dry_run {
                self.repo.storage().rename(&from, &to).await?;
            }
            // 場所は正しくてもJSONに古い名前が残っていることがあるので、比べるのは記録のほう
            if f.path != to.as_str() {
                paper.files[i].path = to.to_string();
                plan.push(Rename {
                    paper_id: paper.id,
                    file_id: f.id,
                    from,
                    to,
                });
            }
        }
        Ok(plan)
    }

    /// PDFの名前の書式を変える（プリセット名か書式）。既存のPDFには [`Self::rename_all_pdfs`] で適用する。
    pub async fn set_filename_template(&self, template: &str) -> Result<SharedSettings> {
        let _editing = self.editing.lock().await;
        let template = filename::resolve_template(template)?;
        let mut settings = self.repo.settings().await?;
        if settings.pdf_filename_template != template {
            settings.pdf_filename_template = template;
            settings.updated_at = touch(settings.updated_at);
            self.repo.write_json(&layout::settings(), &settings).await?;
        }
        Ok(settings)
    }

    /// 今の書式に合わないPDFの名前をすべて変える。`dry_run` なら予定だけを返す。
    /// 変えられなかったPDF（他のアプリで開いているなど）はエラーとして返し、残りを続ける。
    pub async fn rename_all_pdfs(&self, dry_run: bool) -> Result<(Vec<Rename>, Vec<Error>)> {
        self.ready().await?;
        let ids: BTreeSet<Uuid> = self
            .cache()
            .pdf_paths()?
            .into_iter()
            .map(|(_, paper, _)| paper)
            .collect();
        let (mut done, mut errors) = (vec![], vec![]);
        for id in ids {
            let result = async {
                let _editing = self.editing.lock().await;
                let mut paper = self.repo.paper(id).await?;
                let renamed = self.plan_renames(&mut paper, dry_run).await?;
                if !dry_run && !renamed.is_empty() {
                    self.write_paper(&mut paper).await?;
                }
                Ok(renamed)
            };
            match result.await {
                Ok(r) => done.extend(r),
                Err(e) => errors.push(e),
            }
        }
        Ok((done, errors))
    }

    /// PDFの今の場所を探す。見つからなければ `None`。
    ///
    /// PDFの名前とJSONは別々に同期されるので、片方だけが新しいことがある。利用者がフォルダを
    /// 直接開いて名前を変えることもある。その場合は、どの論文にも登録されていないPDFの中から、
    /// 内容が同じものを探す。
    pub async fn locate_pdf(&self, file: &PaperFile) -> Result<Option<RelPath>> {
        let storage = self.repo.storage();
        let recorded = RelPath::new(file.path.clone())?;
        if storage.metadata(&recorded).await?.is_some() {
            return Ok(Some(recorded));
        }
        // そろう前に探すと、ほかの論文のPDFを取り違える
        if !self.loaded.load(Ordering::Acquire) {
            return Ok(None);
        }
        let registered = self.cache().pdf_paths()?;
        for (_, _, path) in registered.iter().filter(|(id, _, _)| *id == file.id) {
            let path = RelPath::new(path.clone())?;
            if storage.metadata(&path).await?.is_some() {
                return Ok(Some(path));
            }
        }
        let known: BTreeSet<&str> = registered.iter().map(|(_, _, p)| p.as_str()).collect();
        for meta in storage.list_files(&layout::dir(layout::PDFS)).await? {
            if known.contains(meta.path.as_str()) {
                continue;
            }
            self.sync.ensure_local(&meta.path).await?;
            let data = storage.read(&meta.path).await?;
            if pdf_change(file, &data) != PdfChange::ContentChanged {
                return Ok(Some(meta.path));
            }
        }
        Ok(None)
    }

    // ---- 取り込み ----

    /// PDFを解析し、書誌情報の取得と重複の確認まで行う。まだ何も保存しない。
    pub async fn prepare_import(
        &self,
        data: Vec<u8>,
        file_name: &str,
        http: Option<&dyn HttpClient>,
    ) -> Result<ImportCandidate> {
        if !pdf::looks_like_pdf(&data) {
            return Err(Error::Pdf(
                t!("error.not_pdf", file = file_name).into_owned(),
            ));
        }
        let mut analysis = pdf::analyze_structure(&data);
        analysis.pages =
            pdf::extract_text(&data, analysis.protection, self.extractor.as_deref()).await;
        let doi = identifiers::detect_doi(&analysis.pages);
        let pmid = identifiers::detect_pmid(&analysis.pages);
        let id = doi
            .clone()
            .map(Identifier::Doi)
            .or_else(|| pmid.clone().map(Identifier::Pmid));

        let mut metadata_error = None;
        let mut biblio = Biblio::default();
        if let (Some(http), Some(id)) = (http, &id) {
            match metadata::fetch(http, id).await {
                Ok(b) => biblio = b,
                Err(e) => metadata_error = Some(e),
            }
        }
        biblio.fill_from(&Biblio {
            doi,
            pmid,
            ..Default::default()
        });
        if biblio.title.is_empty() {
            let name = file_name
                .strip_suffix(".pdf")
                .or_else(|| file_name.strip_suffix(".PDF"));
            biblio.title = name.unwrap_or(file_name).to_owned();
        }
        self.ready().await?;
        let duplicates = self
            .duplicates(
                &biblio,
                Some(&analysis.sha256),
                analysis.content_fingerprint.as_deref(),
            )
            .await?;
        Ok(ImportCandidate {
            data,
            file_name: file_name.into(),
            analysis,
            biblio,
            duplicates,
            metadata_error,
        })
    }

    async fn duplicates(
        &self,
        b: &Biblio,
        sha: Option<&str>,
        fp: Option<&str>,
    ) -> Result<Vec<Duplicate>> {
        let found = self.cache().find_duplicates(b, sha, fp)?;
        let mut out: Vec<Duplicate> = vec![];
        for (id, reason) in found {
            if let Some(d) = out.iter_mut().find(|d| d.paper_id == id) {
                d.reasons.push(reason);
                continue;
            }
            // 他の端末で完全に削除された直後など、キャッシュにだけ残っているものは除く
            match self.repo.paper(id).await {
                // 統合済みの論文は、統合先のほうが見つかる
                Ok(p) if p.merged_into.is_some() => {}
                Ok(p) => {
                    let has_main = p.active_files().any(|f| f.role == FileRole::Main);
                    out.push(Duplicate {
                        paper_id: id,
                        title: p.biblio.title,
                        in_trash: p.deleted_at.is_some(),
                        has_main,
                        reasons: vec![reason],
                    });
                }
                Err(Error::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    pub async fn commit_import(&self, c: ImportCandidate, action: ImportAction) -> Result<Paper> {
        let editing = self.editing.lock().await;
        let (mut paper, role) = match action {
            ImportAction::CreateNew => (Paper::new(c.biblio), FileRole::Main),
            ImportAction::AttachTo { paper_id, role } => (self.repo.paper(paper_id).await?, role),
            ImportAction::MergeInto { paper_id } => {
                let mut p = self.repo.paper(paper_id).await?;
                p.biblio.fill_from(&c.biblio);
                let role = files::next_role(&p);
                (p, role)
            }
        };
        let a = &c.analysis;
        let already = paper.active_files().any(|f| {
            f.original_sha256 == a.sha256
                || (a.content_fingerprint.is_some()
                    && f.content_fingerprint == a.content_fingerprint)
        });
        let mut written = vec![];
        let id = Uuid::now_v7();
        if !already {
            written.extend(
                self.store_pdf(&mut paper, role, id, c.file_name, &c.data, a)
                    .await?,
            );
        }
        self.save_paper(&mut paper).await?;
        self.reflect(written, vec![]).await?;
        drop(editing);
        if !already
            && !self
                .repo
                .annotations(paper.id)
                .await?
                .annotations
                .is_empty()
        {
            let guard = self.annotating.lock().await;
            let place = match role {
                FileRole::Main => Place::Added,
                FileRole::Supporting => Place::Sure,
            };
            // 読めないPDFでも、追加はできている
            let placed = self.reconcile(paper.id, id, &c.data, place).await;
            drop(guard);
            if placed.is_ok() {
                let _ = self.write_annotations(paper.id, id).await;
            }
        }
        Ok(paper)
    }

    /// PDFと抽出した本文を同期フォルダに書き、`paper` に加える。論文のJSONはまだ書かない。
    /// `editing` の鍵を取ってから呼ぶ。本文を書いたら、反映するファイルを返す。
    async fn store_pdf(
        &self,
        paper: &mut Paper,
        role: FileRole,
        id: Uuid,
        original_name: String,
        data: &[u8],
        a: &PdfAnalysis,
    ) -> Result<Option<FileMeta>> {
        let template = self.repo.settings().await?.pdf_filename_template;
        let path = self.choose_name(&template, paper, role, id, None).await?;
        // PDFを先に書く。JSONを先に書くと、途中で止まったときに存在しないPDFを指してしまう
        self.repo.storage().write_atomic(&path, data).await?;
        let mut written = None;
        if !a.pages.is_empty() {
            let text_path = match role {
                FileRole::Main => layout::text(paper.id),
                FileRole::Supporting => layout::supporting_text(paper.id, id),
            };
            let text = a.pages.join("\u{c}\n");
            let storage = self.repo.storage();
            written = Some(storage.write_atomic(&text_path, text.as_bytes()).await?);
        }
        paper.files.push(PaperFile {
            id,
            role,
            path: path.to_string(),
            original_name,
            original_sha256: a.sha256.clone(),
            content_fingerprint: a.content_fingerprint.clone(),
            page_count: a.page_count,
            protection: a.protection,
            added_at: now(),
            deleted_at: None,
            extra: Map::new(),
        });
        Ok(written)
    }

    /// テキストのないPDFから抽出し直す。抽出できた数を返す。
    ///
    /// 抽出の性能が上がったときや、テキストの同期に失敗したときのため。
    pub async fn extract_missing_texts(&self) -> Result<usize> {
        self.ready().await?;
        let mut count = 0;
        for (file_id, paper_id, _) in self.cache_pdf_paths()? {
            let paper = self.repo.paper(paper_id).await?;
            let Some(f) = paper.active_files().find(|f| f.id == file_id) else {
                continue;
            };
            let path = match f.role {
                FileRole::Main => layout::text(paper_id),
                FileRole::Supporting => layout::supporting_text(paper_id, file_id),
            };
            if f.protection == Protection::Locked
                || self.repo.storage().metadata(&path).await?.is_some()
            {
                continue;
            }
            let Ok((data, _)) = self.read_pdf(f).await else {
                continue;
            };
            let pages = pdf::extract_text(&data, f.protection, self.extractor.as_deref()).await;
            if pages.iter().any(|p| !p.trim().is_empty()) {
                let text = pages.join("\u{c}\n");
                let meta = self
                    .repo
                    .storage()
                    .write_atomic(&path, text.as_bytes())
                    .await?;
                self.reflect(vec![meta], vec![]).await?;
                count += 1;
            }
        }
        Ok(count)
    }

    fn cache_pdf_paths(&self) -> Result<Vec<(Uuid, Uuid, String)>> {
        self.cache().pdf_paths()
    }

    /// DOI / PMIDから、PDFのない論文を登録する。すでにあれば、その重複を返して登録しない。
    pub async fn add_by_identifier(
        &self,
        http: &dyn HttpClient,
        id: &Identifier,
    ) -> Result<std::result::Result<Paper, Vec<Duplicate>>> {
        let key = match id {
            Identifier::Doi(d) => Biblio {
                doi: Some(d.clone()),
                ..Default::default()
            },
            Identifier::Pmid(p) => Biblio {
                pmid: Some(p.clone()),
                ..Default::default()
            },
        };
        self.ready().await?;
        let found = self.duplicates(&key, None, None).await?;
        if !found.is_empty() {
            return Ok(Err(found));
        }
        let mut biblio = metadata::fetch(http, id).await?;
        biblio.fill_from(&key);
        let _editing = self.editing.lock().await;
        // PMIDで指定した論文が、DOIでは登録済みのことがある
        let found = self.duplicates(&biblio, None, None).await?;
        if !found.is_empty() {
            return Ok(Err(found));
        }
        let mut paper = Paper::new(biblio);
        self.save_paper(&mut paper).await?;
        Ok(Ok(paper))
    }

    /// 撤回されていないかを、しばらく調べていない論文について調べる。
    ///
    /// 1回に [`metadata::crossref::MAX_CHECKED`] 件まで。残りがあれば、1秒ほど空けてもう一度呼ぶ。
    pub async fn check_retractions(&self, http: &dyn HttpClient) -> Result<RetractionCheck> {
        const N: usize = metadata::crossref::MAX_CHECKED;
        self.ready().await?;
        let mut dois = self.cache().unchecked_dois(N + 1)?;
        let more = dois.len() > N;
        dois.truncate(N);
        let mut out = RetractionCheck { found: 0, more };
        if dois.is_empty() {
            return Ok(out);
        }
        for (doi, retraction) in metadata::crossref::retractions(http, &dois).await? {
            let papers = self.cache().papers_with_doi(&doi)?;
            for (id, known) in papers {
                if known == retraction.is_some() {
                    continue;
                }
                let changed = self
                    .update_paper(id, |p| p.biblio.retraction = retraction.clone())
                    .await;
                match changed {
                    Ok(_) => out.found += usize::from(retraction.is_some()),
                    // 他の端末で削除された
                    Err(Error::NotFound(_)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        self.cache().mark_checked(&dois)?;
        Ok(out)
    }

    /// PDFのない論文に、無料で公開されているPDFを探して追加する。
    pub async fn find_open_pdfs(&self, http: &dyn HttpClient, ids: &[Uuid]) -> Result<OpenPdfs> {
        let mut out = OpenPdfs::default();
        for id in ids {
            let paper = self.repo.paper(*id).await?;
            if paper.active_files().any(|f| f.role == FileRole::Main) {
                continue;
            }
            let Some(doi) = &paper.biblio.doi else {
                out.missing += 1;
                continue;
            };
            let found = match metadata::open_access::find(http, doi).await {
                Ok(f) => f,
                Err(e) => {
                    out.error = Some(e.to_string());
                    break;
                }
            };
            let mut added = None;
            for pdf in &found.pdfs {
                if self.attach_open_pdf(http, &paper, &pdf.url).await? {
                    added = Some(pdf.preprint);
                    break;
                }
            }
            let page = found.page.or(found.pdfs.into_iter().next().map(|p| p.url));
            match (added, page) {
                (Some(preprint), _) => {
                    out.added += 1;
                    out.preprints += usize::from(preprint);
                }
                (None, Some(url)) => out.links.push(OpenLink {
                    title: paper.biblio.title,
                    url,
                }),
                (None, None) => out.missing += 1,
            }
        }
        Ok(out)
    }

    /// 取得できないか、別の資料なら `false`。
    async fn attach_open_pdf(
        &self,
        http: &dyn HttpClient,
        paper: &Paper,
        url: &str,
    ) -> Result<bool> {
        let Ok(data) = http.get_file(url).await else {
            return Ok(false);
        };
        let name = url.split(['?', '#']).next().unwrap_or_default();
        let name = name.rsplit('/').next().unwrap_or_default();
        let Ok(c) = self.prepare_import(data, name, None).await else {
            return Ok(false);
        };
        if !metadata::open_access::matches_title(&paper.biblio.title, &c.analysis.pages) {
            return Ok(false);
        }
        let action = ImportAction::AttachTo {
            paper_id: paper.id,
            role: FileRole::Main,
        };
        self.commit_import(c, action).await?;
        Ok(true)
    }

    /// `except` の論文を除いた索引。
    fn known_papers(&self, except: &BTreeSet<Uuid>) -> Result<KnownPapers> {
        let mut known = KnownPapers::default();
        // ゴミ箱の論文より、使っている論文を優先して見つける
        for scope in [Scope::All, Scope::Trash] {
            let query = ListQuery {
                scope,
                ..Default::default()
            };
            let rows = self.cache().list(&query)?;
            for r in rows.into_iter().filter(|r| !except.contains(&r.id)) {
                let paper = KnownPaper {
                    id: r.id,
                    authors: r.authors,
                    year: r.year,
                    doi: r.doi,
                    pmid: r.pmid,
                };
                known.insert(&r.title, paper);
            }
        }
        Ok(known)
    }

    /// 文献ファイル（BibTeX / RIS / CSL-JSON）の論文を登録する。登録済みの論文は変えない。
    ///
    /// `folder` は文献ファイルのあるフォルダ。ファイルに書かれたPDFを探すのに使う。
    pub async fn import_references(
        &self,
        data: &[u8],
        folder: Option<&Path>,
    ) -> Result<ReferenceImport> {
        self.ready().await?;
        let _editing = self.editing.lock().await;
        /// まとめて反映する数。1件ずつより速く、途中で止まっても失うものが少ない。
        const CHUNK: usize = 64;
        let parsed = references::parse(data)?;
        let mut out = ReferenceImport {
            problems: parsed.problems,
            ..Default::default()
        };
        let mut known = self.known_papers(&BTreeSet::new())?;
        let mut written = vec![];
        let mut labels = None;
        for references::Item {
            biblio,
            groups,
            pdfs,
            memo,
        } in parsed.items
        {
            let (mut found, mut lost) = (vec![], vec![]);
            for link in &pdfs {
                match folder.map(|f| references::find_pdf(f, link)) {
                    Some(Some(path)) => found.push(path),
                    Some(None) => lost.extend(link.first().map(|s| references::local_path(s))),
                    None => {}
                }
            }
            let linked = |paper_id| {
                let list = found.iter().cloned();
                list.map(move |path| LinkedPdf { paper_id, path })
            };
            let missing = |paper_id, title: &str| {
                let title = title.to_owned();
                let list = lost.iter().cloned();
                list.map(move |path| MissingFile {
                    paper_id,
                    title: title.clone(),
                    path,
                })
            };
            if let Some(id) = known.find(&biblio) {
                match self.repo.paper(id).await {
                    Ok(p) => {
                        out.known += 1;
                        let mut fields = missing_fields(&p.biblio, &biblio);
                        if p.memo().is_empty() && !memo.is_empty() {
                            fields.push(t!("paper.memo").into_owned());
                        }
                        let mut pdfs = vec![];
                        if p.active_files().next().is_none() {
                            pdfs.extend(linked(id));
                            out.missing.extend(missing(id, &p.biblio.title));
                        }
                        if !pdfs.is_empty() {
                            fields.push("PDF".into());
                        }
                        if !fields.is_empty() && p.deleted_at.is_none() {
                            out.fillable.push(KnownReference {
                                paper_id: id,
                                title: p.biblio.title,
                                fields,
                                pdfs,
                                biblio,
                                memo,
                            });
                        }
                        continue;
                    }
                    // 他の端末で完全に削除された直後など、キャッシュにだけ残っている
                    Err(Error::NotFound(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            let mut paper = Paper::new(biblio);
            paper.set_memo(&memo);
            if !groups.is_empty() {
                let set = match &mut labels {
                    Some(set) => set,
                    None => labels.insert(self.repo.labels().await?),
                };
                let count = set.labels.len();
                for id in groups.iter().filter_map(|g| set.ensure_path(g)) {
                    if !paper.label_ids.contains(&id) {
                        paper.label_ids.push(id);
                    }
                }
                if set.labels.len() != count {
                    written.push(self.repo.write_json(&layout::labels(), set).await?);
                }
            }
            out.pdfs.extend(linked(paper.id));
            out.missing.extend(missing(paper.id, &paper.biblio.title));
            let b = &paper.biblio;
            let authors: Vec<String> = b.authors.iter().map(Author::display).collect();
            let entry = KnownPaper {
                id: paper.id,
                authors: authors.join(", "),
                year: b.issued.map(|d| d.year),
                doi: b.doi.clone(),
                pmid: b.pmid.clone(),
            };
            known.insert(&b.title, entry);
            let path = layout::paper(paper.id);
            written.push(self.repo.write_json(&path, &paper).await?);
            out.added += 1;
            if written.len() >= CHUNK {
                self.reflect(std::mem::take(&mut written), vec![]).await?;
            }
        }
        self.reflect(written, vec![]).await?;
        Ok(out)
    }

    /// 文献ファイルに書かれていたPDFを、論文に追加する。書誌情報は変えない。
    /// 本文のPDFがなければ本文、あれば補足資料にする。
    pub async fn attach_pdf(&self, pdf: &LinkedPdf) -> Result<()> {
        let name = pdf.path.file_name().unwrap_or_default().to_string_lossy();
        let data = std::fs::read(&pdf.path).map_err(|e| Error::Io {
            path: pdf.path.display().to_string(),
            message: e.to_string(),
        })?;
        let c = self.prepare_import(data, &name, None).await?;
        let paper_id = pdf.paper_id;
        let role = files::next_role(&self.repo.paper(paper_id).await?);
        self.commit_import(c, ImportAction::AttachTo { paper_id, role })
            .await
            .map(drop)
    }

    /// 登録済みの論文に、文献ファイルにあった書誌情報を書き足す。今ある内容は変えない。変えた数を返す。
    pub async fn fill_references(&self, list: Vec<KnownReference>) -> Result<usize> {
        let mut changed = BTreeSet::new();
        for k in list {
            self.update_paper(k.paper_id, |p| {
                p.biblio.fill_from(&k.biblio);
                if p.memo().is_empty() {
                    p.set_memo(&k.memo);
                }
            })
            .await?;
            changed.insert(k.paper_id);
        }
        Ok(changed.len())
    }

    // ---- 整理 ----

    pub async fn set_mark(&self, id: Uuid, mark: Uuid, on: bool) -> Result<Paper> {
        self.update_paper(id, |p| {
            if !on {
                p.mark_ids.retain(|m| *m != mark);
            } else if !p.mark_ids.contains(&mark) {
                p.mark_ids.push(mark);
            }
        })
        .await
    }

    /// マークの種類を変える（追加、名前・形・色の変更、削除）。
    pub async fn update_marks(&self, f: impl FnOnce(&mut MarkSet)) -> Result<MarkSet> {
        let _editing = self.editing.lock().await;
        let mut set = self.repo.marks().await?;
        let before = set.clone();
        f(&mut set);
        if set != before {
            let meta = self.repo.write_json(&layout::marks(), &set).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
        Ok(set)
    }

    pub async fn set_read_later(&self, id: Uuid, value: bool) -> Result<Paper> {
        self.update_paper(id, |p| p.is_read_later = value).await
    }

    /// 題名か抄録の訳文を保存する。訳している間に原文が変わっていたら、保存しない。
    ///
    /// 論文の `updated_at` は変えない。変えると、ほかの端末で書誌情報などを直していたときに、
    /// 訳文を足しただけのこちらが新しいとみなされて、その変更が失われる。
    pub async fn set_translated(
        &self,
        id: Uuid,
        field: Field,
        source: &str,
        text: &str,
        model: &str,
    ) -> Result<bool> {
        let _editing = self.editing.lock().await;
        let mut paper = self.repo.paper(id).await?;
        if field.source(&paper) != Some(source) {
            return Ok(false);
        }
        let new = Translated::new(source, text, model);
        let meta = match field {
            Field::Title => self.write_titles([(id, new)]).await?,
            Field::Abstract => {
                if paper
                    .abstract_ja
                    .as_ref()
                    .is_some_and(|t| !t.yields_to(&new))
                {
                    return Ok(false);
                }
                paper.abstract_ja = Some(new);
                self.repo.write_json(&layout::paper(id), &paper).await?
            }
        };
        self.reflect(vec![meta], vec![]).await?;
        Ok(true)
    }

    /// 題名の訳文をまとめて保存する。1件ずつ保存すると、ディスクと同期の負担が大きい。
    pub async fn set_translated_titles(&self, new: Vec<(Uuid, Translated)>) -> Result<()> {
        if new.is_empty() {
            return Ok(());
        }
        let _editing = self.editing.lock().await;
        let meta = self.write_titles(new).await?;
        self.reflect(vec![meta], vec![]).await
    }

    /// `editing` の鍵を取ってから呼ぶ。
    async fn write_titles(
        &self,
        new: impl IntoIterator<Item = (Uuid, Translated)>,
    ) -> Result<FileMeta> {
        let mut set = self.repo.titles().await?;
        set.schema_version = SCHEMA_VERSION;
        for (id, title) in new {
            if set.titles.get(&id).is_none_or(|t| t.yields_to(&title)) {
                set.titles.insert(id, title);
            }
        }
        self.repo.write_json(&layout::titles(), &set).await
    }

    /// Web版で題名を訳した論文。
    pub async fn draft_titles(&self) -> Result<BTreeSet<Uuid>> {
        let titles = self.repo.titles().await?.titles.into_iter();
        Ok(titles.filter(|(_, t)| t.is_draft()).map(|t| t.0).collect())
    }

    /// 論文の訳文のうち、Web版で訳したもの。
    pub async fn drafts(&self, id: Uuid) -> Result<Drafts> {
        let paper = self.repo.paper(id).await?;
        let body = Translation::load(&self.repo, id).await?;
        let has_main = paper.active_files().any(|f| f.role == FileRole::Main);
        Ok(Drafts {
            title: self.draft_titles().await?.contains(&id),
            abstract_text: paper.abstract_ja.is_some_and(|t| t.is_draft()),
            body: has_main && body.is_some_and(|t| t.is_draft()),
        })
    }

    /// 論文のデータ。題名の訳文も入れる。
    pub async fn paper(&self, id: Uuid) -> Result<Paper> {
        let mut paper = self.repo.paper(id).await?;
        let title = self.cache().translated_title(&paper)?;
        paper.title_ja = title.map(|t| Translated::new(&paper.biblio.title, &t, ""));
        Ok(paper)
    }

    /// `path` が、まだ取り込んでいないものか。フォルダの監視では、自分が書いたファイルの知らせも
    /// 届く。そのたびにすべてのファイルを調べ直さないために使う。
    pub async fn is_news(&self, path: &RelPath) -> bool {
        use crate::sync::conflict::{PathKind, classify};
        match classify(path) {
            PathKind::Other => false,
            PathKind::ConflictCopy { .. } => true,
            PathKind::Data => {
                let known = self.cache().revision(path).ok().flatten();
                match self.repo.storage().metadata(path).await {
                    Ok(now) => now.map(|m| m.revision) != known,
                    Err(_) => true,
                }
            }
        }
    }

    pub async fn set_memo(&self, id: Uuid, text: &str) -> Result<Paper> {
        self.update_paper(id, |p| p.set_memo(text)).await
    }

    /// `parent` の下にラベルを作る。同じ名前のラベルがあれば、それを返す。
    pub async fn create_label(&self, parent: Option<Uuid>, label_path: &str) -> Result<Uuid> {
        let _editing = self.editing.lock().await;
        let mut set = self.repo.labels().await?;
        let count = set.labels.len();
        // 他の端末で親が削除されていたら、一番上に作る
        let parent = parent.filter(|p| set.get(*p).is_some());
        let label = set
            .ensure_path_in(parent, label_path)
            .ok_or_else(|| Error::Invalid(t!("error.empty_label").into_owned()))?;
        if set.labels.len() != count {
            let meta = self.repo.write_json(&layout::labels(), &set).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
        Ok(label)
    }

    /// ラベルを、その下のラベルも含めて削除する。論文は残る。
    ///
    /// 論文の `label_ids` は書き換えない。なくなったラベルのIDは、どの画面でも無視する。
    pub async fn delete_label(&self, id: Uuid) -> Result<()> {
        let _editing = self.editing.lock().await;
        let mut set = self.repo.labels().await?;
        if set.get(id).is_some() {
            set.delete(id);
            let meta = self.repo.write_json(&layout::labels(), &set).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
        Ok(())
    }

    /// 同じ階層に同じ名前のラベルがあると、パスで区別できなくなる。
    fn check_label_name(set: &LabelSet, id: Uuid, parent: Option<Uuid>, name: &str) -> Result<()> {
        let same = |l: &&Label| l.id != id && l.name == name;
        match set.children(parent).into_iter().find(same) {
            Some(_) => Err(Error::Invalid(
                t!("error.label_exists", name = name).into_owned(),
            )),
            None => Ok(()),
        }
    }

    pub async fn rename_label(&self, id: Uuid, name: &str) -> Result<()> {
        let _editing = self.editing.lock().await;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(t!("error.empty_label").into_owned()));
        }
        if name.contains('/') {
            return Err(Error::Invalid(t!("error.label_slash").into_owned()));
        }
        let mut set = self.repo.labels().await?;
        let Some(parent) = set.get(id).filter(|l| l.name != name).map(|l| l.parent_id) else {
            return Ok(());
        };
        Self::check_label_name(&set, id, parent, name)?;
        for l in set.labels.iter_mut().filter(|l| l.id == id) {
            l.name = name.to_owned();
            l.updated_at = touch(l.updated_at);
        }
        let meta = self.repo.write_json(&layout::labels(), &set).await?;
        self.reflect(vec![meta], vec![]).await
    }

    /// ラベルを、その下のラベルごと移す。位置の決め方は [`LabelSet::move_to`]。
    pub async fn move_label(
        &self,
        id: Uuid,
        parent: Option<Uuid>,
        before: Option<Uuid>,
    ) -> Result<()> {
        let _editing = self.editing.lock().await;
        let mut set = self.repo.labels().await?;
        let Some(name) = set.get(id).map(|l| l.name.clone()) else {
            return Ok(());
        };
        Self::check_label_name(&set, id, parent, &name)?;
        if set.move_to(id, parent, before) {
            let meta = self.repo.write_json(&layout::labels(), &set).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
        Ok(())
    }

    /// `RNA/siRNA` のようなパスでラベルを付ける。ラベルがなければ作る。
    pub async fn add_label(&self, id: Uuid, label_path: &str) -> Result<Uuid> {
        let label = self.create_label(None, label_path).await?;
        self.update_paper(id, |p| {
            if !p.label_ids.contains(&label) {
                p.label_ids.push(label);
            }
        })
        .await?;
        Ok(label)
    }

    pub async fn remove_label(&self, id: Uuid, label: Uuid) -> Result<Paper> {
        self.update_paper(id, |p| p.label_ids.retain(|l| *l != label))
            .await
    }

    /// ラベルと、その下位のラベルを論文から外す。そのラベルの一覧に出なくなる。
    pub async fn leave_label(&self, id: Uuid, label: Uuid) -> Result<Paper> {
        let labels = self.repo.labels().await?;
        let mut all = labels.descendants(label);
        all.push(label);
        self.update_paper(id, |p| p.label_ids.retain(|l| !all.contains(l)))
            .await
    }

    pub async fn trash(&self, id: Uuid) -> Result<Paper> {
        self.update_paper(id, |p| p.deleted_at = p.deleted_at.or_else(|| Some(now())))
            .await
    }

    pub async fn restore(&self, id: Uuid) -> Result<Paper> {
        self.update_paper(id, |p| {
            p.deleted_at = None;
            p.merged_into = None;
        })
        .await
    }

    /// 補足のPDFを本文にし、今の本文を補足にする。取り違えて追加したときのため。
    pub async fn make_main(&self, id: Uuid, file: Uuid) -> Result<Paper> {
        self.ready().await?;
        // 注釈を書き込んでいる途中に名前を変えると、書き込みが前の名前のファイルを作ってしまう
        let _annotating = self.annotating.lock().await;
        let _editing = self.editing.lock().await;
        let mut paper = self.repo.paper(id).await?;
        let find = |p: &Paper, f: &dyn Fn(&PaperFile) -> bool| {
            p.files.iter().position(|x| x.deleted_at.is_none() && f(x))
        };
        let new = find(&paper, &|f| f.id == file && f.role == FileRole::Supporting);
        let Some(new) = new else {
            return Ok(paper);
        };
        let old = find(&paper, &|f| f.role == FileRole::Main);
        let old_id = old.map(|i| paper.files[i].id);
        let side = layout::supporting_text(id, file);
        let (body, extra) = (
            self.repo.text(&layout::text(id)).await?,
            self.repo.text(&side).await?,
        );
        paper.files[new].role = FileRole::Main;
        if let Some(old) = old {
            paper.files[old].role = FileRole::Supporting;
            // 名前を変えられなくても（他のアプリで開いているなど）、役割は入れ替える
            let _ = self.swap_paths(&mut paper, old, new).await;
            // 一覧で、本文を先に出す
            if old < new {
                paper.files.swap(old, new);
            }
        }
        self.save_paper(&mut paper).await?;

        let storage = self.repo.storage();
        let (mut written, mut gone) = (vec![], vec![side]);
        if let (Some(old), Some(text)) = (old_id, body) {
            let path = layout::supporting_text(id, old);
            written.push(storage.write_atomic(&path, text.as_bytes()).await?);
        }
        match extra {
            Some(text) => {
                let path = layout::text(id);
                written.push(storage.write_atomic(&path, text.as_bytes()).await?);
            }
            None => gone.push(layout::text(id)),
        }
        for path in &gone {
            storage.remove(path).await?;
        }
        let known = self.cache().known_files()?;
        gone.retain(|p| known.contains_key(p));
        self.reflect(written, gone).await?;
        Ok(paper)
    }

    /// 2つのPDFの名前を入れ替える。
    async fn swap_paths(&self, paper: &mut Paper, a: usize, b: usize) -> Result<()> {
        let from = self.locate_pdf(&paper.files[a]).await?;
        let to = self.locate_pdf(&paper.files[b]).await?;
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(());
        };
        let storage = self.repo.storage();
        let aside = layout::pdf(&Uuid::new_v4().to_string())?;
        storage.rename(&from, &aside).await?;
        if let Err(e) = storage.rename(&to, &from).await {
            storage.rename(&aside, &from).await?;
            return Err(e);
        }
        paper.files[b].path = from.to_string();
        paper.files[a].path = match storage.rename(&aside, &to).await {
            Ok(()) => to.to_string(),
            Err(_) => aside.to_string(),
        };
        Ok(())
    }

    /// 論文からPDFを1つ外し、OSのゴミ箱に入れる。論文と注釈の記録は残る。
    pub async fn trash_file(&self, id: Uuid, file: Uuid) -> Result<()> {
        self.ready().await?;
        // 注釈を書き込んでいる途中のPDFを捨てると、書き込みがファイルを作り直してしまう
        let _guard = self.annotating.lock().await;
        let _editing = self.editing.lock().await;
        let paper = self.repo.paper(id).await?;
        let Some(f) = paper.active_files().find(|f| f.id == file) else {
            return Ok(());
        };
        // 統合した論文どうしはPDFを共有している。他の論文が使っているPDFは残す
        let paths = self.cache().pdf_paths()?;
        let shared = paths.iter().any(|(f, p, _)| *f == file && *p != id);
        // 先に入れる。失敗したら、論文の記録も変えない
        if !shared && let Some(path) = self.locate_pdf(f).await? {
            self.repo.storage().trash(&path).await?;
        }
        let text = match f.role {
            FileRole::Main => layout::text(id),
            FileRole::Supporting => layout::supporting_text(id, file),
        };
        self.change_paper(id, |p| {
            if let Some(f) = p.files.iter_mut().find(|f| f.id == file) {
                f.deleted_at = Some(now());
            }
        })
        .await?;
        self.repo.storage().remove(&text).await?;
        let known = self.cache().known_files()?.contains_key(&text);
        self.reflect(vec![], known.then_some(text).into_iter().collect())
            .await
    }

    /// ゴミ箱の論文を完全に削除する。元に戻せない。
    pub async fn purge(&self, id: Uuid) -> Result<()> {
        self.ready().await?;
        let _annotating = self.annotating.lock().await;
        let _editing = self.editing.lock().await;
        let paper = self.repo.paper(id).await?;
        if paper.deleted_at.is_none() {
            return Err(Error::Invalid(t!("error.purge_not_trashed").into_owned()));
        }
        // 統合した論文どうしはPDFを共有している。他の論文が使っているPDFは消さない
        let shared: BTreeSet<Uuid> = self
            .cache()
            .pdf_paths()?
            .into_iter()
            .filter(|(_, p, _)| *p != id)
            .map(|(f, _, _)| f)
            .collect();
        let mut paths = vec![
            layout::annotations(id),
            layout::text(id),
            layout::translation(id),
            layout::translation_map(id),
        ];
        for f in &paper.files {
            paths.push(layout::supporting_text(id, f.id));
            // 削除済みのファイルの名前は、別のPDFが使っていることがある
            if f.deleted_at.is_none()
                && !shared.contains(&f.id)
                && let Some(path) = self.locate_pdf(f).await?
            {
                paths.push(path);
            }
        }
        for dir in self
            .repo
            .storage()
            .list_dirs(&layout::dir(layout::STATE))
            .await?
        {
            paths.push(dir.join(&format!("{id}.json"))?);
        }
        paths.extend(Self::attachment_paths(&paper));
        let mut titles = self.repo.titles().await?;
        if titles.titles.remove(&id).is_some() {
            let meta = self.repo.write_json(&layout::titles(), &titles).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
        // JSONは最後に消す。途中で失敗しても、もう一度実行できる
        paths.push(layout::paper(id));
        for p in &paths {
            self.repo.storage().remove(p).await?;
        }
        let known = self.cache().known_files()?;
        self.reflect(
            vec![],
            paths
                .into_iter()
                .filter(|p| known.contains_key(p))
                .collect(),
        )
        .await
    }

    // ---- 注釈 ----
    //
    // 編集はまずJSONに保存し（速い）、少し後でPDFに書き込む。PDFは大きいので、1文字ごとに
    // 書き込むと同期の負担が大きい。PDFに書く前に終了しても、次に開いたときに書き込める。

    /// 開いたPDFの注釈をJSONと突き合わせる。PDFには書き込まない。
    pub async fn open_annotations(
        &self,
        paper_id: Uuid,
        file: Uuid,
        data: &[u8],
    ) -> Result<(AnnotationSet, annotations::Reconciled)> {
        let _guard = self.annotating.lock().await;
        self.reconcile(paper_id, file, data, Place::Sure).await
    }

    async fn reconcile(
        &self,
        paper_id: Uuid,
        file: Uuid,
        data: &[u8],
        place: Place,
    ) -> Result<(AnnotationSet, annotations::Reconciled)> {
        let mut set = self.repo.annotations(paper_id).await?;
        let pdf = annotations::read(data)?;
        let placed = self.place_waiting(&mut set, file, data, place).await;
        let result = annotations::reconcile(&mut set, file, &pdf);
        if placed || result.json_changed {
            self.save_annotations(&set).await?;
        }
        Ok((set, result))
    }

    async fn save_annotations(&self, set: &AnnotationSet) -> Result<()> {
        let path = layout::annotations(set.paper_id);
        let meta = self.repo.write_json(&path, set).await?;
        self.reflect(vec![meta], vec![]).await
    }

    /// 注釈を変更してJSONに保存する。PDFには [`Self::write_annotations`] で書き込む。
    pub async fn edit_annotations(
        &self,
        paper_id: Uuid,
        f: impl FnOnce(&mut AnnotationSet),
    ) -> Result<AnnotationSet> {
        let _guard = self.annotating.lock().await;
        let mut set = self.repo.annotations(paper_id).await?;
        let before = set.clone();
        f(&mut set);
        if set != before {
            self.save_annotations(&set).await?;
        }
        Ok(set)
    }

    /// 書き込み待ちの注釈をPDFに書き込む。書き込んだら、新しいPDFの内容を返す。
    ///
    /// 書き込めない形式のPDFは [`Error::Pdf`]。その場合も、注釈はJSONに残っている。
    pub async fn write_annotations(
        &self,
        paper_id: Uuid,
        file: Uuid,
    ) -> Result<Option<(Vec<u8>, AnnotationSet)>> {
        let _guard = self.annotating.lock().await;
        let paper = self.repo.paper(paper_id).await?;
        let entry = paper
            .active_files()
            .find(|f| f.id == file)
            .ok_or_else(|| Error::NotFound(file.to_string()))?;
        // 他のアプリや端末が変えていることがあるので、必ず今のPDFを読み直す
        let (data, change) = self.read_pdf(entry).await?;
        if change == PdfChange::ContentChanged {
            return Err(Error::Pdf(t!("error.pdf_replaced").into_owned()));
        }
        let (set, result) = self.reconcile(paper_id, file, &data, Place::Sure).await?;
        if result.pending_since.is_none() {
            return Ok(None);
        }
        let Some(out) = annotations::write(&data, file, &set)? else {
            return Ok(None);
        };
        // 名前の変更と重なると、古い名前のPDFを作り直してしまう
        let _editing = self.editing.lock().await;
        let path = self
            .locate_pdf(entry)
            .await?
            .ok_or_else(|| Error::NotFound(entry.path.clone()))?;
        self.repo.storage().write_atomic(&path, &out).await?;
        Ok(Some((out, set)))
    }

    // ---- 引用 ----

    /// 使える書式。利用者が追加したものを先に出す。
    pub async fn styles(&self) -> Result<Vec<StyleInfo>> {
        let mut out = vec![];
        for f in self
            .repo
            .storage()
            .list_files(&layout::dir(layout::STYLES))
            .await?
        {
            let Some(id) = f.path.file_name().strip_suffix(".csl") else {
                continue;
            };
            let data = self.repo.storage().read(&f.path).await?;
            // 読めない書式は、ほかの書式まで使えなくしないように飛ばす
            if let Ok(h) = citation::inspect_style(&data) {
                out.push(StyleInfo {
                    id: id.to_owned(),
                    title: h.title,
                    custom: true,
                });
            }
        }
        out.sort_by_key(|s| s.title.to_lowercase());
        out.extend(citation::builtin_styles());
        Ok(out)
    }

    async fn style_file(&self, id: &str) -> Result<Vec<u8>> {
        match self.repo.storage().read(&layout::style(id)?).await {
            Err(Error::NotFound(_)) => citation::builtin_style(id)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| Error::NotFound(format!("{id}.csl"))),
            r => r,
        }
    }

    /// 書式の本体。別の書式を指しているだけなら、たどる。
    /// 書式の本体。
    pub async fn resolve_style(&self, id: &str) -> Result<Vec<u8>> {
        let mut id = id.to_owned();
        for _ in 0..4 {
            let data = self.style_file(&id).await?;
            match citation::inspect_style(&data)?.parent {
                Some(parent) => id = parent,
                None => return Ok(data),
            }
        }
        Err(Error::NotFound(format!("{id}.csl")))
    }

    /// `.csl` ファイルを追加する。別の書式を指しているだけのファイルなら、その書式も取得する。
    pub async fn add_style(&self, csl: &[u8], http: Option<&dyn HttpClient>) -> Result<StyleInfo> {
        let header = citation::inspect_style(csl)?;
        if let Some(parent) = &header.parent
            && matches!(self.style_file(parent).await, Err(Error::NotFound(_)))
        {
            let http = http.ok_or_else(|| Error::NotFound(format!("{parent}.csl")))?;
            let url = format!("https://www.zotero.org/styles/{parent}");
            let body = http.get(&url).await?;
            if citation::inspect_style(body.as_bytes())?.parent.is_some() {
                return Err(Error::NotFound(format!("{parent}.csl")));
            }
            let path = layout::style(parent)?;
            self.repo
                .storage()
                .write_atomic(&path, body.as_bytes())
                .await?;
        }
        let path = layout::style(&header.id)?;
        self.repo.storage().write_atomic(&path, csl).await?;
        Ok(StyleInfo {
            id: header.id,
            title: header.title,
            custom: true,
        })
    }

    pub async fn papers(&self, ids: &[Uuid]) -> Result<Vec<Paper>> {
        let mut out = vec![];
        for id in ids {
            out.push(self.repo.paper(*id).await?);
        }
        Ok(out)
    }

    /// 引用に使う、今の書誌情報。統合した論文は、統合先のものにする。ライブラリにない論文は含めない。
    pub async fn current_papers(&self, ids: &[Uuid]) -> Vec<(Uuid, Paper)> {
        let mut out = vec![];
        for id in ids {
            let mut found = self.repo.paper(*id).await.ok();
            // 別々の端末での統合が重なって循環しても止まるようにする
            for _ in 0..20 {
                let Some(next) = found.as_ref().and_then(|p| p.merged_into) else {
                    break;
                };
                match self.repo.paper(next).await {
                    Ok(p) => found = Some(p),
                    Err(_) => break,
                }
            }
            out.extend(found.map(|p| (*id, p)));
        }
        out
    }

    pub async fn cite(&self, papers: &[Paper], style: &str) -> Result<Formatted> {
        let csl = self.resolve_style(style).await?;
        citation::format(&papers.iter().collect::<Vec<_>>(), &csl)
    }

    // ---- 閲覧 ----

    pub async fn save_position(
        &self,
        paper_id: Uuid,
        file_id: Uuid,
        page: u32,
        y: f32,
        zoom: f32,
    ) -> Result<()> {
        let _editing = self.editing.lock().await;
        let path = layout::state(self.device_id, paper_id);
        let t = now();
        let mut state = self
            .repo
            .read_json_opt::<ReadingState>(&path)
            .await?
            .unwrap_or_else(|| ReadingState {
                schema_version: SCHEMA_VERSION,
                paper_id,
                last_read_at: t,
                positions: vec![],
                extra: Map::new(),
            });
        state.last_read_at = t;
        state.positions.retain(|p| p.file_id != file_id);
        state.positions.push(ReadingPosition {
            file_id,
            page,
            y,
            zoom,
            updated_at: t,
        });
        let meta = self.repo.write_json(&path, &state).await?;
        self.reflect(vec![meta], vec![]).await
    }

    /// PDFが変わると変わる値。変わったかどうかの比較にだけ使う。
    pub async fn pdf_revision(&self, file: &PaperFile) -> Result<Option<String>> {
        let Some(path) = self.locate_pdf(file).await? else {
            return Ok(None);
        };
        let meta = self.repo.storage().metadata(&path).await?;
        Ok(meta.map(|m| m.revision))
    }

    pub async fn read_pdf(&self, file: &PaperFile) -> Result<(Vec<u8>, PdfChange)> {
        let path = self
            .locate_pdf(file)
            .await?
            .ok_or_else(|| Error::NotFound(file.path.clone()))?;
        self.sync.ensure_local(&path).await?;
        let data = self.repo.storage().read(&path).await?;
        let change = pdf_change(file, &data);
        Ok((data, change))
    }
}

fn pdf_change(file: &PaperFile, data: &[u8]) -> PdfChange {
    if pdf::sha256_hex(data) == file.original_sha256 {
        PdfChange::Unmodified
    } else if file.content_fingerprint.is_some()
        && pdf::content_fingerprint(data) == file.content_fingerprint
    {
        PdfChange::AnnotationsOnly
    } else {
        PdfChange::ContentChanged
    }
}

fn area(path: &RelPath) -> &str {
    path.as_str().split_once('/').map_or("", |(a, _)| a)
}

fn paper_id(path: &RelPath) -> Option<Uuid> {
    Uuid::try_parse(path.file_name().get(..36)?).ok()
}

fn note_text(set: &AnnotationSet) -> String {
    let mut out = String::new();
    for a in set.annotations.iter().filter(|a| a.deleted_at.is_none()) {
        if let AnnotationKind::Highlight { text, .. } = &a.kind {
            out.push_str(text);
            out.push_str(" \n ");
        }
        out.push_str(&a.note);
        out.push_str(" \n ");
    }
    out
}
