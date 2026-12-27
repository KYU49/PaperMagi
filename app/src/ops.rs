//! 画面からの操作。
//!
//! 引数の形は [`Op`]、結果の形は `web/app/src/api.ts` の `Ops` に書いてある。片方を変えたら、
//! もう片方も変える。Android版は `android/app/src/main/java/app/papermagi/Core.kt` から呼ぶ。

use crate::{App, Doc, page_size};
use papermagi_core::{
    Error, Result,
    annotations::{self, Reconciled},
    cache::{LabelSort, ListQuery, SortKey},
    citation::{self, ExportFormat},
    filename,
    form::Form,
    identifiers,
    library::{ImportAction, SyncReport},
    metadata,
    model::{
        Annotation, AnnotationKind, AnnotationSet, BROWSER_MODEL, Biblio, FileRole, Label,
        LabelSet, Mark, MarkSet, Translated, now,
    },
    pdf::sha256_hex,
    references,
    repository::layout,
    translate::{Field, Paragraph, Translation},
};
use papermagi_pdf::{
    OutlineItem, PageSize, TextChar, ViewRect,
    paragraphs::paragraphs,
    references as cited,
    search::{SearchOptions, compile},
    select,
};
use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// 前に書き込めなかった注釈を、開いたときに書き込むまでの時間（分）。
///
/// JSONだけが先に同期されて、PDFがまだ届いていないことがある。届く前に書き込むと、
/// 同期の競合になる。
const STALE_MINUTES: i64 = 10;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Sync,
    /// 開いてから最初の同期の進み具合。終わっていれば `null`。
    Loading,
    /// 同期フォルダのID。
    LibraryId,
    /// 件数、ラベル、マーク。
    State {
        #[serde(default)]
        label_sort: LabelSort,
    },
    List(ListQuery),
    Paper {
        id: Uuid,
    },

    SetMark {
        ids: Vec<Uuid>,
        mark: Uuid,
        on: bool,
    },
    SetReadLater {
        ids: Vec<Uuid>,
        on: bool,
    },
    SetMemo {
        id: Uuid,
        text: String,
    },
    AddLabel {
        ids: Vec<Uuid>,
        path: String,
    },
    RemoveLabel {
        id: Uuid,
        label: Uuid,
    },
    /// 下位のラベルも外す。
    LeaveLabel {
        ids: Vec<Uuid>,
        label: Uuid,
    },
    Trash {
        ids: Vec<Uuid>,
    },
    Restore {
        ids: Vec<Uuid>,
    },
    Purge {
        ids: Vec<Uuid>,
    },
    DeleteFile {
        id: Uuid,
        file: Uuid,
    },
    DeleteAttachment {
        id: Uuid,
        file: Uuid,
    },
    /// 補足のPDFを本文にし、今の本文を補足にする。
    MakeMain {
        id: Uuid,
        file: Uuid,
    },
    /// PDFを待っている注釈を、今のPDFに付ける。付けられなかった数を返す。
    AttachWaiting {
        id: Uuid,
    },
    DeleteWaiting {
        id: Uuid,
        note: String,
    },

    CreateLabel {
        parent: Option<Uuid>,
        name: String,
    },
    RenameLabel {
        id: Uuid,
        name: String,
    },
    DeleteLabel {
        id: Uuid,
    },
    MoveLabel {
        id: Uuid,
        parent: Option<Uuid>,
        before: Option<Uuid>,
    },
    UpdateMarks {
        rows: Vec<MarkRow>,
    },

    /// 重複したPDFの扱いを決める。`merge` は、書き足す論文。
    ResolveDuplicate {
        token: u32,
        choice: DuplicateChoice,
    },
    FillReferences {
        token: u32,
        fill: bool,
    },
    AddIdentifiers {
        text: String,
    },
    /// 公開されているPDFを探して追加する。
    FindPdfs {
        ids: Vec<Uuid>,
    },
    /// 重複していそうな論文の組。
    Duplicates,
    DuplicateChoices {
        ids: Vec<Uuid>,
    },
    /// `others` を `keep` に統合する。
    Merge {
        keep: Uuid,
        others: Vec<Uuid>,
    },
    /// 確かめなくてよい重複を、まとめて統合する。
    MergeCertain,
    /// `ids` と `others` は重複ではないと決める。
    KeepApart {
        ids: Vec<Uuid>,
        others: Vec<Uuid>,
    },
    /// 撤回されていないかを調べる。`more` なら、少し待ってからもう一度呼ぶ。
    CheckRetractions,

    Form {
        id: Uuid,
    },
    SaveForm {
        id: Uuid,
        form: Form,
    },
    /// `text` のDOIかPMIDから取得した内容で、`form` の空いていない項目も置き換える。保存はしない。
    FetchForm {
        form: Form,
        pmid: bool,
    },

    Styles,
    Cite {
        ids: Vec<Uuid>,
        style: String,
    },
    Export {
        ids: Vec<Uuid>,
        format: String,
    },

    Settings,
    /// ファイル名の書式を確かめ、`paper` を例にした名前を返す。
    CheckTemplate {
        template: String,
        paper: Option<Uuid>,
    },
    SetTemplate {
        template: String,
        rename: bool,
    },

    OpenPdf {
        paper: Uuid,
        file: Uuid,
    },
    ClosePdf {
        doc: u32,
    },
    /// 他のアプリや端末がPDFを変えていたら、開き直す。
    CheckPdf {
        doc: u32,
        digest: String,
        revision: Option<String>,
    },
    PutNote {
        paper: Uuid,
        note: Annotation,
    },
    WriteNotes {
        paper: Uuid,
        file: Uuid,
        /// 書き込んだPDFを開き直すか。閉じるときは `false`。
        reopen: bool,
    },
    SavePosition {
        paper: Uuid,
        file: Uuid,
        page: u32,
        y: f32,
        zoom: f32,
    },
    /// 文字のある場所（行ごと）。マウスの形を変えるのに使う。
    Lines {
        doc: u32,
        page: usize,
    },
    Caret {
        doc: u32,
        page: usize,
        x: f32,
        y: f32,
    },
    Select {
        doc: u32,
        page: usize,
        anchor: usize,
        x: f32,
        y: f32,
    },
    Word {
        doc: u32,
        page: usize,
        x: f32,
        y: f32,
    },
    Search {
        doc: u32,
        page: usize,
        query: String,
        case_sensitive: bool,
        regex: bool,
    },
    /// 目次の見出しの、ページの中での場所。
    Heading {
        doc: u32,
        title: String,
        page: usize,
        y: Option<f32>,
    },
    /// 引用文献の一覧。
    References {
        doc: u32,
    },
    /// 引用文献の1件が指す論文。
    Cited {
        text: String,
        /// 前に見つけた書誌情報。
        #[serde(default)]
        known: Option<Biblio>,
    },
    Translation {
        paper: Uuid,
    },
    /// 本文の段落。Web版で、ブラウザに内蔵された翻訳に渡す。
    Paragraphs {
        doc: u32,
    },
    /// 訳文を入れた段落を、[`Op::Translation`] の段落と同じ形にする。
    SplitParagraph {
        paragraph: Paragraph,
    },
    /// Web版で訳した本文。デスクトップ版で訳したものがあれば、保存しない。
    SaveTranslation {
        paper: Uuid,
        file: Uuid,
        paragraphs: Vec<Paragraph>,
    },
    /// Web版で訳した題名か抄録。
    SaveTranslated {
        field: Field,
        items: Vec<TranslatedItem>,
    },
}

#[derive(Deserialize)]
pub struct TranslatedItem {
    id: Uuid,
    /// 訳した原文。
    source: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DuplicateChoice {
    New,
    Merge { paper: Uuid },
    Skip,
}

#[derive(Deserialize)]
pub struct MarkRow {
    /// `None` は、これから追加するマーク。
    id: Option<Uuid>,
    /// 変えたときだけ入る。
    name: Option<String>,
    shape: String,
    color: String,
    deleted: bool,
}

fn to_json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| Error::Invalid(e.to_string()))
}

fn mark_name(m: &Mark) -> String {
    match (&m.name, m.builtin()) {
        (Some(n), _) => n.clone(),
        (None, Some(key)) => t!(format!("mark.{key}")).into_owned(),
        (None, None) => String::new(),
    }
}

/// 上から順に並べたラベル。
fn flatten(
    set: &LabelSet,
    order: &dyn Fn(&mut [&Label]),
    parent: Option<Uuid>,
    depth: usize,
    out: &mut Vec<Value>,
) {
    // 別々の端末での編集が重なって循環しても止まるようにする
    if depth > 20 {
        return;
    }
    let mut children = set.children(parent);
    order(&mut children);
    for l in children {
        out.push(json!({
            "id": l.id,
            "name": l.name,
            "parent": parent,
            "depth": depth,
            "path": set.path(l.id),
            "descendants": set.descendants(l.id),
        }));
        flatten(set, order, Some(l.id), depth + 1, out);
    }
}

fn rect_list(rects: &[ViewRect]) -> Value {
    let one = |r: &ViewRect| json!([r.x, r.y, r.width, r.height]);
    rects.iter().map(one).collect()
}

fn selection(chars: &[papermagi_pdf::TextChar], range: std::ops::Range<usize>) -> Value {
    let s = select::select(chars, range);
    json!({ "text": s.text, "rects": rect_list(&s.rects) })
}

impl App {
    pub(crate) async fn perform(&self, op: Op) -> Result<Value> {
        let lib = &self.library;
        Ok(match op {
            Op::Sync => {
                let r: SyncReport = lib.sync().await?;
                json!({
                    "changed": r.updated + r.removed + r.conflicts_resolved > 0,
                    "error": r.errors.first().map(ToString::to_string),
                })
            }
            Op::Loading => json!(lib.loading()),
            Op::LibraryId => json!(lib.repository().open_library().await?.library_id),
            Op::State { label_sort } => {
                let labels = lib.repository().labels().await?;
                let marks: MarkSet = lib.repository().marks().await?;
                let counts = lib.counts()?;
                let order = |l: &mut [&Label]| counts.sort_labels(l, label_sort);
                let mut tree = vec![];
                flatten(&labels, &order, None, 0, &mut tree);
                let mark = |m: &Mark| {
                    let name = mark_name(m);
                    json!({ "id": m.id, "name": name, "shape": m.shape, "color": m.color })
                };
                json!({
                    "counts": counts,
                    "labels": tree,
                    "marks": marks.active().into_iter().map(mark).collect::<Vec<_>>(),
                })
            }
            Op::List(query) => {
                let query = ListQuery {
                    // 検索語がなければ、関連の強さでは並べられない
                    sort: match query.sort {
                        SortKey::Relevance if query.search.trim().is_empty() => SortKey::AddedAt,
                        s => s,
                    },
                    ..query
                };
                to_json(lib.list(&query)?)?
            }
            Op::Paper { id } => {
                let repo = lib.repository();
                let (paper, notes) = (lib.paper(id).await?, repo.annotations(id).await?);
                json!({
                    "title_ja": paper.translated_title(),
                    "abstract_ja": paper.translated_abstract(),
                    "paper": to_json(paper)?,
                    "notes": to_json(notes.annotations)?,
                })
            }

            Op::SetMark { ids, mark, on } => {
                for id in ids {
                    lib.set_mark(id, mark, on).await?;
                }
                Value::Null
            }
            Op::SetReadLater { ids, on } => {
                for id in ids {
                    lib.set_read_later(id, on).await?;
                }
                Value::Null
            }
            Op::SetMemo { id, text } => {
                lib.set_memo(id, &text).await?;
                Value::Null
            }
            Op::AddLabel { ids, path } => {
                for id in ids {
                    lib.add_label(id, &path).await?;
                }
                Value::Null
            }
            Op::RemoveLabel { id, label } => {
                lib.remove_label(id, label).await?;
                Value::Null
            }
            Op::LeaveLabel { ids, label } => {
                for id in ids {
                    lib.leave_label(id, label).await?;
                }
                Value::Null
            }
            Op::Trash { ids } => {
                for id in ids {
                    lib.trash(id).await?;
                }
                Value::Null
            }
            Op::Restore { ids } => {
                for id in ids {
                    lib.restore(id).await?;
                }
                Value::Null
            }
            Op::Purge { ids } => {
                for id in ids {
                    lib.purge(id).await?;
                }
                Value::Null
            }
            Op::DeleteFile { id, file } => {
                lib.trash_file(id, file).await?;
                Value::Null
            }
            Op::DeleteAttachment { id, file } => {
                lib.trash_attachment(id, file).await?;
                Value::Null
            }
            Op::MakeMain { id, file } => {
                lib.make_main(id, file).await?;
                Value::Null
            }
            Op::AttachWaiting { id } => json!(lib.attach_waiting(id).await?),
            Op::DeleteWaiting { id, note } => {
                lib.delete_waiting(id, &note).await?;
                Value::Null
            }

            Op::CreateLabel { parent, name } => json!(lib.create_label(parent, &name).await?),
            Op::RenameLabel { id, name } => {
                lib.rename_label(id, &name).await?;
                Value::Null
            }
            Op::DeleteLabel { id } => {
                lib.delete_label(id).await?;
                Value::Null
            }
            Op::MoveLabel { id, parent, before } => {
                lib.move_label(id, parent, before).await?;
                Value::Null
            }
            Op::UpdateMarks { rows } => {
                lib.update_marks(|set| update_marks(set, rows)).await?;
                Value::Null
            }

            Op::ResolveDuplicate { token, choice } => self.resolve(token, choice).await?,
            Op::FillReferences { token, fill } => {
                let list = self.state().fillable.remove(&token);
                match list.filter(|_| fill) {
                    Some(list) => json!(lib.fill_references(list).await?),
                    None => json!(0),
                }
            }
            Op::AddIdentifiers { text } => self.add_identifiers(&text).await,
            Op::FindPdfs { ids } => {
                let r = lib.find_open_pdfs(&*self.http, &ids).await?;
                json!({ "text": r.summary(), "failed": r.error.is_some(), "links": to_json(r.links)? })
            }
            Op::Duplicates => to_json(lib.duplicate_groups()?)?,
            Op::DuplicateChoices { ids } => to_json(lib.duplicate_choices(&ids).await?)?,
            Op::Merge { keep, others } => {
                for id in others {
                    lib.merge_papers(keep, id).await?;
                }
                Value::Null
            }
            Op::MergeCertain => {
                let (done, error) = lib.merge_certain().await?;
                json!({ "n": done.len(), "error": error.map(|e| e.to_string()) })
            }
            Op::KeepApart { ids, others } => {
                lib.mark_distinct(&ids, &others).await?;
                Value::Null
            }
            Op::CheckRetractions => to_json(lib.check_retractions(&*self.http).await?)?,

            Op::Form { id } => {
                let paper = lib.repository().paper(id).await?;
                to_json(Form::from(&paper.biblio))?
            }
            Op::SaveForm { id, form } => {
                form.apply(&mut Default::default())?;
                // PDFの名前も、書誌情報に合わせて変わる
                lib.update_paper(id, |p| drop(form.apply(&mut p.biblio)))
                    .await?;
                Value::Null
            }
            Op::FetchForm { form, pmid } => {
                let (text, invalid) = if pmid {
                    (&form.pmid, t!("error.form_pmid"))
                } else {
                    (&form.doi, t!("error.form_doi"))
                };
                let id =
                    identifiers::parse(text).ok_or_else(|| Error::Invalid(invalid.into_owned()))?;
                let mut found = metadata::fetch(&*self.http, &id).await?;
                // 取得できなかった項目は、今の入力を残す
                let mut current = Default::default();
                if form.apply(&mut current).is_ok() {
                    found.fill_from(&current);
                }
                to_json(Form::from(&found))?
            }

            Op::Styles => to_json(lib.styles().await?)?,
            Op::Cite { ids, style } => {
                let papers = lib.papers(&ids).await?;
                let f = lib.cite(&papers, &style).await?;
                let plain = citation::plain(&f.citation);
                // 引用が番号で書かれているか。著者名と年で書く書式もある
                let numeric = !plain.chars().any(char::is_alphabetic);
                json!({
                    "numeric": numeric,
                    "citation": {
                        "plain": plain,
                        "html": citation::html(&f.citation),
                        "markdown": citation::markdown(&f.citation),
                    },
                    "references": {
                        "plain": f.entries_plain(),
                        "html": f.entries_html(),
                        "markdown": f.entries_markdown(),
                    },
                })
            }
            Op::Export { ids, format } => {
                let papers = lib.papers(&ids).await?;
                let format = ExportFormat::ALL.into_iter().find(|f| f.name() == format);
                let format = format.ok_or_else(|| Error::Invalid("format".into()))?;
                json!({
                    "text": citation::export(&papers.iter().collect::<Vec<_>>(), format),
                    "extension": format.extension(),
                })
            }

            Op::Settings => {
                let settings = lib.repository().settings().await?;
                let presets: Vec<_> = filename::PRESETS.iter().map(|(_, t)| *t).collect();
                json!({ "template": settings.pdf_filename_template, "presets": presets })
            }
            Op::CheckTemplate { template, paper } => {
                let template = match filename::resolve_template(&template) {
                    Ok(t) => t,
                    Err(e) => return Ok(json!({ "error": e.to_string() })),
                };
                let name = match paper {
                    Some(id) => {
                        let paper = lib.repository().paper(id).await?;
                        let stem = filename::stem(&template, &paper.biblio, FileRole::Main);
                        let path = stem.and_then(|s| layout::pdf(&s));
                        path.ok().map(|p| p.file_name().to_owned())
                    }
                    None => None,
                };
                json!({ "name": name })
            }
            Op::SetTemplate { template, rename } => {
                lib.set_filename_template(template.trim()).await?;
                if !rename {
                    return Ok(Value::Null);
                }
                let (done, errors) = lib.rename_all_pdfs(false).await?;
                let first = errors.first().map(ToString::to_string);
                json!({ "done": done.len(), "failed": errors.len(), "error": first })
            }

            Op::OpenPdf { paper, file } => self.open_pdf(paper, file).await?,
            Op::ClosePdf { doc } => {
                self.close(doc);
                Value::Null
            }
            Op::CheckPdf {
                doc,
                digest,
                revision,
            } => self.check_pdf(doc, &digest, revision).await?,
            Op::PutNote { paper, note } => {
                let save = |set: &mut AnnotationSet| {
                    match set.annotations.iter_mut().find(|x| x.id == note.id) {
                        // 保存の順番が入れ替わっても、新しい方を残す
                        Some(x) if x.updated_at < note.updated_at => *x = note,
                        Some(_) => {}
                        None => set.annotations.push(note),
                    }
                };
                to_json(lib.edit_annotations(paper, save).await?.annotations)?
            }
            Op::WriteNotes {
                paper,
                file,
                reopen,
            } => match lib.write_annotations(paper, file).await {
                Ok(Some((data, _))) if reopen => self.opened(paper, file, &data).await?,
                Ok(_) => Value::Null,
                // このPDFには書き込めない。注釈はJSONにだけ残す
                Err(Error::Pdf(e)) => json!({ "refused": e }),
                Err(e) => return Err(e),
            },
            Op::SavePosition {
                paper,
                file,
                page,
                y,
                zoom,
            } => {
                lib.save_position(paper, file, page, y, zoom).await?;
                Value::Null
            }

            Op::Lines { doc, page } => {
                let chars = self.chars(doc, page).await?;
                rect_list(&select::select(&chars, 0..chars.len()).rects)
            }
            Op::Caret { doc, page, x, y } => {
                let chars = self.chars(doc, page).await?;
                json!(select::caret(&chars, x, y))
            }
            Op::Select {
                doc,
                page,
                anchor,
                x,
                y,
            } => {
                let chars = self.chars(doc, page).await?;
                match select::caret(&chars, x, y) {
                    Some(at) => selection(&chars, anchor.min(at)..anchor.max(at)),
                    None => Value::Null,
                }
            }
            Op::Word { doc, page, x, y } => {
                let chars = self.chars(doc, page).await?;
                let word = select::word(&chars, x, y).filter(|_| select::over_text(&chars, x, y));
                word.map_or(Value::Null, |range| selection(&chars, range))
            }
            Op::Search {
                doc,
                page,
                query,
                case_sensitive,
                regex,
            } => {
                let options = SearchOptions {
                    case_sensitive,
                    regex,
                };
                let pattern = compile(&query, options).map_err(Error::Invalid)?;
                let text = self.text(doc, page).await?;
                text.find(&pattern).iter().map(|r| rect_list(r)).collect()
            }
            Op::Heading {
                doc,
                title,
                page,
                y,
            } => {
                let chars = self.chars(doc, page).await?;
                let item = OutlineItem {
                    title,
                    page: Some(page),
                    depth: 0,
                    y,
                };
                let found = cited::heading(&chars, &item);
                rect_list(&found.into_iter().collect::<Vec<_>>())
            }
            Op::Cited { text, known } => {
                let found = lib.find_cited(&*self.http, &text, known).await?;
                let has_pdf = |p: &papermagi_core::model::Paper| p.active_files().next().is_some();
                json!({
                    "biblio": found.biblio,
                    "url": found.url(),
                    "paper": found.paper.as_ref().map(|p| p.id),
                    "has_pdf": found.paper.as_deref().is_some_and(has_pdf),
                    "abstract_ja": found.paper.as_ref().and_then(|p| p.translated_abstract()),
                })
            }
            Op::References { doc } => {
                let found = cited::references(&self.pages(doc).await?);
                let one = |r: &cited::Reference| {
                    json!({
                        "label": r.label, "text": r.text,
                        "search_url": papermagi_core::cited::search_url(&r.text),
                    })
                };
                found.iter().map(one).collect()
            }
            Op::Translation { paper } => {
                // 読めないときは、訳文がないのと同じ表示にする
                let found = Translation::load(lib.repository(), paper).await;
                match found.ok().flatten() {
                    Some(t) => translation(&t),
                    None => Value::Null,
                }
            }
            Op::Paragraphs { doc } => to_json(paragraphs(&self.pages(doc).await?))?,
            Op::SplitParagraph { paragraph } => split(&paragraph),
            Op::SaveTranslation {
                paper,
                file,
                paragraphs,
            } => {
                // 訳している間に削除された論文の訳文を残さない
                lib.paper(paper).await?;
                let t = Translation::new(paper, file, BROWSER_MODEL, paragraphs);
                json!(t.save_draft(lib.repository()).await?)
            }
            Op::SaveTranslated { field, items } => {
                if field == Field::Title {
                    let new = |i: TranslatedItem| {
                        (i.id, Translated::new(&i.source, &i.text, BROWSER_MODEL))
                    };
                    lib.set_translated_titles(items.into_iter().map(new).collect())
                        .await?;
                } else {
                    for i in items {
                        lib.set_translated(i.id, field, &i.source, &i.text, BROWSER_MODEL)
                            .await?;
                    }
                }
                Value::Null
            }
        })
    }

    /// 全てのページの大きさと文字。
    async fn pages(&self, doc: u32) -> Result<Vec<(PageSize, Vec<TextChar>)>> {
        let sizes = self.doc(doc, |d| d.pages.clone())?;
        let mut pages = vec![];
        for (i, size) in sizes.iter().enumerate() {
            let chars = self.chars(doc, i).await?;
            pages.push((page_size(size), chars.to_vec()));
        }
        Ok(pages)
    }

    // ---- 取り込み ----

    pub(crate) async fn import_file(&self, name: &str, data: Vec<u8>) -> Result<Value> {
        let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
        let mut known = references::EXTENSIONS.iter();
        if known.any(|x| extension.eq_ignore_ascii_case(x)) {
            let r = self.library.import_references(&data, None).await?;
            let item = |k: &papermagi_core::library::KnownReference| {
                let fields = k.fields.join(&t!("references.separator"));
                json!({ "title": k.title, "fields": fields })
            };
            let items: Vec<_> = r.fillable.iter().map(item).collect();
            let fillable = (!items.is_empty()).then(|| {
                let mut state = self.state();
                let token = state.number();
                state.fillable.insert(token, r.fillable);
                json!({ "token": token, "items": items })
            });
            return Ok(json!({
                "added": r.added,
                "known": r.known,
                "problems": r.problems,
                "fillable": fillable,
            }));
        }
        let c = self
            .library
            .prepare_import(data, name, Some(&*self.http))
            .await?;
        let problem = c
            .metadata_error
            .as_ref()
            .map(|e| t!("import.no_metadata", file = name, detail = e));
        let problems: Vec<_> = problem.into_iter().collect();
        let Some(d) = c.duplicates.first() else {
            self.library
                .commit_import(c, ImportAction::CreateNew)
                .await?;
            return Ok(json!({ "added": 1, "known": 0, "problems": problems }));
        };
        let mut duplicate = json!({
            "file": name,
            "paper": d.paper_id,
            "title": d.title,
            "in_trash": d.in_trash,
            "has_main": d.has_main,
        });
        let mut state = self.state();
        let token = state.number();
        duplicate["token"] = json!(token);
        state.duplicates.insert(token, c);
        Ok(json!({ "added": 0, "known": 0, "problems": problems, "duplicate": duplicate }))
    }

    /// PDFを追加したら `true`。中身が同じPDFは、二重に保存しない。
    async fn resolve(&self, token: u32, choice: DuplicateChoice) -> Result<Value> {
        let c = self.state().duplicates.remove(&token);
        let c = c.ok_or_else(|| Error::NotFound(token.to_string()))?;
        let (action, before) = match choice {
            DuplicateChoice::Skip => return Ok(json!(true)),
            DuplicateChoice::New => (ImportAction::CreateNew, 0),
            DuplicateChoice::Merge { paper: paper_id } => {
                let paper = self.library.repository().paper(paper_id).await?;
                (ImportAction::MergeInto { paper_id }, paper.files.len())
            }
        };
        let paper = self.library.commit_import(c, action).await?;
        Ok(json!(paper.files.len() > before))
    }

    async fn add_identifiers(&self, text: &str) -> Value {
        let (mut added, mut known, mut problems) = (0, 0, vec![]);
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some(id) = identifiers::parse(line) else {
                problems.push(t!("import.not_identifier", text = line).into_owned());
                continue;
            };
            match self.library.add_by_identifier(&*self.http, &id).await {
                Ok(Ok(_)) => added += 1,
                Ok(Err(_)) => known += 1,
                Err(e) => problems.push(format!("{line}: {e}")),
            }
        }
        json!({ "added": added, "known": known, "problems": problems })
    }

    // ---- PDF ----

    async fn open_pdf(&self, paper: Uuid, file: Uuid) -> Result<Value> {
        let entry = self.library.repository().paper(paper).await?;
        let entry = entry.files.iter().find(|f| f.id == file);
        let entry = entry.ok_or_else(|| Error::NotFound(file.to_string()))?;
        let (data, _) = self.library.read_pdf(entry).await?;
        let mut out = self.opened(paper, file, &data).await?;
        let state = self.library.repository().reading_state(paper).await;
        let positions = state.ok().flatten().map(|s| s.positions);
        let position = positions
            .into_iter()
            .flatten()
            .find(|p| p.file_id == file)
            .map(|p| json!({ "page": p.page, "y": p.y, "zoom": p.zoom }));
        out["position"] = json!(position);
        Ok(out)
    }

    /// PDFを開き、注釈をJSONと突き合わせた結果。
    async fn opened(&self, paper: Uuid, file: Uuid, data: &[u8]) -> Result<Value> {
        let (handle, pages) = self.reader.open(data).await?;
        let number = {
            let mut state = self.state();
            let number = state.number();
            let doc = Doc {
                handle,
                paper,
                file,
                pages: pages.clone(),
                chars: HashMap::new(),
                texts: HashMap::new(),
            };
            state.docs.insert(number, doc);
            number
        };
        let notes = self.notes(number, data).await;
        let (set, result) = notes.inspect_err(|_| self.close(number))?;
        let drawn = drawn(&set, &result);
        let pending = result.pending_since;
        Ok(json!({
            "doc": number,
            "handle": handle,
            "pages": pages,
            "digest": sha256_hex(data),
            "notes": to_json(set.annotations)?,
            "drawn": drawn,
            "pending": pending.is_some_and(|t| (now() - t).num_minutes() >= STALE_MINUTES),
        }))
    }

    async fn notes(&self, doc: u32, data: &[u8]) -> Result<(AnnotationSet, Reconciled)> {
        let (paper, file, pages) = self.doc(doc, |d| (d.paper, d.file, d.pages.clone()))?;
        let (mut set, result) = match self.library.open_annotations(paper, file, data).await {
            Ok(r) => r,
            // 解析できないPDFでは、JSONの注釈だけを出す
            Err(_) => {
                let set = self.library.repository().annotations(paper).await?;
                return Ok((set, Reconciled::default()));
            }
        };
        // 他のアプリで付けたハイライトには、選んだ文が入っていない
        let mut texts = HashMap::new();
        for a in set.annotations.iter().filter(|a| a.file_id == file) {
            let page = (a.page.max(1) - 1) as usize;
            if let AnnotationKind::Highlight { quads, text } = &a.kind
                && text.is_empty()
                && a.deleted_at.is_none()
                && let Some(size) = pages.get(page).map(page_size)
                && let Ok(chars) = self.chars(doc, page).await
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
            let filled = self.library.edit_annotations(paper, fill).await;
            set = filled.unwrap_or(set);
        }
        Ok((set, result))
    }

    async fn check_pdf(&self, doc: u32, digest: &str, checked: Option<String>) -> Result<Value> {
        let (paper, file) = self.doc(doc, |d| (d.paper, d.file))?;
        let entry = self.library.repository().paper(paper).await?;
        let Some(entry) = entry.active_files().find(|f| f.id == file) else {
            return Ok(Value::Null);
        };
        let revision = self.library.pdf_revision(entry).await?;
        if revision.is_none() || revision == checked {
            return Ok(Value::Null);
        }
        let (data, _) = self.library.read_pdf(entry).await?;
        if sha256_hex(&data) == digest {
            return Ok(json!({ "revision": revision }));
        }
        let opened = self.opened(paper, file, &data).await?;
        Ok(json!({ "revision": revision, "opened": opened }))
    }
}

/// PDFの画像にすでに描かれている注釈と、その色。JSONと場所が違うものは入れない。
fn drawn(set: &AnnotationSet, result: &Reconciled) -> Value {
    let mut out = serde_json::Map::new();
    for a in &set.annotations {
        if let Some((kind, color)) = result.in_pdf.get(&a.id)
            && annotations::same_place(&a.kind, kind)
        {
            out.insert(a.id.clone(), json!(color));
        }
    }
    Value::Object(out)
}

fn update_marks(set: &mut MarkSet, rows: Vec<MarkRow>) {
    for r in rows {
        match r.id {
            Some(id) => set.edit(id, |m| {
                if r.deleted {
                    m.deleted_at = Some(now());
                    return;
                }
                m.shape = r.shape;
                m.color = r.color;
                if r.name.is_some() {
                    m.name = r.name;
                }
            }),
            None if r.deleted => {}
            None => {
                let name = r.name.unwrap_or_else(|| t!("mark.new").into_owned());
                set.add(&name, &r.shape, &r.color);
            }
        }
    }
}

/// 訳文を、段落の部分ごとに分けた形にする。
fn translation(t: &Translation) -> Value {
    let paragraphs: Vec<_> = t.paragraphs.iter().map(split).collect();
    json!({ "file": t.file_id, "paragraphs": paragraphs })
}

fn split(p: &Paragraph) -> Value {
    let parts = p
        .split()
        .into_iter()
        .map(|(part, text)| json!({ "page": part.page, "rect": part.rect, "text": text }));
    json!({
        "size": p.size,
        "source": p.source,
        "text": p.text,
        "parts": parts.collect::<Vec<_>>(),
    })
}
