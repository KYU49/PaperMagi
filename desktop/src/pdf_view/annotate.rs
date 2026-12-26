//! 文字の選択と、ハイライト・メモの追加、変更、保存。
//!
//! 変更はすぐにJSONに保存し、少し間をおいてPDFに書き込む。PDFに書き込むまでの間は、
//! ページの画像に重ねて描いて、書き込んだ後と同じように見せる。

use super::*;
use crate::{
    assets::{COLORS, HIGHLIGHTS},
    ime,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use papermagi_core::{
    Error,
    annotations::{self, Reconciled},
    chat::Mark,
    model::{AnnotationSet, Rect, now, touch},
    sync::conflict::merge_annotations,
};
use papermagi_pdf::{quote::Quotes, select};

/// 続けて付けることが多いので、最後の変更からこの時間がたってからPDFに書き込む。
const WRITE_DELAY: Duration = Duration::from_millis(1500);
/// すでにPDFにある注釈の色を変えたり消したりしたときは、古い見た目が残らないように早く書き込む。
const REWRITE_DELAY: Duration = Duration::from_millis(200);
/// 前に書き込めなかった注釈を、開いたときに書き込むまでの時間。
///
/// JSONだけが先に同期されて、PDFがまだ届いていないことがある。届く前に書き込むと、
/// 同期の競合になる。
const STALE: chrono::Duration = chrono::Duration::minutes(10);

pub enum PdfEvent {
    /// 注釈が変わった。
    Notes(AnnotationSet),
    /// PDFに書き込めなかった理由。
    Failed(SharedString),
    /// 注釈をPDFに書き込めなかった。`refused` は、書き込めない形のPDF。
    NotWritten { refused: bool, detail: String },
    /// メモのある注釈を押した。
    Picked,
    /// 注釈を削除しようとしている。確認してから [`PdfView::delete`] を呼ぶ。
    Delete(String),
    /// 引用文献の一覧から、取り込み済みの論文を開く。
    Open { id: Uuid, has_pdf: bool },
    /// 引用文献の抄録を翻訳するか、訳文と原文を切り替える。
    Abstract {
        /// 取り込み済みなら、その論文。
        paper: Option<Uuid>,
        source: String,
        translated: bool,
        window: AnyWindowHandle,
    },
}

impl EventEmitter<PdfEvent> for PdfView {}

/// マウスで何をするか。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tool {
    /// つかんで動かす。
    Hand,
    /// 文字を選ぶ。
    #[default]
    Text,
    /// 図や表を囲む。
    Area,
    /// ピンを置く。
    Pin,
}

/// ページ上の位置（表示用の座標、pt）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    page: usize,
    x: f32,
    y: f32,
}

#[derive(Clone, Copy)]
enum Drag {
    /// つかんだ位置と、そのときのスクロール位置。
    Pan {
        from: Point<Pixels>,
        offset: Point<Pixels>,
    },
    Text {
        page: usize,
        anchor: usize,
    },
    Area {
        from: Spot,
        to: Spot,
    },
}

struct Selection {
    page: usize,
    selected: select::Selected,
}

struct Editor {
    id: String,
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

/// 注釈に関する、画面の状態。
#[derive(Default)]
pub(super) struct Annotating {
    pub(super) notes: Vec<Annotation>,
    /// 今表示しているPDFに、すでに書き込まれている注釈の見た目。
    in_pdf: HashMap<String, (AnnotationKind, String)>,
    pub(super) tool: Tool,
    /// 注釈を置き終わったら戻るツール。
    base: Tool,
    drag: Option<Drag>,
    selection: Option<Selection>,
    /// 操作のメニューを出しているハイライト。
    menu: Option<String>,
    editor: Option<Editor>,
    /// 元に戻すための、変更前の注釈。`None` は、なかったこと。まとめて変えた分は、まとめて戻す。
    undo: Vec<Vec<(String, Option<Annotation>)>>,
    /// 最後に使った色。
    color: Option<&'static str>,
    cursor: CursorStyle,
    /// PDFに書き込んでいない変更がある。
    dirty: bool,
    timer: Option<Task<()>>,
    writing: bool,
    /// このPDFには書き込めない。注釈はJSONにだけ残す。
    refused: bool,
}

impl Annotating {
    /// 注釈を操作しているか、まだPDFに書き込んでいない。PDFを差し替えてはいけない。
    pub(super) fn busy(&self) -> bool {
        (self.dirty && !self.refused)
            || self.writing
            || self.drag.is_some()
            || self.editor.is_some()
    }

    /// 選んでいる注釈。ページの印と右の文を、対応が分かるように目立たせる。
    pub(super) fn active(&self) -> Option<&str> {
        let editing = self.editor.as_ref().map(|e| e.id.as_str());
        editing.or(self.menu.as_deref())
    }

    /// 別のPDFを表示するとき。論文の注釈だけは、読み直すまで残しておく。
    pub(super) fn reset(&mut self) {
        *self = Self {
            notes: std::mem::take(&mut self.notes),
            tool: self.base,
            base: self.base,
            ..Self::default()
        };
    }
}

/// ページの画像に重ねるハイライト。範囲は1/100pt。
pub(super) type Overlay = Vec<([i32; 4], u32)>;

/// 読み込んだ注釈と、PDFとの突き合わせの結果。
pub(super) type Opened = (AnnotationSet, Reconciled);

/// 開いたときに裏で行う、注釈の読み込み。
pub(super) async fn open(
    session: &Session,
    paper: Uuid,
    file: Uuid,
    data: &[u8],
    doc: &OpenDocument,
) -> Option<Opened> {
    let library = &session.library;
    let (mut set, result) = match library.open_annotations(paper, file, data).await {
        Ok(r) => r,
        // 解析できないPDFでは、JSONの注釈だけを出す
        Err(_) => {
            let set = library.repository().annotations(paper).await.ok()?;
            return Some((set, Reconciled::default()));
        }
    };
    // 他のアプリで付けたハイライトには、選んだ文が入っていない
    let mut texts = HashMap::new();
    for a in set.annotations.iter().filter(|a| a.file_id == file) {
        let page = (a.page.max(1) - 1) as usize;
        if let AnnotationKind::Highlight { quads, text } = &a.kind
            && text.is_empty()
            && a.deleted_at.is_none()
            && let Some(size) = doc.info.pages.get(page)
            && let Ok(chars) = doc.text(page).await
        {
            let rects: Vec<_> = quads.iter().map(|q| size.rect_to_view(q)).collect();
            texts.insert(a.id.clone(), select::text_in(&chars, &rects));
        }
    }
    texts.retain(|_, t| !t.is_empty());
    if !texts.is_empty() {
        let fill = move |set: &mut AnnotationSet| {
            for a in &mut set.annotations {
                if let (AnnotationKind::Highlight { text, .. }, Some(t)) =
                    (&mut a.kind, texts.remove(&a.id))
                {
                    *text = t;
                }
            }
        };
        set = library.edit_annotations(paper, fill).await.unwrap_or(set);
    }
    Some((set, result))
}

/// AIが選んだ文の、PDFでの場所。
pub struct Placed {
    pub file: Uuid,
    list: Vec<Passage>,
    pub missing: Vec<String>,
}

struct Passage {
    /// 1から始まるページ番号。
    page: u32,
    /// ページの中での、文字の順番。
    chars: Range<usize>,
    quads: Vec<Rect>,
    text: String,
    color: &'static str,
    note: String,
}

/// コメントを1つにまとめる、文と文の間の文字数。2段組みの5行ほど。
const NEAR: usize = 300;

/// AIが選んだ文を、論文の本文のPDFから探す。
///
/// `color` は、色を頼まれていないものに使う。
pub async fn place(
    session: &Session,
    paper: Uuid,
    marks: Vec<Mark>,
    color: &'static str,
) -> Result<Placed, Error> {
    let missing = |what: String| Error::NotFound(what);
    let repo = session.library.repository();
    let entry = repo.paper(paper).await?;
    let mut files = entry.active_files();
    let file = files
        .find(|f| f.role == FileRole::Main)
        .ok_or_else(|| missing(t!("reader.no_pdf").into_owned()))?;
    let engine = session
        .pdf
        .as_ref()
        .ok_or_else(|| Error::Pdf(t!("reader.no_pdfium").into_owned()))?;
    let pdf = |e: papermagi_pdf::PdfError| Error::Pdf(e.to_string());
    let (data, _) = session.library.read_pdf(file).await?;
    let doc = engine.open(data).await.map_err(pdf)?;
    let mut pages = vec![];
    for i in 0..doc.info.pages.len() {
        pages.push(doc.text(i).await.map_err(pdf)?);
    }
    let mut quotes = Quotes::new(&pages);
    let mut out = Placed {
        file: file.id,
        list: vec![],
        missing: vec![],
    };
    for m in marks {
        let found = quotes.find(&m.quote, m.page.map(|p| p.max(1) - 1));
        if found.is_empty() {
            out.missing.push(m.quote);
            continue;
        }
        let mut note = m.note;
        for f in found {
            let (Some(first), Some(last)) = (f.ranges.first(), f.ranges.last()) else {
                continue;
            };
            let range = first.start..last.end;
            let (size, chars) = (&doc.info.pages[f.page], &pages[f.page]);
            let parts: Vec<_> = f
                .ranges
                .into_iter()
                .map(|r| select::select(chars, r))
                .collect();
            let rects = parts.iter().flat_map(|s| &s.rects);
            let texts: Vec<&str> = parts.iter().map(|s| s.text.as_str()).collect();
            out.list.push(Passage {
                page: f.page as u32 + 1,
                chars: range,
                quads: rects.map(|r| size.rect_to_pdf(r)).collect(),
                text: texts.join(" "),
                color: m.color.map_or(color, |i| HIGHLIGHTS[i]),
                // ページをまたぐ文では、コメントは最初の方にだけ付ける
                note: std::mem::take(&mut note),
            });
        }
    }
    Ok(out)
}

/// コメントを書き足す。もう書いてあれば、何もせず偽を返す。
fn join_note(note: &mut String, more: &str) -> bool {
    if note.contains(more) {
        return false;
    }
    if !note.is_empty() {
        note.push_str("\n\n");
    }
    note.push_str(more);
    true
}

/// `more` の範囲が、全部 `quads` に含まれているか。
fn covers(quads: &[Rect], more: &[Rect]) -> bool {
    more.iter()
        .all(|m| quads.iter().any(|q| annotations::same_rect(q, m)))
}

impl Placed {
    /// 付けるか変える注釈。同じ場所にもうあれば、コメントだけを書き足す。
    ///
    /// 近くに並ぶ文は、1つの注釈にまとめる。1文ごとに分けると、似たコメントが欄にいくつも並ぶため。
    fn changes(self, notes: &[Annotation]) -> Vec<Annotation> {
        let mut out: Vec<Annotation> = vec![];
        let mut groups: Vec<Vec<Passage>> = vec![];
        let mut list = self.list;
        list.sort_by_key(|s| (s.page, s.chars.start));
        for spot in list {
            let old = notes.iter().find(|a| {
                let here = a.file_id == self.file && a.page == spot.page && a.deleted_at.is_none();
                here && matches!(&a.kind, AnnotationKind::Highlight { quads, .. } if covers(quads, &spot.quads))
            });
            if let Some(old) = old {
                let made = out.iter().position(|a| a.id == old.id);
                let mut a = made.map_or_else(|| old.clone(), |i| out.remove(i));
                if join_note(&mut a.note, &spot.note) {
                    a.updated_at = touch(a.updated_at);
                    out.push(a);
                } else if made.is_some() {
                    out.push(a);
                }
                continue;
            }
            let near = |g: &&mut Vec<Passage>| {
                g.last().is_some_and(|last| {
                    let end = g.iter().map(|s| s.chars.end).max().unwrap_or(0);
                    (last.page, last.color) == (spot.page, spot.color)
                        && spot.chars.start <= end + NEAR
                })
            };
            match groups.iter_mut().rev().find(near) {
                Some(g) => g.push(spot),
                None => groups.push(vec![spot]),
            }
        }
        for group in groups {
            // コメントがなければ欄に並ばないので、1つずつ消せるように分けておく
            let apart = group.iter().all(|s| s.note.is_empty());
            let mut merged: Vec<Passage> = vec![];
            for s in group {
                match merged.last_mut() {
                    Some(m) if covers(&m.quads, &s.quads) => {
                        join_note(&mut m.note, &s.note);
                    }
                    Some(m) if !apart => {
                        m.quads.extend(s.quads);
                        m.text.push('\n');
                        m.text.push_str(&s.text);
                        join_note(&mut m.note, &s.note);
                    }
                    _ => merged.push(s),
                }
            }
            out.extend(merged.into_iter().map(|s| {
                let kind = AnnotationKind::Highlight {
                    quads: s.quads,
                    text: s.text,
                };
                new_note(self.file, s.page, kind, s.color, s.note)
            }));
        }
        out
    }
}

/// 表示していないPDFに付ける。
pub async fn add_unseen(
    session: &Session,
    paper: Uuid,
    placed: Placed,
) -> Result<AnnotationSet, Error> {
    let file = placed.file;
    let add = |set: &mut AnnotationSet| {
        for a in placed.changes(&set.annotations) {
            set.annotations.retain(|x| x.id != a.id);
            set.annotations.push(a);
        }
    };
    let set = session.library.edit_annotations(paper, add).await?;
    // PDFに書き込めなくても、JSONには残っている。次に開いたときに書き込む
    let written = session.library.write_annotations(paper, file).await;
    Ok(written.ok().flatten().map_or(set, |(_, set)| set))
}

/// 注釈を加えるか置き換える。保存の順番が入れ替わっても、新しい方を残す。
fn keep_newer(set: &mut AnnotationSet, list: Vec<Annotation>) {
    for a in list {
        match set.annotations.iter_mut().find(|x| x.id == a.id) {
            Some(x) if x.updated_at < a.updated_at => *x = a,
            Some(_) => {}
            None => set.annotations.push(a),
        }
    }
}

fn new_note(file: Uuid, page: u32, kind: AnnotationKind, color: &str, note: String) -> Annotation {
    let t = now();
    Annotation {
        id: Uuid::now_v7().to_string(),
        file_id: file,
        page,
        kind,
        color: color.into(),
        note,
        storage: AnnotationStorage::Pdf,
        waiting_for: None,
        created_at: t,
        updated_at: t,
        deleted_at: None,
        extra: Default::default(),
    }
}

/// 注釈の見た目が、PDFに書き込んであるものと同じか。
fn drawn(a: &Annotation, in_pdf: &HashMap<String, (AnnotationKind, String)>) -> bool {
    in_pdf.get(&a.id).is_some_and(|(kind, color)| {
        a.color.eq_ignore_ascii_case(color) && annotations::same_place(&a.kind, kind)
    })
}

impl PdfView {
    // ---- 読み込みと保存 ----

    pub(super) fn opened(&mut self, opened: Option<Opened>, cx: &mut Context<Self>) {
        let Some((set, result)) = opened else { return };
        self.ann.notes = set.annotations.clone();
        self.ann.in_pdf = result.in_pdf.into_iter().collect();
        self.ann.refused = false;
        if result.pending_since.is_some_and(|t| now() - t > STALE) {
            self.schedule_write(REWRITE_DELAY, cx);
        }
        cx.emit(PdfEvent::Notes(set));
    }

    /// 他の端末での変更などを取り込む。手元の新しい変更は残す。
    pub fn set_notes(&mut self, notes: Vec<Annotation>, cx: &mut Context<Self>) {
        let as_set = |annotations| AnnotationSet {
            annotations,
            ..AnnotationSet::new(self.paper_id)
        };
        let merged = merge_annotations(as_set(self.ann.notes.clone()), as_set(notes)).annotations;
        if self.ann.notes != merged {
            self.ann.notes = merged;
            cx.notify();
        }
    }

    /// 今表示しているPDFの、削除されていない注釈。
    pub(super) fn current_notes(&self) -> impl Iterator<Item = &Annotation> {
        let file = self.files.get(self.file).map(|f| f.id);
        self.ann
            .notes
            .iter()
            .filter(move |a| a.deleted_at.is_none() && Some(a.file_id) == file)
    }

    fn note(&self, id: &str) -> Option<&Annotation> {
        self.ann.notes.iter().find(|a| a.id == id)
    }

    /// AIが選んだ文にハイライトを付ける。別のPDFを表示しているときは、付けずに返す。
    pub fn add_placed(&mut self, placed: Placed, cx: &mut Context<Self>) -> Result<(), Placed> {
        let shown = self.files.get(self.file).map(|f| f.id);
        if self.doc.is_none() || shown != Some(placed.file) {
            return Err(placed);
        }
        let changes = placed.changes(&self.ann.notes);
        if !changes.is_empty() {
            self.put(changes, cx);
        }
        Ok(())
    }

    /// 注釈を加えるか置き換え、保存する。
    fn put(&mut self, list: Vec<Annotation>, cx: &mut Context<Self>) {
        let before = |a: &Annotation| (a.id.clone(), self.note(&a.id).cloned());
        self.ann.undo.push(list.iter().map(before).collect());
        self.store(list, cx);
    }

    fn store(&mut self, list: Vec<Annotation>, cx: &mut Context<Self>) {
        let delay = if list.iter().any(|a| self.ann.in_pdf.contains_key(&a.id)) {
            REWRITE_DELAY
        } else {
            WRITE_DELAY
        };
        self.ann.notes.retain(|x| list.iter().all(|a| a.id != x.id));
        self.ann.notes.extend(list.iter().cloned());
        let (session, paper) = (self.session.clone(), self.paper_id);
        let task = self.session.spawn(async move {
            let save = |set: &mut AnnotationSet| keep_newer(set, list);
            session.library.edit_annotations(paper, save).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |_, cx| match result {
                Ok(Ok(set)) => cx.emit(PdfEvent::Notes(set)),
                Ok(Err(e)) => cx.emit(PdfEvent::Failed(e.to_string().into())),
                Err(e) => cx.emit(PdfEvent::Failed(e.to_string().into())),
            });
        })
        .detach();
        self.ann.dirty = true;
        self.schedule_write(delay, cx);
        cx.notify();
    }

    fn change(&mut self, id: &str, f: impl FnOnce(&mut Annotation), cx: &mut Context<Self>) {
        let Some(mut a) = self.note(id).cloned() else {
            return;
        };
        let before = a.clone();
        f(&mut a);
        if a != before {
            a.updated_at = touch(before.updated_at);
            self.put(vec![a], cx);
        }
    }

    /// 注釈の削除を確認する。まだ何も書いていないピンは、確認せずに消す。
    fn ask_delete(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(a) = self.note(id) else { return };
        let written = match self.ann.editor.as_ref().filter(|e| e.id == id) {
            Some(e) => !e.input.read(cx).value().trim().is_empty(),
            None => !a.note.trim().is_empty(),
        };
        if matches!(a.kind, AnnotationKind::Pin { .. }) && a.note.is_empty() && !written {
            self.delete(id, cx);
        } else {
            self.ann.menu = None;
            cx.emit(PdfEvent::Delete(id.to_owned()));
            cx.notify();
        }
    }

    pub fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ann.menu = None;
        self.ann.editor.take_if(|e| e.id == id);
        self.change(id, |a| a.deleted_at = Some(now()), cx);
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(changes) = self.ann.undo.pop() else {
            return;
        };
        let back = |(id, before): (String, Option<Annotation>)| {
            let current = self.note(&id)?.clone();
            let updated_at = touch(current.updated_at);
            let a = before.unwrap_or_else(|| Annotation {
                deleted_at: Some(now()),
                ..current
            });
            Some(Annotation { updated_at, ..a })
        };
        let list = changes.into_iter().filter_map(back).collect();
        self.ann.menu = None;
        self.ann.editor = None;
        self.store(list, cx);
    }

    fn schedule_write(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.ann.refused {
            return;
        }
        self.ann.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| this.write_now(cx));
        }));
    }

    /// 書き込み待ちの注釈をPDFに書き込み、表示も新しいPDFに切り替える。
    fn write_now(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(self.file).map(|f| f.id) else {
            return;
        };
        if self.ann.writing {
            // 終わってから、もう一度書き込む
            self.schedule_write(WRITE_DELAY, cx);
            return;
        }
        self.ann.writing = true;
        self.ann.dirty = false;
        let (session, paper, generation) = (self.session.clone(), self.paper_id, self.generation);
        let task = self.session.spawn(async move {
            let Some((data, mut set)) = session.library.write_annotations(paper, file).await?
            else {
                return Ok(None);
            };
            let result = annotations::reconcile(&mut set, file, &annotations::read(&data)?);
            let digest = sha256_hex(&data);
            let engine = session.pdf.as_ref();
            let doc = match engine {
                Some(e) => e.open(data).await.ok(),
                None => None,
            };
            Ok::<_, Error>(doc.map(|d| (d, digest, set, result)))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ann.writing = false;
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(Ok(Some((doc, digest, set, result)))) => {
                        this.digest = digest;
                        this.doc = Some(doc);
                        // 描いてある画像は、新しいものができるまで残しておく
                        this.revision += 1;
                        this.ann.in_pdf = result.in_pdf.into_iter().collect();
                        this.set_notes(set.annotations.clone(), cx);
                        cx.emit(PdfEvent::Notes(set));
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(Error::Pdf(e))) => {
                        this.ann.refused = true;
                        cx.emit(PdfEvent::NotWritten {
                            refused: true,
                            detail: e.to_string(),
                        });
                    }
                    Ok(Err(e)) => {
                        this.ann.dirty = true;
                        cx.emit(PdfEvent::NotWritten {
                            refused: false,
                            detail: e.to_string(),
                        });
                    }
                    Err(e) => cx.emit(PdfEvent::Failed(e.to_string().into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 書き込み待ちがあれば、すぐに書き込む。`wait` なら終わるまで待つ（アプリの終了時）。
    pub fn flush(&mut self, wait: bool) {
        let Some(write) = self.pending_write() else {
            return;
        };
        if wait {
            self.session.block_on(write);
        } else {
            self.session.spawn(write);
        }
    }

    /// 書き込み待ちの注釈を書き込む処理。
    pub fn pending_write(&mut self) -> Option<impl Future<Output = ()> + Send + use<>> {
        self.ann.timer = None;
        let file = self.files.get(self.file).map(|f| f.id)?;
        if !std::mem::take(&mut self.ann.dirty) || self.ann.refused {
            return None;
        }
        let (session, paper) = (self.session.clone(), self.paper_id);
        Some(async move {
            // 書き込めなくても、JSONには残っている。次に開いたときに書き込む
            let _ = session.library.write_annotations(paper, file).await;
        })
    }

    // ---- 追加 ----

    fn create(
        &mut self,
        page: usize,
        kind: AnnotationKind,
        color: &str,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.get(self.file).map(|f| f.id) else {
            return;
        };
        let a = new_note(file, page as u32 + 1, kind, color, String::new());
        let id = a.id.clone();
        self.ann.selection = None;
        self.put(vec![a], cx);
        if edit {
            self.edit(id, window, cx);
        }
    }

    /// 選んだ文字にハイライトを付ける。
    fn highlight(
        &mut self,
        color: &'static str,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(s), Some(doc)) = (self.ann.selection.take(), self.doc.clone()) else {
            return;
        };
        self.ann.color = Some(color);
        let size = doc.info.pages[s.page];
        let kind = AnnotationKind::Highlight {
            quads: s
                .selected
                .rects
                .iter()
                .map(|r| size.rect_to_pdf(r))
                .collect(),
            text: s.selected.text,
        };
        self.create(s.page, kind, color, edit, window, cx);
    }

    fn color(&self) -> &'static str {
        self.ann.color.unwrap_or(HIGHLIGHTS[0])
    }

    /// 注釈の横に、メモの入力欄を開く。
    fn edit(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(cx);
        let Some(note) = self.note(&id).map(|a| a.note.clone()) else {
            return;
        };
        self.ann.menu = None;
        self.ann.selection = None;
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .placeholder(tr!("note.placeholder"));
            input.set_value(note, window, cx);
            input
        });
        let subscription = cx.subscribe(&input, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Blur
            | InputEvent::PressEnter {
                secondary: true, ..
            } => this.finish_edit(cx),
            _ => {}
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.reveal = Some(id.clone());
        self.ann.editor = Some(Editor {
            id,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// 注釈のある場所へページを動かし、点滅させる。
    fn show_place(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(a), Some(doc)) = (self.note(id), &self.doc) else {
            return;
        };
        let page = (a.page.max(1) - 1) as usize;
        if let Some(size) = doc.info.pages.get(page) {
            self.flash_at(page, places(size, &a.kind), 0.0, cx);
        }
    }

    /// 入力欄を閉じて保存する。
    pub(super) fn finish_edit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.ann.editor.take() else {
            return;
        };
        let text = e.input.read(cx).value().trim().to_owned();
        let pin = self
            .note(&e.id)
            .is_some_and(|a| matches!(a.kind, AnnotationKind::Pin { .. }));
        if pin && text.is_empty() {
            // 何も書かれていないピンは、置く意味がない
            self.delete(&e.id, cx);
        } else {
            self.change(&e.id, |a| a.note = text, cx);
        }
        cx.notify();
    }

    /// 終了するときに使う。書いている途中のコメントも保存し、終わるまで待つ。
    pub fn save_all(&mut self, cx: &App) {
        if let Some(e) = self.ann.editor.take()
            && let Some(a) = self.ann.notes.iter_mut().find(|a| a.id == e.id)
        {
            let text = e.input.read(cx).value().trim().to_owned();
            if text != a.note || text.is_empty() {
                a.updated_at = touch(a.updated_at);
                if text.is_empty() && matches!(a.kind, AnnotationKind::Pin { .. }) {
                    a.deleted_at = Some(a.updated_at);
                }
                a.note = text;
                self.ann.dirty = true;
            }
        }
        if self.ann.dirty {
            let (session, paper) = (self.session.clone(), self.paper_id);
            let notes = self.ann.notes.clone();
            self.session.block_on(async move {
                let save = |set: &mut AnnotationSet| keep_newer(set, notes);
                let _ = session.library.edit_annotations(paper, save).await;
            });
        }
        self.flush(true);
    }

    // ---- マウス ----

    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.ann.tool = match tool {
            Tool::Hand | Tool::Text => {
                self.ann.base = tool;
                tool
            }
            // もう一度押したら、やめる
            Tool::Area | Tool::Pin if self.ann.tool == tool => self.ann.base,
            Tool::Area | Tool::Pin => tool,
        };
        self.clear_selection(cx);
    }

    pub fn tool(&self) -> Tool {
        self.ann.tool
    }

    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.ann.selection = None;
        self.ann.menu = None;
        self.ann.drag = None;
        cx.notify();
    }

    pub(super) fn copy_selection(&self, cx: &mut App) {
        if let Some(s) = &self.ann.selection {
            cx.write_to_clipboard(ClipboardItem::new_string(s.selected.text.clone()));
        }
    }

    /// ウィンドウ上の位置を、中身の左上からの位置（論理ピクセル）にする。
    fn content_point(&self, at: Point<Pixels>) -> (f32, f32) {
        let p = at - self.scroll.bounds().origin - self.scroll.offset();
        (f32::from(p.x) - self.margin(), f32::from(p.y))
    }

    /// ウィンドウ上の位置を、`page` 上の位置にする。ページの外でもよい。
    fn on_page(&self, page: usize, at: Point<Pixels>) -> Spot {
        let ((x, y), s) = (self.content_point(at), self.scale());
        Spot {
            page,
            x: (x - self.page_left(page)) / s,
            y: (y - self.page_top(page)) / s,
        }
    }

    /// ウィンドウ上の位置にあるページ。
    fn locate(&self, at: Point<Pixels>) -> Option<Spot> {
        let doc = self.doc.as_ref()?;
        let (_, y) = self.content_point(at);
        let row = self.rows().find(|r| y <= r.top + r.height)?;
        row.pages.map(|page| self.on_page(page, at)).find(|spot| {
            let size = doc.info.pages[spot.page];
            (0.0..=size.width).contains(&spot.x) && (0.0..=size.height).contains(&spot.y)
        })
    }

    /// 位置にある注釈。重なっていれば、後から付けたもの。
    fn note_at(&self, spot: Spot) -> Option<&Annotation> {
        let size = self.doc.as_ref()?.info.pages.get(spot.page)?;
        let hit = |r: ViewRect| {
            (r.x..=r.x + r.width).contains(&spot.x) && (r.y..=r.y + r.height).contains(&spot.y)
        };
        self.current_notes()
            .filter(|a| a.page as usize == spot.page + 1)
            .filter(|a| match &a.kind {
                AnnotationKind::Highlight { quads, .. } => {
                    quads.iter().any(|q| hit(size.rect_to_view(q)))
                }
                AnnotationKind::Area { rect } => hit(size.rect_to_view(rect)),
                AnnotationKind::Pin { x, y } => hit(pin_rect(size.point_to_view(*x, *y))),
            })
            .max_by_key(|a| a.created_at)
    }

    pub(super) fn mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.clear_selection(cx);
        if self.ann.tool == Tool::Hand {
            self.ann.drag = Some(Drag::Pan {
                from: e.position,
                offset: self.scroll.offset(),
            });
            self.ann.cursor = CursorStyle::ClosedHand;
            return;
        }
        let Some(spot) = self.locate(e.position) else {
            return;
        };
        match self.ann.tool {
            Tool::Hand => {}
            Tool::Area => {
                self.ann.drag = Some(Drag::Area {
                    from: spot,
                    to: spot,
                });
            }
            // ボタンを離したときに置く
            Tool::Pin => {}
            Tool::Text if self.covered(spot.page, spot.x, spot.y) => {}
            Tool::Text => {
                let Some(chars) = self.chars.get(&spot.page).cloned() else {
                    return;
                };
                if e.click_count == 2 {
                    if select::over_text(&chars, spot.x, spot.y)
                        && let Some(word) = select::word(&chars, spot.x, spot.y)
                    {
                        self.select(spot.page, &chars, word);
                    }
                } else if let Some(anchor) = select::caret(&chars, spot.x, spot.y) {
                    self.ann.drag = Some(Drag::Text {
                        page: spot.page,
                        anchor,
                    });
                }
            }
        }
    }

    /// 文字を選んだり注釈を付けたりしていないか。
    pub(super) fn reading(&self) -> bool {
        let tool = matches!(self.ann.tool, Tool::Hand | Tool::Text);
        tool && self.ann.drag.is_none() && self.ann.selection.is_none() && self.ann.menu.is_none()
    }

    fn select(&mut self, page: usize, chars: &[TextChar], range: Range<usize>) {
        let selected = select::select(chars, range);
        self.ann.selection = (!selected.rects.is_empty()).then_some(Selection { page, selected });
    }

    pub(super) fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        // ウィンドウの外でボタンを離したとき
        if e.pressed_button != Some(MouseButton::Left) && self.ann.drag.is_some() {
            self.mouse_up(None, cx);
        }
        match self.ann.drag {
            Some(Drag::Pan { from, offset }) => {
                let (to, max) = (offset + e.position - from, self.scroll.max_offset());
                self.scroll.set_offset(point(
                    to.x.clamp(-max.x, px(0.)),
                    to.y.clamp(-max.y, px(0.)),
                ));
                cx.notify();
            }
            Some(Drag::Text { page, anchor }) => {
                let Some(chars) = self.chars.get(&page).cloned() else {
                    return;
                };
                // 1つのハイライトは1ページの中だけにする
                let spot = self.on_page(page, e.position);
                if let Some(at) = select::caret(&chars, spot.x, spot.y) {
                    self.select(page, &chars, anchor.min(at)..anchor.max(at));
                }
                cx.notify();
            }
            Some(Drag::Area { from, .. }) => {
                let Some(doc) = &self.doc else { return };
                let size = doc.info.pages[from.page];
                let mut to = self.on_page(from.page, e.position);
                to.x = to.x.clamp(0.0, size.width);
                to.y = to.y.clamp(0.0, size.height);
                self.ann.drag = Some(Drag::Area { from, to });
                cx.notify();
            }
            None => {
                let spot = self.locate(e.position).map(|s| (s.page, s.x, s.y));
                self.hover_paragraph(spot, cx);
                let cursor = self.cursor_at(e.position);
                if self.ann.cursor != cursor {
                    self.ann.cursor = cursor;
                    cx.notify();
                }
            }
        }
    }

    fn cursor_at(&self, at: Point<Pixels>) -> CursorStyle {
        let hand = self.ann.tool == Tool::Hand;
        let Some(spot) = self.locate(at) else {
            return if hand {
                CursorStyle::OpenHand
            } else {
                CursorStyle::Arrow
            };
        };
        if matches!(self.ann.tool, Tool::Area | Tool::Pin) {
            return CursorStyle::Crosshair;
        }
        if self.note_at(spot).is_some() {
            return CursorStyle::PointingHand;
        }
        if hand {
            return CursorStyle::OpenHand;
        }
        let text = self
            .chars
            .get(&spot.page)
            .is_some_and(|c| select::over_text(c, spot.x, spot.y));
        if text && !self.covered(spot.page, spot.x, spot.y) {
            CursorStyle::IBeam
        } else {
            CursorStyle::Arrow
        }
    }

    /// `at` は、ボタンを離した位置。
    pub(super) fn mouse_up(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let drag = self.ann.drag.take();
        if let Some(p) = at {
            self.ann.cursor = self.cursor_at(p);
        }
        match drag {
            Some(Drag::Pan { offset, .. }) if offset != self.scroll.offset() => {}
            Some(Drag::Text { .. } | Drag::Pan { .. }) if self.ann.selection.is_none() => {
                // 動かさずに離したので、クリックとみなす
                let spot = at.and_then(|p| self.locate(p));
                let picked = spot.and_then(|s| self.note_at(s));
                let id = picked.map(|a| a.id.clone());
                if picked.is_some_and(|a| !a.note.trim().is_empty()) {
                    cx.emit(PdfEvent::Picked);
                    self.reveal = id.clone();
                }
                self.ann.menu = id;
            }
            Some(drag @ Drag::Area { from, to }) => {
                let big = (from.x - to.x).abs() > 5.0 && (from.y - to.y).abs() > 5.0;
                // 小さすぎるものは、押し間違いとみなす
                self.ann.drag = (big && at.is_some()).then_some(drag);
            }
            _ => {}
        }
        cx.notify();
    }

    /// 囲み終わった範囲か、押した位置に注釈を置く。
    pub(super) fn place(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let (page, kind, color) = match (self.ann.tool, self.ann.drag.take()) {
            (Tool::Area, Some(Drag::Area { from, to })) => {
                let rect = doc.info.pages[from.page].rect_to_pdf(&between(from, to));
                // 薄い蛍光色は細い線では見えにくいので、枠には濃い色を使う
                (from.page, AnnotationKind::Area { rect }, COLORS[2])
            }
            (Tool::Pin, _) => {
                let Some(spot) = self.locate(at) else {
                    return;
                };
                let (x, y) = doc.info.pages[spot.page].point_to_pdf(spot.x, spot.y);
                (spot.page, AnnotationKind::Pin { x, y }, self.color())
            }
            _ => return,
        };
        self.ann.tool = self.ann.base;
        self.create(page, kind, color, true, window, cx);
    }

    // ---- 描画 ----

    /// ページの画像に重ねるハイライト。PDFに書き込んであるものは、画像に含まれている。
    pub(super) fn overlay(&self, page: usize) -> Overlay {
        let Some(size) = self.doc.as_ref().and_then(|d| d.info.pages.get(page)) else {
            return vec![];
        };
        let mut out = vec![];
        for a in self
            .current_notes()
            .filter(|a| a.page as usize == page + 1 && !drawn(a, &self.ann.in_pdf))
        {
            if let AnnotationKind::Highlight { quads, .. } = &a.kind {
                let color = theme::hex(&a.color);
                out.extend(quads.iter().map(|q| {
                    let r = size.rect_to_view(q);
                    let at = [r.x, r.y, r.x + r.width, r.y + r.height];
                    (at.map(|v| (v * 100.0) as i32), color)
                }));
            }
        }
        out
    }

    /// ページの上に重ねる、選択範囲、囲み、ピン。
    pub(super) fn render_marks(&self, page: usize, cx: &App) -> Vec<AnyElement> {
        let Some(size) = self.doc.as_ref().and_then(|d| d.info.pages.get(page)) else {
            return vec![];
        };
        let s = self.scale();
        let boxed = |r: ViewRect| {
            div()
                .absolute()
                .left(px(r.x * s))
                .top(px(r.y * s))
                .w(px(r.width * s))
                .h(px(r.height * s))
        };
        let mut out = vec![];
        for a in self
            .current_notes()
            .filter(|a| a.page as usize == page + 1 && !drawn(a, &self.ann.in_pdf))
        {
            let color = theme::parse(&a.color);
            match &a.kind {
                AnnotationKind::Highlight { .. } => {}
                AnnotationKind::Area { rect } => out.push(
                    boxed(size.rect_to_view(rect))
                        .border(px(1.5 * s))
                        .border_color(color),
                ),
                AnnotationKind::Pin { x, y } => out.push(
                    boxed(pin_rect(size.point_to_view(*x, *y)))
                        .border(px(s))
                        .border_color(theme::color(theme::INK))
                        .bg(color),
                ),
            }
        }
        let picked = self.ann.active().and_then(|id| self.note(id));
        if let Some(a) = picked.filter(|a| a.page as usize == page + 1) {
            let rects = places(size, &a.kind);
            let around = |r: ViewRect| ViewRect {
                x: r.x - 3.0 / s,
                y: r.y - 3.0 / s,
                width: r.width + 6.0 / s,
                height: r.height + 6.0 / s,
            };
            let color = cx.theme().drag_border;
            let frame = |r| boxed(around(r)).border_2().border_color(color).rounded_sm();
            out.extend(rects.into_iter().map(frame));
        }
        if let Some(sel) = self.ann.selection.as_ref().filter(|x| x.page == page) {
            let color = theme::color(theme::SELECTION).opacity(0.3);
            out.extend(sel.selected.rects.iter().map(|r| boxed(*r).bg(color)));
        }
        if let Some(Drag::Area { from, to }) = self.ann.drag
            && from.page == page
        {
            let color = theme::color(theme::SELECTION);
            out.push(
                boxed(between(from, to))
                    .border_1()
                    .border_color(color)
                    .bg(color.opacity(0.1)),
            );
        }
        out.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// 選んだ文字か、押したハイライトのすぐ下に出すメニュー。
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let doc = self.doc.as_ref()?;
        let (page, rect, id) = if let Some(id) = &self.ann.menu {
            let a = self.note(id)?;
            let page = (a.page.max(1) - 1) as usize;
            let size = doc.info.pages.get(page)?;
            let rect = match &a.kind {
                AnnotationKind::Highlight { quads, .. } => size.rect_to_view(quads.last()?),
                AnnotationKind::Area { rect } => size.rect_to_view(rect),
                AnnotationKind::Pin { x, y } => pin_rect(size.point_to_view(*x, *y)),
            };
            (page, rect, Some(id.clone()))
        } else if self.ann.drag.is_none() {
            let s = self.ann.selection.as_ref()?;
            (s.page, *s.selected.rects.last()?, None)
        } else {
            return None;
        };
        let s = self.scale();
        let foreground = cx.theme().foreground;
        let mut menu = ui::popup(cx)
            .absolute()
            .left(px(self.page_left(page) + rect.x * s))
            .top(px(self.page_top(page) + (rect.y + rect.height) * s + 6.0))
            .flex()
            .items_center()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        menu =
            match id {
                Some(id) => {
                    let (a, b) = (id.clone(), id.clone());
                    menu.child(self.color_row(&id, cx))
                        .child(
                            ui::icon_button(
                                "note",
                                "message-square-text",
                                Some(foreground),
                                tr!("note.write"),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.edit(a.clone(), window, cx),
                            )),
                        )
                        .child(
                            ui::icon_button(
                                "delete",
                                "trash",
                                Some(foreground),
                                tr!("note.delete"),
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.ask_delete(&b, cx))),
                        )
                }
                None => menu
                    .children(HIGHLIGHTS.map(|c| {
                        ui::swatch(c, tr!("note.highlight"), false, cx).on_click(cx.listener(
                            move |this, _, window, cx| this.highlight(c, false, window, cx),
                        ))
                    }))
                    .child(
                        ui::icon_button(
                            "note",
                            "message-square-plus",
                            Some(foreground),
                            tr!("note.highlight_and_write"),
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let color = this.color();
                            this.highlight(color, true, window, cx);
                        })),
                    )
                    .child(
                        ui::icon_button("copy", "copy", Some(foreground), tr!("note.copy"), cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.copy_selection(cx);
                                this.clear_selection(cx);
                            })),
                    ),
            };
        Some(menu.into_any_element())
    }

    /// 注釈の色を選ぶ並び。
    fn color_row(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let Some(a) = self.note(id) else { return div() };
        let choices: &[&'static str] = match a.kind {
            AnnotationKind::Area { .. } => &COLORS[..5],
            _ => &HIGHLIGHTS,
        };
        let mut row = div().flex();
        for c in choices.iter().copied() {
            let id = id.to_owned();
            row = row.child(
                ui::swatch(c, tr!("note.color"), a.color.eq_ignore_ascii_case(c), cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.ann.menu = None;
                        this.change(&id, |a| a.color = c.into(), cx);
                    }),
                ),
            );
        }
        row
    }

    /// ページの右に並べる注釈1つ。書いているときは入力欄にする。
    pub(super) fn render_note(&self, a: &Annotation, cx: &mut Context<Self>) -> AnyElement {
        let id = a.id.clone();
        if let Some(e) = self.ann.editor.as_ref().filter(|e| e.id == id) {
            let action = |name, icon, tip, f: fn(&mut Self, &str, &mut Context<Self>)| {
                let id = id.clone();
                ui::icon_button(name, icon, None, tip, cx)
                    // 入力欄からフォーカスが外れて閉じる前に、押したことを受け取る
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            f(this, &id, cx);
                        }),
                    )
            };
            let go = action("go", "locate-fixed", tr!("note.go"), Self::show_place);
            let delete = action("delete", "trash", tr!("note.delete"), Self::ask_delete);
            return div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap_1()
                .child(ime::field(&e.input, Textarea::new(&e.input)))
                .child(div().flex().justify_end().child(go).child(delete))
                .into_any_element();
        }
        let (hover, picked) = (cx.theme().border, cx.theme().sidebar_accent);
        let on = self.ann.active() == Some(&id);
        div()
            .id(SharedString::from(id.clone()))
            // 色を付けても文字がずれないように、外側に広げる
            .mx(px(-6.))
            .px(px(6.))
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .map(|d| match on {
                true => d.bg(picked),
                false => d.hover(move |s| s.bg(hover)),
            })
            .child(div().text_size(px(14.)).child(a.note.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(locale::short_date(
                        a.updated_at.with_timezone(&chrono::Local),
                    )),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.edit(id.clone(), window, cx)))
            .into_any_element()
    }

    /// 右に並べる注釈か。メモのないハイライトは、本文の色だけで分かるので並べない。
    pub(super) fn is_listed(&self, a: &Annotation) -> bool {
        !a.note.trim().is_empty() || self.ann.editor.as_ref().is_some_and(|e| e.id == a.id)
    }

    pub(super) fn cursor(&self) -> CursorStyle {
        self.ann.cursor
    }
}

fn between(a: Spot, b: Spot) -> ViewRect {
    ViewRect {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        width: (a.x - b.x).abs(),
        height: (a.y - b.y).abs(),
    }
}

/// 注釈の占める範囲。
fn places(size: &PageSize, kind: &AnnotationKind) -> Vec<ViewRect> {
    match kind {
        AnnotationKind::Highlight { quads, .. } => {
            quads.iter().map(|q| size.rect_to_view(q)).collect()
        }
        AnnotationKind::Area { rect } => vec![size.rect_to_view(rect)],
        AnnotationKind::Pin { x, y } => vec![pin_rect(size.point_to_view(*x, *y))],
    }
}

fn pin_rect((x, y): (f32, f32)) -> ViewRect {
    let size = annotations::PIN_SIZE;
    ViewRect {
        x: x - size / 2.0,
        y: y - size / 2.0,
        width: size,
        height: size,
    }
}

/// ハイライトを画像に重ねる。蛍光ペンのように、下の文字が透けて見える掛け合わせにする。
pub(super) fn paint(bgra: &mut [u8], width: u32, page_width: f32, overlay: &Overlay) {
    let s = width as f32 / page_width / 100.0;
    let height = bgra.len() as u32 / 4 / width.max(1);
    for ([x0, y0, x1, y1], color) in overlay {
        let edge = |v: i32, max: u32| ((v as f32 * s).round().max(0.0) as u32).min(max) as usize;
        let (x0, x1) = (edge(*x0, width), edge(*x1, width));
        let ink = [color & 0xff, color >> 8 & 0xff, color >> 16 & 0xff];
        for y in edge(*y0, height)..edge(*y1, height) {
            let row = y * width as usize;
            for px in bgra[(row + x0) * 4..(row + x1.max(x0)) * 4]
                .as_chunks_mut::<4>()
                .0
            {
                for (v, k) in px.iter_mut().zip(ink) {
                    *v = (u32::from(*v) * k / 255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // `gpui` の `test` と重なるので、`*` では取り込まない
    use super::{Annotation, AnnotationKind, HIGHLIGHTS, Passage, Placed, Rect, Uuid, new_note};

    fn rect(y0: f32) -> Rect {
        let (x0, x1, y1) = (0., 9., y0 + 9.);
        Rect { x0, y0, x1, y1 }
    }

    /// ページ、文字の順番、コメント。
    fn placed(file: Uuid, list: &[(u32, usize, &str)]) -> Placed {
        let spot = |(page, at, note): &(u32, usize, &str)| Passage {
            page: *page,
            chars: *at..at + 50,
            quads: vec![rect(*at as f32)],
            text: format!("文{at}"),
            color: HIGHLIGHTS[0],
            note: note.to_string(),
        };
        Placed {
            file,
            list: list.iter().map(spot).collect(),
            missing: vec![],
        }
    }

    fn quads(a: &Annotation) -> usize {
        match &a.kind {
            AnnotationKind::Highlight { quads, .. } => quads.len(),
            _ => 0,
        }
    }

    #[test]
    fn comments_join_the_same_highlight() {
        let file = Uuid::now_v7();
        let kind = AnnotationKind::Highlight {
            quads: vec![rect(0.), rect(100.)],
            text: String::new(),
        };
        let mine = new_note(file, 1, kind, HIGHLIGHTS[1], "自分のメモ".into());
        let notes = [mine.clone()];
        let out = placed(file, &[(1, 0, "AI"), (2, 0, "a"), (2, 0, "b")]).changes(&notes);
        assert_eq!(out.len(), 2);
        assert_eq!((&out[0].id, &out[0].color), (&mine.id, &mine.color));
        assert_eq!(
            (out[0].note.as_str(), quads(&out[0])),
            ("自分のメモ\n\nAI", 2)
        );
        assert!(out[0].updated_at > mine.updated_at);
        assert_eq!((out[1].note.as_str(), quads(&out[1])), ("a\n\nb", 1));
        // もう付いている場所を頼まれただけなら、何も変えない
        let again = placed(file, &[(1, 0, ""), (1, 100, "")]);
        assert!(again.changes(&notes).is_empty());
    }

    #[test]
    fn comments_nearby_become_one() {
        let file = Uuid::now_v7();
        let made = |list: &[(u32, usize, &str)]| -> Vec<_> {
            let out = placed(file, list).changes(&[]);
            out.into_iter()
                .map(|a| (a.page, quads(&a), a.note))
                .collect()
        };
        // 書いた順ではなく、ページでの順に並べる。離れた文と次のページは分ける
        assert_eq!(
            made(&[(1, 200, "b"), (1, 0, "a"), (1, 900, "c"), (2, 0, "d")]),
            [
                (1, 2, "a\n\nb".into()),
                (1, 1, "c".into()),
                (2, 1, "d".into())
            ]
        );
        // 最後にだけ書いたコメントは、近くの文全体に付ける
        assert_eq!(
            made(&[(1, 0, ""), (1, 100, ""), (1, 200, "c")]),
            [(1, 3, "c".into())]
        );
        // コメントがなければ、まとめない
        assert_eq!(made(&[(1, 0, ""), (1, 100, "")]).len(), 2);
    }
}
