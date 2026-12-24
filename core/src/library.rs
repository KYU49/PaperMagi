//! UI・CLI・MCPサーバーから呼ぶ操作の窓口。
//!
//! 変更は「同期フォルダに書く → キャッシュに反映する」の順で行う。途中で止まっても、
//! 次の [`Library::sync`] でキャッシュが追いつく。

use crate::{
    Error, Result, agents_md,
    cache::{Cache, DuplicateReason, ListQuery, PaperRow},
    identifiers::{self, Identifier},
    metadata::{self, HttpClient},
    model::*,
    pdf::{self, PdfAnalysis},
    repository::{Repository, layout},
    storage::{FileMeta, RelPath, StorageBackend},
    sync::{SyncCoordinator, conflict},
};
use serde_json::Map;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

pub struct Library {
    repo: Repository,
    sync: Arc<dyn SyncCoordinator>,
    cache: Mutex<Cache>,
    device_id: Uuid,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Duplicate {
    pub paper_id: Uuid,
    pub title: String,
    pub in_trash: bool,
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
    MergeInto {
        paper_id: Uuid,
    },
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

impl Library {
    pub async fn open(
        storage: Arc<dyn StorageBackend>,
        sync: Arc<dyn SyncCoordinator>,
        cache: Cache,
        device_id: Uuid,
    ) -> Result<(Self, SyncReport)> {
        let repo = Repository::new(storage);
        repo.open_library().await?;
        let lib = Self {
            repo,
            sync,
            cache: Mutex::new(cache),
            device_id,
        };
        lib.write_agents_md().await?;
        let report = lib.sync().await?;
        Ok((lib, report))
    }

    pub fn repository(&self) -> &Repository {
        &self.repo
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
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
        let known = self.cache().known_files()?;
        let mut changes = self.sync.detect_changes(&known).await?;
        let mut report = SyncReport::default();
        for c in &changes.conflicts {
            match conflict::resolve(&self.repo, c).await {
                Ok(()) => report.conflicts_resolved += 1,
                Err(e) => report.errors.push(e),
            }
        }
        if report.conflicts_resolved > 0 {
            changes = self.sync.detect_changes(&known).await?;
        }
        report.removed = changes.removed.len();
        self.apply(changes.changed, changes.removed, &mut report)
            .await?;
        Ok(report)
    }

    async fn apply(
        &self,
        changed: Vec<FileMeta>,
        removed: Vec<RelPath>,
        report: &mut SyncReport,
    ) -> Result<()> {
        let mut papers = vec![];
        let mut labels = None;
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
        for meta in changed {
            let path = &meta.path;
            let result = match (area(path), paper_id(path)) {
                (layout::PAPERS, Some(_)) => self
                    .repo
                    .read_json::<Paper>(path)
                    .await
                    .map(|p| papers.push(p)),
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
                _ => self.repo.labels().await.map(|l| labels = Some(l)),
            };
            match result {
                Ok(()) => done.push(meta),
                Err(e) => report.errors.push(e),
            }
        }

        // 書誌を先に登録しないと、本文などを結びつける先がない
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
            Ok(())
        })?;

        let mut retry: Vec<(&str, Uuid)> = vec![];
        for id in notes {
            match self.repo.annotations(id).await {
                Ok(set) => {
                    if !self.cache().set_notes(id, &note_text(&set))? {
                        retry.push((layout::ANNOTATIONS, id));
                    }
                }
                Err(e) => {
                    report.errors.push(e);
                    retry.push((layout::ANNOTATIONS, id));
                }
            }
        }
        // 本文は大きいので、まとめて持たずに一定数ずつ書き込む
        let bodies: Vec<Uuid> = bodies.into_iter().collect();
        for chunk in bodies.chunks(64) {
            let mut texts = vec![];
            for id in chunk {
                match self.body_text(*id).await {
                    Ok(t) => texts.push((*id, t)),
                    Err(e) => {
                        report.errors.push(e);
                        retry.push((layout::TEXTS, *id));
                    }
                }
            }
            let missing = self.cache().transaction(|c| {
                let mut missing = vec![];
                for (id, t) in &texts {
                    if !c.set_body(*id, t)? {
                        missing.push(*id);
                    }
                }
                Ok(missing)
            })?;
            retry.extend(missing.into_iter().map(|id| (layout::TEXTS, id)));
        }
        for id in states {
            match self.repo.reading_state(id).await {
                Ok(s) => {
                    if !self.cache().set_last_read(id, s.map(|s| s.last_read_at))? {
                        retry.push((layout::STATE, id));
                    }
                }
                Err(e) => {
                    report.errors.push(e);
                    retry.push((layout::STATE, id));
                }
            }
        }

        // 反映できなかったファイルは「取り込み済み」にしない。次の同期で再び対象になる
        done.retain(|m| paper_id(&m.path).is_none_or(|id| !retry.contains(&(area(&m.path), id))));
        report.updated += done.len();
        self.cache().transaction(|c| {
            for p in &removed {
                c.forget_file(p)?;
            }
            for m in &done {
                c.mark_synced(m)?;
            }
            Ok(())
        })
    }

    async fn body_text(&self, id: Uuid) -> Result<String> {
        let mut all = self.repo.text(&layout::text(id)).await?.unwrap_or_default();
        if let Ok(paper) = self.repo.paper(id).await {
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
        self.apply(changed, removed, &mut report).await?;
        report.errors.into_iter().next().map_or(Ok(()), Err)
    }

    pub fn list(&self, query: &ListQuery) -> Result<Vec<PaperRow>> {
        self.cache().list(query)
    }

    /// 最新のJSONを読み直してから変更する。他の端末の変更を上書きしにくくするため。
    pub async fn update_paper(&self, id: Uuid, f: impl FnOnce(&mut Paper)) -> Result<Paper> {
        let mut paper = self.repo.paper(id).await?;
        let before = paper.clone();
        f(&mut paper);
        if paper != before {
            self.save_paper(&mut paper).await?;
        }
        Ok(paper)
    }

    async fn save_paper(&self, paper: &mut Paper) -> Result<()> {
        paper.updated_at = touch(paper.updated_at);
        let meta = self
            .repo
            .write_json(&layout::paper(paper.id), paper)
            .await?;
        self.reflect(vec![meta], vec![]).await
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
            return Err(Error::Pdf(format!("{file_name} はPDFではありません")));
        }
        let analysis = pdf::analyze(&data);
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
                Ok(p) => out.push(Duplicate {
                    paper_id: id,
                    title: p.biblio.title,
                    in_trash: p.deleted_at.is_some(),
                    reasons: vec![reason],
                }),
                Err(Error::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    pub async fn commit_import(&self, c: ImportCandidate, action: ImportAction) -> Result<Paper> {
        let (mut paper, role) = match action {
            ImportAction::CreateNew => (Paper::new(c.biblio), FileRole::Main),
            ImportAction::AttachTo { paper_id, role } => (self.repo.paper(paper_id).await?, role),
            ImportAction::MergeInto { paper_id } => {
                let mut p = self.repo.paper(paper_id).await?;
                p.biblio.fill_from(&c.biblio);
                let has_main = p.active_files().any(|f| f.role == FileRole::Main);
                (
                    p,
                    if has_main {
                        FileRole::Supporting
                    } else {
                        FileRole::Main
                    },
                )
            }
        };
        let a = &c.analysis;
        let already = paper.active_files().any(|f| {
            f.original_sha256 == a.sha256
                || (a.content_fingerprint.is_some()
                    && f.content_fingerprint == a.content_fingerprint)
        });
        let mut written = vec![];
        if !already {
            let id = Uuid::now_v7();
            let path = layout::pdf(id);
            // PDFを先に書く。JSONを先に書くと、途中で止まったときに存在しないPDFを指してしまう
            self.repo.storage().write_atomic(&path, &c.data).await?;
            if !a.pages.is_empty() {
                let text_path = match role {
                    FileRole::Main => layout::text(paper.id),
                    FileRole::Supporting => layout::supporting_text(paper.id, id),
                };
                let text = a.pages.join("\u{c}\n");
                written.push(
                    self.repo
                        .storage()
                        .write_atomic(&text_path, text.as_bytes())
                        .await?,
                );
            }
            paper.files.push(PaperFile {
                id,
                role,
                path: path.to_string(),
                original_name: c.file_name,
                original_sha256: a.sha256.clone(),
                content_fingerprint: a.content_fingerprint.clone(),
                page_count: a.page_count,
                protection: a.protection,
                added_at: now(),
                deleted_at: None,
                extra: Map::new(),
            });
        }
        self.save_paper(&mut paper).await?;
        self.reflect(written, vec![]).await?;
        Ok(paper)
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
        let found = self.duplicates(&key, None, None).await?;
        if !found.is_empty() {
            return Ok(Err(found));
        }
        let mut biblio = metadata::fetch(http, id).await?;
        biblio.fill_from(&key);
        // PMIDで指定した論文が、DOIでは登録済みのことがある
        let found = self.duplicates(&biblio, None, None).await?;
        if !found.is_empty() {
            return Ok(Err(found));
        }
        let mut paper = Paper::new(biblio);
        self.save_paper(&mut paper).await?;
        Ok(Ok(paper))
    }

    /// `other` を `keep` に統合する。`other` はゴミ箱に移り、完全削除するまで元に戻せる。
    pub async fn merge_papers(&self, keep: Uuid, other: Uuid) -> Result<Paper> {
        if keep == other {
            return Err(Error::Invalid("同じ論文どうしは統合できません".into()));
        }
        let source = self.repo.paper(other).await?;
        let mut target = self.repo.paper(keep).await?;
        target.biblio.fill_from(&source.biblio);
        target.is_favorite |= source.is_favorite;
        target.is_read_later |= source.is_read_later;
        for l in &source.label_ids {
            if !target.label_ids.contains(l) {
                target.label_ids.push(*l);
            }
        }
        let mut has_main = target.active_files().any(|f| f.role == FileRole::Main);
        let mut written = vec![];
        for f in source.active_files() {
            if target.files.iter().any(|x| x.id == f.id) {
                continue;
            }
            let from = match f.role {
                FileRole::Main => layout::text(source.id),
                FileRole::Supporting => layout::supporting_text(source.id, f.id),
            };
            let mut f = f.clone();
            f.role = if has_main {
                FileRole::Supporting
            } else {
                f.role
            };
            has_main |= f.role == FileRole::Main;
            let to = match f.role {
                FileRole::Main => layout::text(target.id),
                FileRole::Supporting => layout::supporting_text(target.id, f.id),
            };
            if let Some(t) = self.repo.text(&from).await? {
                written.push(self.repo.storage().write_atomic(&to, t.as_bytes()).await?);
            }
            target.files.push(f);
        }
        let notes = self.repo.annotations(source.id).await?;
        if !notes.annotations.is_empty() {
            let merged =
                conflict::merge_annotations(self.repo.annotations(target.id).await?, notes);
            written.push(
                self.repo
                    .write_json(&layout::annotations(target.id), &merged)
                    .await?,
            );
        }
        self.save_paper(&mut target).await?;
        self.reflect(written, vec![]).await?;
        self.update_paper(other, |p| {
            p.merged_into = Some(keep);
            p.deleted_at = Some(now());
        })
        .await?;
        Ok(target)
    }

    // ---- 整理 ----

    pub async fn set_favorite(&self, id: Uuid, value: bool) -> Result<Paper> {
        self.update_paper(id, |p| p.is_favorite = value).await
    }

    pub async fn set_read_later(&self, id: Uuid, value: bool) -> Result<Paper> {
        self.update_paper(id, |p| p.is_read_later = value).await
    }

    /// `RNA/siRNA` のようなパスでラベルを付ける。ラベルがなければ作る。
    pub async fn add_label(&self, id: Uuid, label_path: &str) -> Result<Uuid> {
        let mut set = self.repo.labels().await?;
        let count = set.labels.len();
        let label = set
            .ensure_path(label_path)
            .ok_or_else(|| Error::Invalid("ラベル名が空です".into()))?;
        if set.labels.len() != count {
            let meta = self.repo.write_json(&layout::labels(), &set).await?;
            self.reflect(vec![meta], vec![]).await?;
        }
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

    /// ゴミ箱の論文を完全に削除する。元に戻せない。
    pub async fn purge(&self, id: Uuid) -> Result<()> {
        let paper = self.repo.paper(id).await?;
        if paper.deleted_at.is_none() {
            return Err(Error::Invalid(
                "ゴミ箱に入っていない論文は完全削除できません".into(),
            ));
        }
        // 統合したときは、PDFを統合先と共有している
        let mut shared = BTreeSet::new();
        if let Some(to) = paper.merged_into
            && let Some(p) = self.repo.read_json_opt::<Paper>(&layout::paper(to)).await?
        {
            shared.extend(p.files.iter().map(|f| f.id));
        }
        let mut paths = vec![
            layout::annotations(id),
            layout::text(id),
            layout::translation(id),
        ];
        for f in &paper.files {
            paths.push(layout::supporting_text(id, f.id));
            if !shared.contains(&f.id) {
                paths.push(RelPath::new(f.path.clone())?);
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

    // ---- 閲覧 ----

    pub async fn save_position(
        &self,
        paper_id: Uuid,
        file_id: Uuid,
        page: u32,
        y: f32,
        zoom: f32,
    ) -> Result<()> {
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

    pub async fn read_pdf(&self, file: &PaperFile) -> Result<(Vec<u8>, PdfChange)> {
        let path = RelPath::new(file.path.clone())?;
        self.sync.ensure_local(&path).await?;
        let data = self.repo.storage().read(&path).await?;
        let change = if pdf::sha256_hex(&data) == file.original_sha256 {
            PdfChange::Unmodified
        } else if file.content_fingerprint.is_some()
            && pdf::content_fingerprint(&data) == file.content_fingerprint
        {
            PdfChange::AnnotationsOnly
        } else {
            PdfChange::ContentChanged
        };
        Ok((data, change))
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
