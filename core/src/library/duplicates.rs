//! 重複した論文の統合（`docs/decisions/0024-merging-duplicates.md`）。

use super::*;
use crate::{cache::DuplicateGroup, translate::Translation};

/// 重複の画面に出す、論文1件の内容。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DuplicateDetail {
    pub id: Uuid,
    pub title: String,
    pub authors: String,
    /// 「雑誌名 年」
    pub source: String,
    pub doi: Option<String>,
    pub labels: Vec<String>,
    pub memo: String,
    /// ハイライト、囲み、ピンの数。
    pub notes: usize,
    pub pdfs: usize,
    pub added_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DuplicateChoices {
    pub papers: Vec<DuplicateDetail>,
    /// 残すのに向いている論文。
    pub keep: Uuid,
}

/// 統合した1組。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Merged {
    pub keep: Uuid,
    pub others: Vec<Uuid>,
}

/// 統合元のPDFと同じ、統合先のPDF。
struct SamePdf {
    from: Uuid,
    to: Uuid,
    /// 表紙が付いている分の、ページのずれ。
    shift: i64,
}

impl SamePdf {
    fn page(&self, page: u32) -> u32 {
        (i64::from(page) + self.shift).max(1) as u32
    }
}

impl Library {
    pub fn duplicate_groups(&self) -> Result<Vec<DuplicateGroup>> {
        self.view().duplicate_groups()
    }

    pub async fn duplicate_choices(&self, ids: &[Uuid]) -> Result<DuplicateChoices> {
        let labels = self.repo.labels().await?;
        let (mut papers, mut best) = (vec![], None);
        for id in ids {
            let p = self.repo.paper(*id).await?;
            let set = self.repo.annotations(*id).await?;
            let files: Vec<_> = p.active_files().collect();
            let live =
                |a: &&Annotation| a.deleted_at.is_none() && files.iter().any(|f| f.id == a.file_id);
            let notes = set.annotations.iter().filter(live).count();
            let b = &p.biblio;
            // 書誌情報とPDFは、選んだ論文のものが残る。どちらも揃っているものを選び、同じなら古いほう
            let filled = [
                b.container_title.is_some(),
                b.issued.is_some(),
                b.volume.is_some(),
                b.page.is_some(),
                b.pmid.is_some(),
                b.abstract_text.is_some(),
                !b.authors.is_empty(),
            ];
            let score = (
                files.iter().any(|f| f.role == FileRole::Main),
                b.doi.is_some(),
                filled.into_iter().filter(|x| *x).count(),
                notes,
                std::cmp::Reverse(p.added_at),
            );
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, *id));
            }
            let authors: Vec<_> = b.authors.iter().map(Author::display).collect();
            let year = b.issued.map(|d| d.year.to_string());
            let source: Vec<_> = b.container_title.clone().into_iter().chain(year).collect();
            papers.push(DuplicateDetail {
                id: *id,
                title: b.title.clone(),
                authors: authors.join(", "),
                source: source.join(" "),
                doi: b.doi.clone(),
                labels: p.label_ids.iter().filter_map(|l| labels.path(*l)).collect(),
                memo: p.memo().to_owned(),
                notes,
                pdfs: files.len(),
                added_at: p.added_at,
            });
        }
        let keep = best.map(|(_, id)| id);
        Ok(DuplicateChoices {
            papers,
            keep: keep.ok_or_else(|| Error::NotFound(String::new()))?,
        })
    }

    /// `papers` と `others` の論文どうしは重複ではない、と記録する。
    pub async fn mark_distinct(&self, papers: &[Uuid], others: &[Uuid]) -> Result<()> {
        let all: BTreeSet<Uuid> = papers.iter().chain(others).copied().collect();
        for id in all {
            let mut apart = vec![];
            if papers.contains(&id) {
                apart.extend(others);
            }
            if others.contains(&id) {
                apart.extend(papers);
            }
            // 両方に書く。片方を別の論文に統合しても、もう片方に残る
            self.update_paper(id, |p| {
                for o in apart {
                    if o != id && !p.distinct_from.contains(&o) {
                        p.distinct_from.push(o);
                    }
                }
            })
            .await?;
        }
        Ok(())
    }

    /// 確かめなくてよい重複を、まとめて統合する。統合した組を返す。
    ///
    /// 統合できない組があっても、残りを続ける。
    pub async fn merge_certain(&self) -> Result<(Vec<Merged>, Option<Error>)> {
        self.ready().await?;
        let (mut done, mut error) = (vec![], None);
        for g in self.duplicate_groups()?.iter().filter(|g| g.certain) {
            let merge = async {
                let keep = self.duplicate_choices(&g.ids).await?.keep;
                let others = g.ids.iter().filter(|id| **id != keep).copied().collect();
                let merged = Merged { keep, others };
                for other in &merged.others {
                    self.merge_papers(keep, *other).await?;
                }
                Ok(merged)
            };
            match merge.await {
                Ok(m) => done.push(m),
                Err(e) => error = error.or(Some(e)),
            }
        }
        Ok((done, error))
    }

    /// `other` を `keep` に統合する。`other` はゴミ箱に移り、完全削除するまで元に戻せる。
    ///
    /// 書誌情報は空いている項目だけを埋め、メモ、ラベル、マーク、注釈は両方のものを残す。同じPDFが
    /// 両方にあれば、`keep` のPDFに注釈を移して1つにする。
    pub async fn merge_papers(&self, keep: Uuid, other: Uuid) -> Result<Paper> {
        self.ready().await?;
        for file in self.merge_records(keep, other).await? {
            // 書き込めなくても（他のアプリで開いているなど）、次に開いたときに書き込む
            let _ = self.write_annotations(keep, file).await;
        }
        self.repo.paper(keep).await
    }

    /// PDFのほかを統合する。注釈を書き込むPDFを返す。
    async fn merge_records(&self, keep: Uuid, other: Uuid) -> Result<Vec<Uuid>> {
        let _annotating = self.annotating.lock().await;
        let _editing = self.editing.lock().await;
        if keep == other {
            return Err(Error::Invalid(t!("error.merge_same").into_owned()));
        }
        let source = self.repo.paper(other).await?;
        let mut target = self.repo.paper(keep).await?;
        if source.deleted_at.is_some() && source.merged_into == Some(keep) {
            return Ok(vec![]);
        }
        if target.deleted_at.is_some() {
            return Err(Error::Invalid(t!("error.merge_trashed").into_owned()));
        }
        merge_fields(&mut target, &source);

        let source_notes = self.repo.annotations(other).await?;
        let mut notes = self.repo.annotations(keep).await?;
        let mut same: Vec<SamePdf> = vec![];
        let mut written = vec![];
        for f in source.active_files() {
            if target.files.iter().any(|x| x.id == f.id) {
                continue;
            }
            if let Some(found) = self
                .move_notes(&source, f, &source_notes, &target, &mut notes)
                .await?
            {
                same.push(found);
                continue;
            }
            let mut moved = f.clone();
            if target.active_files().any(|f| f.role == FileRole::Main) {
                moved.role = FileRole::Supporting;
            }
            let from = self.repo.text(&text_path(source.id, f)).await?;
            if let Some(t) = from {
                let to = text_path(target.id, &moved);
                written.push(self.repo.storage().write_atomic(&to, t.as_bytes()).await?);
            }
            target.files.push(moved);
        }
        self.copy_attachments(&source, &mut target).await?;
        let before = self.repo.annotations(keep).await?;
        let rest = AnnotationSet {
            annotations: source_notes
                .annotations
                .iter()
                .filter(|a| !same.iter().any(|s| s.from == a.file_id))
                .cloned()
                .collect(),
            ..source_notes
        };
        notes = conflict::merge_annotations(notes, rest);
        if notes.annotations != before.annotations {
            let path = layout::annotations(keep);
            written.push(self.repo.write_json(&path, &notes).await?);
        }
        self.merge_translation(&source, &target, &same).await?;
        written.extend(self.merge_reading(&source, &target, &same).await?);
        self.save_paper(&mut target).await?;
        self.reflect(written, vec![]).await?;
        self.change_paper(other, |p| {
            p.merged_into = Some(keep);
            p.deleted_at = Some(now());
        })
        .await?;
        Ok(same.into_iter().map(|s| s.to).collect())
    }

    /// `f` と同じPDFが `target` にあれば、注釈をそちらに移す。なければ `None`。
    ///
    /// 少しでも失うものがあれば、同じPDFとはみなさない。そのときは、PDFを2つとも残す。
    async fn move_notes(
        &self,
        source: &Paper,
        f: &PaperFile,
        source_notes: &AnnotationSet,
        target: &Paper,
        notes: &mut AnnotationSet,
    ) -> Result<Option<SamePdf>> {
        for t in target.active_files() {
            let same = f.original_sha256 == t.original_sha256
                || (f.content_fingerprint.is_some()
                    && f.content_fingerprint == t.content_fingerprint);
            let shift = if same {
                Some(0)
            } else if f.role == t.role {
                let a = self.repo.text(&text_path(source.id, f)).await?;
                let b = self.repo.text(&text_path(target.id, t)).await?;
                a.zip(b).and_then(|(a, b)| page_shift(&a, &b))
            } else {
                None
            };
            let Some(shift) = shift else { continue };
            // まだ届いていないPDFもある。中を確かめられなければ、2つとも残す
            let (Ok((a, change_a)), Ok((b, change_b))) =
                (self.read_pdf(f).await, self.read_pdf(t).await)
            else {
                continue;
            };
            if [change_a, change_b].contains(&PdfChange::ContentChanged)
                || (!same && !same_boxes(&a, &b, shift))
            {
                continue;
            }
            let (mut from, mut to) = (source_notes.clone(), notes.clone());
            if f.protection != Protection::Locked {
                // 他のアプリで付けて、まだ開いていない注釈も移す
                let read =
                    |data: &[u8]| Ok((annotations::read(data)?, annotations::unlisted(data)?));
                let (Ok((pdf_a, other_a)), Ok((pdf_b, other_b))): (Result<_>, Result<_>) =
                    (read(&a), read(&b))
                else {
                    continue;
                };
                if !other_a.is_subset(&other_b) {
                    continue;
                }
                annotations::reconcile(&mut from, f.id, &pdf_a);
                annotations::reconcile(&mut to, t.id, &pdf_b);
            }
            let found = SamePdf {
                from: f.id,
                to: t.id,
                shift,
            };
            let last = t.page_count.or(f.page_count).unwrap_or(u32::MAX);
            let live = |a: &&Annotation| a.file_id == f.id && a.deleted_at.is_none();
            let mut moving = from.annotations.iter().filter(live);
            if moving.any(|a| !(1..=i64::from(last)).contains(&(i64::from(a.page) + shift))) {
                continue;
            }
            transfer(&from, &mut to, &found);
            *notes = to;
            return Ok(Some(found));
        }
        Ok(None)
    }

    /// 訳文がなければ、統合元のものを使う。
    async fn merge_translation(
        &self,
        source: &Paper,
        target: &Paper,
        same: &[SamePdf],
    ) -> Result<()> {
        // 読めない訳文のために、統合全体を止めない
        if !matches!(Translation::load(&self.repo, target.id).await, Ok(None)) {
            return Ok(());
        }
        let Ok(Some(mut t)) = Translation::load(&self.repo, source.id).await else {
            return Ok(());
        };
        match same.iter().find(|s| s.from == t.file_id) {
            Some(s) if s.shift == 0 => t.file_id = s.to,
            Some(_) => return Ok(()),
            None if target.active_files().any(|f| f.id == t.file_id) => {}
            None => return Ok(()),
        }
        t.paper_id = target.id;
        t.save(&self.repo).await
    }

    /// 最後に読んだ日時と位置を引き継ぐ。この端末の記録にだけ書く。
    async fn merge_reading(
        &self,
        source: &Paper,
        target: &Paper,
        same: &[SamePdf],
    ) -> Result<Option<FileMeta>> {
        let Some(from) = self.repo.reading_state(source.id).await? else {
            return Ok(None);
        };
        let known = self.repo.reading_state(target.id).await?;
        let path = layout::state(self.device_id, target.id);
        let mut ours = self
            .repo
            .read_json_opt::<ReadingState>(&path)
            .await?
            .unwrap_or_else(|| ReadingState {
                paper_id: target.id,
                positions: vec![],
                ..from.clone()
            });
        ours.last_read_at = ours.last_read_at.max(from.last_read_at);
        for mut p in from.positions {
            if let Some(s) = same.iter().find(|s| s.from == p.file_id) {
                p.page = s.page(p.page);
                p.file_id = s.to;
            }
            let newer =
                |x: &ReadingPosition| x.file_id == p.file_id && x.updated_at >= p.updated_at;
            if known.iter().flat_map(|k| &k.positions).any(newer) {
                continue;
            }
            ours.positions.retain(|x| x.file_id != p.file_id);
            ours.positions.push(p);
        }
        Ok(Some(self.repo.write_json(&path, &ours).await?))
    }
}

fn text_path(paper: Uuid, f: &PaperFile) -> RelPath {
    match f.role {
        FileRole::Main => layout::text(paper),
        FileRole::Supporting => layout::supporting_text(paper, f.id),
    }
}

fn merge_fields(target: &mut Paper, source: &Paper) {
    fn add<T: Clone + PartialEq>(to: &mut Vec<T>, from: &[T]) {
        for x in from {
            if !to.contains(x) {
                to.push(x.clone());
            }
        }
    }
    target.biblio.fill_from(&source.biblio);
    add(&mut target.biblio.keywords, &source.biblio.keywords);
    add(&mut target.label_ids, &source.label_ids);
    add(&mut target.mark_ids, &source.mark_ids);
    add(&mut target.distinct_from, &source.distinct_from);
    let ids = [target.id, source.id];
    target.distinct_from.retain(|id| !ids.contains(id));
    target.is_read_later |= source.is_read_later;
    target.added_at = target.added_at.min(source.added_at);
    let memo = join_notes(target.memo(), source.memo());
    target.set_memo(&memo);
    for (k, v) in &source.extra {
        target.extra.entry(k.clone()).or_insert_with(|| v.clone());
    }
}

/// 2つのメモを1つにする。片方がもう片方を含んでいれば、長いほうだけにする。
fn join_notes(a: &str, b: &str) -> String {
    let (a, b) = (a.trim(), b.trim());
    if a.contains(b) {
        a.to_owned()
    } else if b.contains(a) {
        b.to_owned()
    } else {
        format!("{a}\n\n{b}")
    }
}

/// 注釈を、同じPDFに移す。同じ場所に同じ種類のものがあれば、1つにしてメモをつなげる。
fn transfer(from: &AnnotationSet, to: &mut AnnotationSet, pdf: &SamePdf) {
    let live = |a: &&Annotation| a.file_id == pdf.from && a.deleted_at.is_none();
    let here = to.annotations.len();
    for a in from.annotations.iter().filter(live) {
        let page = pdf.page(a.page);
        // 移してきたものどうしは、もともと別の注釈なので比べない
        let same = to.annotations[..here].iter_mut().find(|t| {
            t.file_id == pdf.to
                && t.deleted_at.is_none()
                && t.page == page
                && same_spot(&t.kind, &a.kind)
        });
        let Some(t) = same else {
            to.annotations.push(Annotation {
                // PDFを複製したものだと、同じ名前の注釈が、消した記録と一緒に残っていることがある
                id: Uuid::now_v7().to_string(),
                file_id: pdf.to,
                page,
                ..a.clone()
            });
            continue;
        };
        let note = join_notes(&t.note, &a.note);
        if note != t.note {
            t.note = note;
            // PDFの日時は秒までしかない。同じ秒だと、書き込む前のPDFの内容に戻されてしまう
            t.updated_at = touch(t.updated_at + chrono::Duration::seconds(1));
        }
    }
}

/// ほとんど同じ場所か。アプリによって、ハイライトの大きさが少し違う。
pub(super) fn same_spot(a: &AnnotationKind, b: &AnnotationKind) -> bool {
    fn area(r: &[Rect]) -> f32 {
        r.iter().map(|r| (r.x1 - r.x0) * (r.y1 - r.y0)).sum()
    }
    fn shared(a: &[Rect], b: &[Rect]) -> f32 {
        let pairs = a.iter().flat_map(|a| b.iter().map(move |b| (a, b)));
        let part = |(a, b): (&Rect, &Rect)| {
            let w = a.x1.min(b.x1) - a.x0.max(b.x0);
            let h = a.y1.min(b.y1) - a.y0.max(b.y0);
            w.max(0.0) * h.max(0.0)
        };
        pairs.map(part).sum()
    }
    let close = |a: &[Rect], b: &[Rect]| {
        let both = shared(a, b);
        both > 0.0 && both >= 0.8 * area(a).max(area(b))
    };
    match (a, b) {
        (
            AnnotationKind::Highlight { quads: a, .. },
            AnnotationKind::Highlight { quads: b, .. },
        ) => close(a, b),
        (AnnotationKind::Area { rect: a }, AnnotationKind::Area { rect: b }) => close(&[*a], &[*b]),
        (AnnotationKind::Pin { x, y }, AnnotationKind::Pin { x: x2, y: y2 }) => {
            (x - x2).abs() < 3.0 && (y - y2).abs() < 3.0
        }
        _ => false,
    }
}

/// 本文から、同じPDFかを調べる。同じなら、`a` のページ番号に足すと `b` のページ番号になる数。
///
/// ダウンロードした日や所属を全ページに書き込むサイトがあるので、同じ論文でもPDFの中身は少しずつ
/// 違う。初めに表紙が1枚付くこともある。違いがそれだけのときに、同じPDFとみなす。1行でも直した
/// 改訂版は、別のPDFとして残す。
fn page_shift(a: &str, b: &str) -> Option<i64> {
    type Page = Vec<String>;
    fn pages(text: &str) -> Vec<Page> {
        let line = |l: &str| l.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let page = |p: &str| p.lines().map(line).filter(|l| !l.is_empty()).collect();
        text.split('\u{c}').map(page).collect()
    }
    /// 日付やページ番号の違いを無視する。
    fn stamp(line: &str) -> String {
        line.replace(|c: char| c.is_numeric(), "0")
    }
    /// 半分を超えるページにある行。
    fn stamps(pages: &[Page]) -> BTreeSet<String> {
        let mut count: HashMap<String, usize> = HashMap::new();
        for p in pages {
            for l in p.iter().map(|l| stamp(l)).collect::<BTreeSet<_>>() {
                *count.entry(l).or_default() += 1;
            }
        }
        let often = |(_, n): &(String, usize)| *n > 1 && n * 2 > pages.len();
        count.into_iter().filter(often).map(|(l, _)| l).collect()
    }
    let (a, b) = (pages(a), pages(b));
    let (stamps_a, stamps_b) = (stamps(&a), stamps(&b));
    let body = |p: &Page, stamps: &BTreeSet<String>| -> Page {
        let own = p.iter().filter(|l| !stamps.contains(&stamp(l)));
        own.cloned().collect()
    };
    let (long, short) = (a.len().max(b.len()), a.len().min(b.len()));
    let shift = b.len() as i64 - a.len() as i64;
    if long - short > 1 || (shift != 0 && short < 2) {
        return None;
    }
    let from = |pages: &[Page], n: usize| pages.len() - n;
    let pairs = a[from(&a, short)..].iter().zip(&b[from(&b, short)..]);
    let mut read = 0;
    for (a, b) in pairs {
        let (a, b) = (body(a, &stamps_a), body(b, &stamps_b));
        if a != b {
            return None;
        }
        // 図だけのページは、ほかのページが合っていればよい
        read += usize::from(a.iter().map(String::len).sum::<usize>() >= 200);
    }
    (read * 2 > short).then_some(shift)
}

/// 重なるページの大きさと向きが、全て同じか。
fn same_boxes(a: &[u8], b: &[u8], shift: i64) -> bool {
    let (Some(a), Some(b)) = (pdf::page_boxes(a), pdf::page_boxes(b)) else {
        return false;
    };
    let other = |i: usize| b.get(usize::try_from(i as i64 + shift).ok()?);
    let mut pairs = a
        .iter()
        .enumerate()
        .filter_map(|(i, a)| Some((a, other(i)?)));
    pairs.all(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(n: usize) -> String {
        let name = ["zero", "one", "two", "three", "four"][n];
        let line = |c| format!("{name} {c}: the quick brown fox jumps over it.\n");
        ('a'..'t').map(line).collect()
    }

    #[test]
    fn notes_are_joined_without_repeating() {
        assert_eq!(join_notes("a", ""), "a");
        assert_eq!(join_notes("", "b"), "b");
        assert_eq!(join_notes("long a", "a"), "long a");
        assert_eq!(join_notes("a", "long a"), "long a");
        assert_eq!(join_notes("a", "b"), "a\n\nb");
    }

    #[test]
    fn stamped_copies_are_the_same_pdf() {
        let plain = [page(1), page(2), page(3)].join("\u{c}\n");
        let stamp = "Downloaded by Univ on 2026-01-02\n";
        let stamped = [1, 2, 3].map(|n| page(n) + stamp).join("\u{c}\n");
        assert_eq!(page_shift(&plain, &stamped), Some(0));
        let cover = format!("Cover\n\u{c}\n{stamped}");
        assert_eq!(page_shift(&plain, &cover), Some(1));
        assert_eq!(page_shift(&cover, &plain), Some(-1));
        // 1行だけ直した版、終わりにページがあるもの、版が違うもの、文字のないもの
        let fixed = plain.replace("two h: the", "two h: a");
        assert_eq!(page_shift(&plain, &fixed), None);
        let longer = format!("{plain}\u{c}\n{}", page(4));
        assert_eq!(page_shift(&longer, &plain), None);
        let other = [page(1), page(4), page(3)].join("\u{c}\n");
        assert_eq!(page_shift(&plain, &other), None);
        assert_eq!(page_shift(&plain, &page(1)), None);
        assert_eq!(page_shift("\u{c}\n", "\u{c}\n"), None);
    }

    #[test]
    fn slightly_different_highlights_are_the_same() {
        let mark = |x0, y0, x1, y1| AnnotationKind::Highlight {
            quads: vec![Rect { x0, y0, x1, y1 }],
            text: String::new(),
        };
        let a = mark(10.0, 10.0, 110.0, 22.0);
        assert!(same_spot(&a, &mark(10.5, 9.5, 110.0, 22.5)));
        assert!(!same_spot(&a, &mark(10.0, 10.0, 60.0, 22.0)));
        assert!(!same_spot(&a, &mark(10.0, 24.0, 110.0, 36.0)));
    }
}
