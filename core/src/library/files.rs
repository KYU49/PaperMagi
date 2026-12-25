//! 論文に付くファイルのうち、PDF以外のものと、PDFを待っている注釈。
//!
//! 考え方は `docs/decisions/0026-attachments.md`。

use super::*;
use duplicates::same_spot;
use std::collections::BTreeMap;

fn same_pdf(a: &PaperFile, b: &PaperFile) -> bool {
    a.original_sha256 == b.original_sha256
        || (a.content_fingerprint.is_some() && a.content_fingerprint == b.content_fingerprint)
}

/// JSONに書かれた場所は、他のアプリが書き換えられるので確かめる。
fn attachment_path(a: &Attachment) -> Result<RelPath> {
    let path = RelPath::new(a.path.clone())?;
    if area(&path) == layout::ATTACHMENTS {
        Ok(path)
    } else {
        Err(Error::InvalidPath(a.path.clone()))
    }
}

/// PDFを待っている注釈を、どこまで付けるか。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// 同じPDFだと確かめられたものだけ。
    Sure,
    /// 本文のなかった論文に、PDFを追加したところ。違うと分かったもの以外を付ける。
    Added,
    /// 利用者が選んだ。ページがあれば付ける。
    Asked,
}

/// PDFが、注釈の付いていたPDFと同じものか。
#[derive(PartialEq)]
enum Match {
    Same,
    Different,
    /// 確かめる手がかり（文字の上のハイライト）がない。
    Unknown,
}

impl Library {
    // ---- PDFを待っている注釈 ----

    /// `file` のPDFを待っていた注釈を、`file` に付ける。変えたら `true`。
    ///
    /// 前に削除したPDFと同じものなら、そのときの注釈も戻す。
    pub(super) async fn place_waiting(
        &self,
        set: &mut AnnotationSet,
        file: Uuid,
        data: &[u8],
        place: Place,
    ) -> bool {
        if set.annotations.iter().all(|a| a.file_id == file) {
            return false;
        }
        let Ok(paper) = self.repo.paper(set.paper_id).await else {
            return false;
        };
        let Some(entry) = paper.active_files().find(|f| f.id == file) else {
            return false;
        };
        let removed: BTreeSet<Uuid> = paper
            .files
            .iter()
            .filter(|f| f.deleted_at.is_some() && same_pdf(f, entry))
            .map(|f| f.id)
            .collect();
        let mut groups: BTreeMap<Uuid, Vec<&Annotation>> = BTreeMap::new();
        for a in &set.annotations {
            if a.is_waiting() {
                groups.entry(a.file_id).or_default().push(a);
            }
        }
        let mut found = BTreeSet::new();
        let hash = (!groups.is_empty()).then(|| pdf::sha1_hex(data));
        for (id, notes) in groups {
            let same = place == Place::Asked
                || notes[0].waiting_for == hash
                || match self.compare(&notes, data).await {
                    Match::Same => true,
                    Match::Unknown => place == Place::Added,
                    Match::Different => false,
                };
            if same {
                found.insert(id);
            }
        }
        let pages = pdf::page_boxes(data).map_or(usize::MAX, |b| b.len());
        let here: Vec<_> = set
            .annotations
            .iter()
            .filter(|a| a.file_id == file && a.deleted_at.is_none())
            .map(|a| (a.page, a.kind.clone()))
            .collect();
        let mut changed = false;
        for a in &mut set.annotations {
            // PDFに書き込まれていたものが、もう別の注釈として登録されていることがある
            let known = || {
                here.iter()
                    .any(|(p, k)| *p == a.page && same_spot(k, &a.kind))
            };
            let fits = a.page as usize <= pages;
            if (found.contains(&a.file_id) && fits) || (removed.contains(&a.file_id) && !known()) {
                a.file_id = file;
                a.waiting_for = None;
                changed = true;
            }
        }
        changed
    }

    /// 注釈の位置から、同じPDFかを調べる。
    ///
    /// ダウンロードし直したPDFは、日付などが入って、中身が少し違うことが多い。ハイライトは文字に
    /// ぴったり合わせて引かれているので、その左端に文字の左端があるかで見分ける。
    async fn compare(&self, notes: &[&Annotation], data: &[u8]) -> Match {
        /// 確かめるページの数。
        const PAGES: usize = 4;
        /// これより文字が少ないページは、スキャンした画像とみなす。
        const LETTERS: usize = 200;
        /// これより高いものは、文字ではなく範囲を選んだハイライト。
        const LINE: f32 = 30.0;
        /// コメントは、ページの外に少しはみ出していることがある。
        const MARGIN: f32 = 50.0;
        let Some(boxes) = pdf::page_boxes(data) else {
            return Match::Unknown;
        };
        let mut lines: BTreeMap<u32, Vec<Rect>> = BTreeMap::new();
        for a in notes {
            let Some(page) = boxes.get(a.page.max(1) as usize - 1) else {
                return Match::Different;
            };
            let spots = match &a.kind {
                AnnotationKind::Highlight { quads, .. } => {
                    lines.entry(a.page.max(1)).or_default().extend(quads);
                    quads.clone()
                }
                AnnotationKind::Area { rect } => vec![*rect],
                AnnotationKind::Pin { x, y } => vec![Rect {
                    x0: *x,
                    y0: *y,
                    x1: *x,
                    y1: *y,
                }],
            };
            let [x0, y0, x1, y1] = [page[0], page[1], page[2], page[3]].map(|v| v as f32);
            let inside = |r: &Rect| {
                r.x0 > x0.min(x1) - MARGIN
                    && r.x1 < x0.max(x1) + MARGIN
                    && r.y0 > y0.min(y1) - MARGIN
                    && r.y1 < y0.max(y1) + MARGIN
            };
            if !spots.iter().all(inside) {
                return Match::Different;
            }
        }
        let pages: Vec<u32> = lines.keys().copied().take(PAGES).collect();
        let Some(extractor) = self.extractor.as_ref().filter(|_| !pages.is_empty()) else {
            return Match::Unknown;
        };
        let Some(letters) = extractor.letters(data, &pages).await else {
            return Match::Unknown;
        };
        let (mut fit, mut all) = (0, 0);
        for (page, letters) in pages.iter().zip(letters) {
            if letters.len() < LETTERS {
                continue;
            }
            let middle = |r: &Rect| (r.y0 + r.y1) / 2.0;
            for line in lines[page].iter().filter(|r| r.y1 - r.y0 < LINE) {
                let starts = |l: &Rect| {
                    (l.x0 - line.x0).abs() < 0.5 && (middle(l) - middle(line)).abs() < 2.5
                };
                fit += usize::from(letters.iter().any(starts));
                all += 1;
            }
        }
        match all {
            0 => Match::Unknown,
            _ if fit * 2 >= all => Match::Same,
            _ => Match::Different,
        }
    }

    /// PDFを待っている注釈を、今ある本文のPDFに付ける。ページがなくて残った数を返す。
    ///
    /// 版が違うなど、同じPDFだと確かめられなかったときに、利用者が選ぶ。
    pub async fn attach_waiting(&self, paper_id: Uuid) -> Result<usize> {
        let paper = self.repo.paper(paper_id).await?;
        let main = paper.active_files().find(|f| f.role == FileRole::Main);
        let main = main.ok_or_else(|| Error::Invalid(t!("reader.no_pdf").into_owned()))?;
        let (data, _) = self.read_pdf(main).await?;
        let guard = self.annotating.lock().await;
        let (set, _) = self
            .reconcile(paper_id, main.id, &data, Place::Asked)
            .await?;
        drop(guard);
        // 書き込めなくても、JSONに残っていて、次に開いたときに書き込まれる
        let _ = self.write_annotations(paper_id, main.id).await;
        let waiting = set.annotations.iter().filter(|a| a.is_waiting());
        Ok(waiting.count())
    }

    /// PDFを待っている注釈を削除する。
    pub async fn delete_waiting(&self, paper_id: Uuid, id: &str) -> Result<()> {
        self.edit_annotations(paper_id, |set| {
            let mut waiting = set.annotations.iter_mut().filter(|a| a.is_waiting());
            if let Some(a) = waiting.find(|a| a.id == id) {
                a.deleted_at = Some(now());
                a.updated_at = touch(a.updated_at);
            }
        })
        .await?;
        Ok(())
    }

    // ---- PDF以外のファイル ----

    /// 論文にファイルを追加する。PDFは本文か補足資料に、それ以外は添付ファイルになる。
    /// 同じファイルがすでにあれば、追加せずに `false` を返す。
    pub async fn add_file(&self, paper_id: Uuid, name: &str, data: Vec<u8>) -> Result<bool> {
        if !pdf::looks_like_pdf(&data) && !name.to_lowercase().ends_with(".pdf") {
            return self
                .add_attachment(paper_id, Uuid::now_v7(), name, &data)
                .await;
        }
        let c = self.prepare_import(data, name, None).await?;
        let paper = self.repo.paper(paper_id).await?;
        let role = next_role(&paper);
        let action = ImportAction::AttachTo { paper_id, role };
        let after = self.commit_import(c, action).await?;
        Ok(after.files.len() > paper.files.len())
    }

    pub(super) async fn add_attachment(
        &self,
        paper_id: Uuid,
        id: Uuid,
        name: &str,
        data: &[u8],
    ) -> Result<bool> {
        let _editing = self.editing.lock().await;
        let mut paper = self.repo.paper(paper_id).await?;
        let sha256 = pdf::sha256_hex(data);
        if paper
            .active_attachments()
            .any(|a| a.original_sha256 == sha256)
        {
            return Ok(false);
        }
        let plain = layout::attachment(paper_id, &filename::attachment(name, None))?;
        let same = |a: &Attachment| a.path.to_lowercase() == plain.as_str().to_lowercase();
        let storage = self.repo.storage();
        let taken =
            paper.active_attachments().any(same) || storage.metadata(&plain).await?.is_some();
        let path = if taken {
            layout::attachment(paper_id, &filename::attachment(name, Some(id)))?
        } else {
            plain
        };
        storage.write_atomic(&path, data).await?;
        paper.attachments.push(Attachment {
            id,
            path: path.to_string(),
            original_name: name.to_owned(),
            original_sha256: sha256,
            added_at: now(),
            deleted_at: None,
            extra: Map::new(),
        });
        self.save_paper(&mut paper).await?;
        Ok(true)
    }

    /// 端末に中身があることを確かめて、場所を返す。
    pub async fn locate_attachment(&self, a: &Attachment) -> Result<RelPath> {
        let path = attachment_path(a)?;
        if self.repo.storage().metadata(&path).await?.is_none() {
            return Err(Error::NotFound(a.path.clone()));
        }
        self.sync.ensure_local(&path).await?;
        Ok(path)
    }

    pub async fn read_attachment(&self, a: &Attachment) -> Result<Vec<u8>> {
        let path = self.locate_attachment(a).await?;
        self.repo.storage().read(&path).await
    }

    /// 添付ファイルを、OSのゴミ箱に入れる。
    pub async fn trash_attachment(&self, paper: Uuid, id: Uuid) -> Result<()> {
        let _editing = self.editing.lock().await;
        let found = self.repo.paper(paper).await?;
        let Some(a) = found.active_attachments().find(|a| a.id == id) else {
            return Ok(());
        };
        // 先に入れる。失敗したら、論文の記録も変えない
        self.repo.storage().trash(&attachment_path(a)?).await?;
        self.change_paper(paper, |p| {
            if let Some(a) = p.attachments.iter_mut().find(|a| a.id == id) {
                a.deleted_at = Some(now());
            }
        })
        .await?;
        Ok(())
    }

    /// `source` の添付ファイルを、`target` にも複製する。`target` のJSONはまだ書かない。
    ///
    /// 片方の論文を完全に削除しても、もう片方に残るように、ファイルを共有しない。
    pub(super) async fn copy_attachments(&self, source: &Paper, target: &mut Paper) -> Result<()> {
        for a in source.active_attachments() {
            let known = |t: &Attachment| t.original_sha256 == a.original_sha256;
            if target.active_attachments().any(known) {
                continue;
            }
            let data = self.read_attachment(a).await?;
            let id = Uuid::now_v7();
            let plain =
                layout::attachment(target.id, &filename::attachment(&a.original_name, None))?;
            let storage = self.repo.storage();
            let path = if storage.metadata(&plain).await?.is_some() {
                layout::attachment(target.id, &filename::attachment(&a.original_name, Some(id)))?
            } else {
                plain
            };
            storage.write_atomic(&path, &data).await?;
            target.attachments.push(Attachment {
                id,
                path: path.to_string(),
                ..a.clone()
            });
        }
        Ok(())
    }

    /// 完全に削除するときに消すファイル。
    pub(super) fn attachment_paths(paper: &Paper) -> Vec<RelPath> {
        let paths = paper.active_attachments().map(attachment_path);
        paths.filter_map(Result::ok).collect()
    }
}

/// 次に追加するPDFの役割。
pub(super) fn next_role(paper: &Paper) -> FileRole {
    if paper.active_files().any(|f| f.role == FileRole::Main) {
        FileRole::Supporting
    } else {
        FileRole::Main
    }
}
