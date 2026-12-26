//! Mendeley Desktopからの取り込み。考え方は `docs/decisions/0025-mendeley.md`。
//!
//! 論文を全部登録してから、PDFを1件分ずつ追加する。論文とPDFのIDはMendeleyのIDから決まるので、
//! 途中で止めても、もう一度取り込めば続きになる。

use super::*;
use crate::{
    mendeley::{Contents, File, Note},
    sync::KnownFiles,
};

/// 論文を登録した結果。
#[derive(Debug, Default)]
pub struct MendeleyImport {
    pub added: usize,
    /// すでに登録されていた数。
    pub known: usize,
    /// PDFがないため、PDFが追加されるまで待つことにした注釈の数。
    pub waiting: usize,
    /// 論文ごとのファイル。[`Library::attach_mendeley`] に渡す。
    pub files: Vec<MendeleyFiles>,
    pub missing: Vec<MissingFile>,
}

/// 1つの論文のPDFとその注釈、PDF以外のファイル。
#[derive(Clone, Debug)]
pub struct MendeleyFiles {
    pub paper_id: Uuid,
    /// Mendeleyでの文献のID。
    source: Uuid,
    pdfs: Vec<File>,
    others: Vec<File>,
}

/// PDFのID。文献とファイルから決まるので、取り込み直しても同じになる。
/// 1つのファイルが複数の文献に付いていることがあるので、文献のIDも混ぜる。
fn file_id(document: Uuid, hash: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{document}/{hash}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    // 利用者が決めた作り方の番号（版8）
    bytes[6] = bytes[6] & 0x0f | 0x80;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    Uuid::from_bytes(bytes)
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

fn annotation(n: &Note, file: Uuid) -> Annotation {
    Annotation {
        id: n.id.clone(),
        file_id: file,
        page: n.page,
        kind: n.kind.clone(),
        color: n.color.clone(),
        note: n.text.clone(),
        storage: AnnotationStorage::Pdf,
        waiting_for: None,
        created_at: n.created_at,
        updated_at: n.updated_at,
        deleted_at: None,
        extra: Map::new(),
    }
}

/// まだない注釈を加える。前に取り込んだものは、こちらでの変更や削除を残す。加えた数を返す。
fn add_notes(set: &mut AnnotationSet, notes: &[Note], file: Uuid) -> usize {
    let mut added = 0;
    for n in notes {
        match set.annotations.iter_mut().find(|a| a.id == n.id) {
            None => {
                set.annotations.push(annotation(n, file));
                added += 1;
            }
            // 前に取り込んだときは、PDFがなかった
            Some(a) if a.waiting_for.is_some() => {
                a.file_id = file;
                a.waiting_for = None;
                added += 1;
            }
            // 取り込んだ後に、Mendeleyでハイライトにコメントが付いた
            Some(a) if a.note.is_empty() && a.deleted_at.is_none() && !n.text.is_empty() => {
                a.note.clone_from(&n.text);
                a.updated_at = touch(a.updated_at.max(n.updated_at));
                added += 1;
            }
            Some(_) => {}
        }
    }
    added
}

/// 本文ではなく補足資料とみられるPDF。
fn is_supporting(a: &PdfAnalysis) -> bool {
    let first = a.pages.iter().find(|p| !p.trim().is_empty());
    let head: String = first
        .into_iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .take(300)
        .flat_map(char::to_lowercase)
        .collect();
    let words = [
        "supportinginformation",
        "supplementaryinformation",
        "supplementarymaterial",
        "supplementalinformation",
        "supplementalmaterial",
        "supplementarydata",
        "supplementaldata",
    ];
    words.iter().any(|w| head.contains(w))
}

impl Library {
    /// Mendeleyの論文、フォルダ、論文全体へのコメントを登録する。
    ///
    /// フォルダとタグはラベルに、お気に入りは「重要」のマークにする。`unread_later` なら、未読の論文を
    /// 「あとで読む」に入れる。前に取り込んだ論文は変えない。
    pub async fn import_mendeley(
        &self,
        contents: Contents,
        unread_later: bool,
    ) -> Result<MendeleyImport> {
        self.ready().await?;
        /// まとめて反映する数。
        const CHUNK: usize = 64;
        let _annotating = self.annotating.lock().await;
        let _editing = self.editing.lock().await;
        let stored: KnownFiles = self.cache().known_files()?;
        let imported = |id| stored.contains_key(&layout::paper(id));
        let sources: BTreeSet<Uuid> = contents.documents.iter().map(|d| d.id).collect();
        // Mendeleyの中で重複している論文は、そのまま別々に入れる。「重複」で確かめて統合できる
        let known = self.known_papers(&sources)?;
        let star = MarkSet::default()
            .marks
            .into_iter()
            .find(|m| m.builtin() == Some("important"));
        let star = star.map(|m| m.id);

        let mut written = vec![];
        let mut labels = self.repo.labels().await?;
        let count = labels.labels.len();
        // 2回目からは、消したラベルや名前を変えたラベルを作り直さないように、使うものだけを作る
        let first = !sources.iter().any(|id| imported(*id));
        let mut folders: HashMap<i64, Uuid> = HashMap::new();
        let needed: BTreeSet<i64> = {
            let new = contents.documents.iter().filter(|d| !imported(d.id));
            let mut ids: BTreeSet<i64> = new.flat_map(|d| d.folders.iter().copied()).collect();
            // 子から見て、親も要る
            for f in contents.folders.iter().rev() {
                if first || ids.contains(&f.id) {
                    ids.insert(f.id);
                    ids.extend(f.parent);
                }
            }
            ids
        };
        // `/` は、ラベルの階層の区切りに使っている
        let plain = |s: &str| s.replace('/', "／");
        for f in contents.folders.iter().filter(|f| needed.contains(&f.id)) {
            let parent = f.parent.and_then(|p| folders.get(&p).copied());
            if let Some(id) = labels.ensure_path_in(parent, &plain(&f.name)) {
                folders.insert(f.id, id);
            }
        }
        for tag in contents
            .documents
            .iter()
            .filter(|d| !imported(d.id))
            .flat_map(|d| &d.tags)
        {
            labels.ensure_path(&plain(tag));
        }
        if labels.labels.len() != count {
            written.push(self.repo.write_json(&layout::labels(), &labels).await?);
        }

        let mut out = MendeleyImport::default();
        for d in contents.documents {
            let title = d.biblio.title.clone();
            let paper_id = if imported(d.id) {
                match self.current_papers(&[d.id]).await.pop() {
                    // 統合した論文の注釈は、もう統合先にある
                    Some((_, p)) if p.id != d.id => {
                        out.known += 1;
                        continue;
                    }
                    // 削除した論文は戻さない
                    Some((_, p)) if p.deleted_at.is_none() => {
                        out.known += 1;
                        p.id
                    }
                    _ => continue,
                }
            } else {
                let ids = d.folders.iter().filter_map(|f| folders.get(f).copied());
                let tags = d.tags.iter().filter_map(|t| labels.ensure_path(&plain(t)));
                let label_ids: Vec<Uuid> = ids.chain(tags).collect();
                let mark = star.filter(|_| d.favourite);
                let memo = d.memo;
                let organize = |p: &mut Paper| {
                    for id in label_ids {
                        if !p.label_ids.contains(&id) {
                            p.label_ids.push(id);
                        }
                    }
                    p.mark_ids.extend(mark.filter(|m| !p.mark_ids.contains(m)));
                    p.is_read_later |= unread_later && d.unread;
                    if !p.memo().contains(&memo) {
                        let text = format!("{}\n\n{memo}", p.memo());
                        p.set_memo(&text);
                    }
                };
                let existing = match known.find(&d.biblio) {
                    Some(id) => self.current_papers(&[id]).await.pop().map(|(_, p)| p),
                    None => None,
                };
                match existing.filter(|p| p.deleted_at.is_none()) {
                    Some(mut p) => {
                        p.biblio.fill_from(&d.biblio);
                        p.added_at = p.added_at.min(d.added_at.unwrap_or(p.added_at));
                        organize(&mut p);
                        self.save_paper(&mut p).await?;
                        out.known += 1;
                        p.id
                    }
                    None => {
                        let mut p = Paper::new(d.biblio);
                        p.id = d.id;
                        p.added_at = d.added_at.unwrap_or(p.added_at);
                        organize(&mut p);
                        written.push(self.repo.write_json(&layout::paper(p.id), &p).await?);
                        out.added += 1;
                        p.id
                    }
                }
            };
            out.missing
                .extend(d.missing.into_iter().map(|path| MissingFile {
                    paper_id,
                    title: title.clone(),
                    path,
                }));
            if !d.waiting.is_empty() {
                let mut set = self.repo.annotations(paper_id).await?;
                let count = set.annotations.len();
                for w in &d.waiting {
                    let group = file_id(d.id, &w.hash);
                    for n in &w.notes {
                        if !set.annotations.iter().any(|a| a.id == n.id) {
                            set.annotations.push(Annotation {
                                waiting_for: Some(w.hash.clone()),
                                ..annotation(n, group)
                            });
                        }
                    }
                }
                let added = set.annotations.len() - count;
                if added > 0 {
                    let path = layout::annotations(paper_id);
                    written.push(self.repo.write_json(&path, &set).await?);
                    out.waiting += added;
                }
            }
            if !(d.files.is_empty() && d.attachments.is_empty() && d.waiting.is_empty()) {
                out.files.push(MendeleyFiles {
                    paper_id,
                    source: d.id,
                    pdfs: d.files,
                    others: d.attachments,
                });
            }
            if written.len() >= CHUNK {
                self.reflect(std::mem::take(&mut written), vec![]).await?;
            }
        }
        self.reflect(written, vec![]).await?;
        Ok(out)
    }

    /// 1つの論文のファイルを追加する。PDFには、ハイライトとコメントを付ける。付けた注釈の数と、
    /// 追加できなかったファイルの説明を返す。
    pub async fn attach_mendeley(&self, files: &MendeleyFiles) -> Result<(usize, Vec<String>)> {
        let mut problems = vec![];
        let mut added = 0;
        let paper = self.repo.paper(files.paper_id).await?;
        let mut new = vec![];
        for f in &files.pdfs {
            let id = file_id(files.source, &f.hash);
            match paper.files.iter().find(|x| x.id == id) {
                // 削除したPDFは戻さない
                Some(x) if x.deleted_at.is_some() => {}
                Some(_) => added += self.add_mendeley_notes(paper.id, id, &f.notes).await?,
                None => match self.read_mendeley_pdf(f).await {
                    Ok((data, analysis)) => new.push((id, f, data, analysis)),
                    Err(e) => problems.push(format!("{}: {e}", f.path.display())),
                },
            }
        }
        // 補足資料が先に登録されていても、論文を本文にする
        new.sort_by_key(|(_, _, _, a)| is_supporting(a));
        for (id, f, data, analysis) in new {
            added += self
                .add_mendeley_pdf(files.paper_id, id, f, &data, &analysis)
                .await?;
        }
        for f in &files.others {
            let id = file_id(files.source, &f.hash);
            // 削除したファイルは戻さない
            if !paper.attachments.iter().any(|a| a.id == id)
                && let Err(e) = self.add_mendeley_file(paper.id, id, f).await
            {
                problems.push(format!("{}: {e}", f.path.display()));
            }
        }
        added += self.settle(paper.id).await?;
        Ok((added, problems))
    }

    /// PDFを待っている注釈が、今あるPDFのものなら付ける。付けた数を返す。
    async fn settle(&self, paper: Uuid) -> Result<usize> {
        let count = |set: &AnnotationSet| {
            let waiting = set.annotations.iter().filter(|a| a.is_waiting());
            waiting.count()
        };
        let before = count(&self.repo.annotations(paper).await?);
        if before == 0 {
            return Ok(0);
        }
        for f in self.repo.paper(paper).await?.active_files() {
            // 書き込めなくても、JSONに残っていて、次に開いたときに書き込まれる
            let _ = self.write_annotations(paper, f.id).await;
        }
        Ok(before - count(&self.repo.annotations(paper).await?))
    }

    async fn add_mendeley_file(&self, paper: Uuid, id: Uuid, f: &File) -> Result<()> {
        let data = read_file(&f.path)?;
        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
        self.add_attachment(paper, id, &name, &data).await.map(drop)
    }

    async fn read_mendeley_pdf(&self, f: &File) -> Result<(Vec<u8>, PdfAnalysis)> {
        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
        let data = read_file(&f.path)?;
        if !pdf::looks_like_pdf(&data) {
            return Err(Error::Pdf(t!("error.not_pdf", file = name).into_owned()));
        }
        let mut analysis = pdf::analyze_structure(&data);
        analysis.pages =
            pdf::extract_text(&data, analysis.protection, self.extractor.as_deref()).await;
        Ok((data, analysis))
    }

    async fn add_mendeley_pdf(
        &self,
        paper_id: Uuid,
        id: Uuid,
        f: &File,
        data: &[u8],
        a: &PdfAnalysis,
    ) -> Result<usize> {
        let annotating = self.annotating.lock().await;
        let editing = self.editing.lock().await;
        let mut paper = self.repo.paper(paper_id).await?;
        let same = paper.files.iter().find(|x| {
            x.original_sha256 == a.sha256
                || (a.content_fingerprint.is_some()
                    && x.content_fingerprint == a.content_fingerprint)
        });
        // 削除したPDFは戻さない
        if same.is_some_and(|x| x.deleted_at.is_some()) {
            return Ok(0);
        }
        if let Some(same) = same.map(|x| x.id) {
            drop((annotating, editing));
            return self.add_mendeley_notes(paper_id, same, &f.notes).await;
        }
        let mut set = self.repo.annotations(paper_id).await?;
        let before = set.clone();
        // 先に、PDFにもともと入っている注釈を取り込む
        if let Ok(pdf) = annotations::read(data) {
            annotations::reconcile(&mut set, id, &pdf);
        }
        let added = add_notes(&mut set, &f.notes, id);
        // 書き込めない形式のPDFでは、注釈はJSONにだけ残る
        let marked = match annotations::write(data, id, &set) {
            Ok(Some(out)) => out,
            _ => data.to_vec(),
        };
        let role = files::next_role(&paper);
        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
        let mut written = vec![];
        let stored = self.store_pdf(&mut paper, role, id, name.into_owned(), &marked, a);
        written.extend(stored.await?);
        if set != before {
            let path = layout::annotations(paper_id);
            written.push(self.repo.write_json(&path, &set).await?);
        }
        if let Some((page, at)) = f.last_read {
            written.extend(self.set_last_read(paper_id, id, page, at).await?);
        }
        self.save_paper(&mut paper).await?;
        self.reflect(written, vec![]).await?;
        Ok(added)
    }

    /// 登録済みのPDFに、まだない注釈を加える。
    async fn add_mendeley_notes(&self, paper: Uuid, file: Uuid, notes: &[Note]) -> Result<usize> {
        let mut added = 0;
        self.edit_annotations(paper, |set| added = add_notes(set, notes, file))
            .await?;
        if added > 0 {
            // 書き込めなくても、JSONに残っていて、次に開いたときに書き込まれる
            let _ = self.write_annotations(paper, file).await;
        }
        Ok(added)
    }

    /// この端末で読んだ記録がなければ、Mendeleyで最後に読んだページと日時を入れる。
    async fn set_last_read(
        &self,
        paper_id: Uuid,
        file_id: Uuid,
        page: u32,
        at: Timestamp,
    ) -> Result<Option<FileMeta>> {
        let path = layout::state(self.device_id, paper_id);
        if self.repo.storage().metadata(&path).await?.is_some() {
            return Ok(None);
        }
        let state = ReadingState {
            schema_version: SCHEMA_VERSION,
            paper_id,
            last_read_at: at,
            positions: vec![ReadingPosition {
                file_id,
                page,
                y: 0.0,
                zoom: 1.0,
                updated_at: at,
            }],
            extra: Map::new(),
        };
        self.repo.write_json(&path, &state).await.map(Some)
    }
}
