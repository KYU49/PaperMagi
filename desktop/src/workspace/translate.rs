//! 本文、題名、抄録の翻訳。本文は1件ずつ、見ているページから訳し、終わったら `llama-server` を止める。

use super::*;
use crate::llama::{self, Llama};
use papermagi_core::{
    chat::Server,
    download::Family,
    model::{FileRole, Translated},
    translate::{self, Field, Paragraph, Translation, Translator},
};
use papermagi_pdf::paragraphs::paragraphs;
use std::{collections::VecDeque, sync::Mutex, time::Instant};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// 1段落ずつ訳すので、短くてよい。
const CONTEXT: u32 = 8192;

/// 題名の訳文をためておく数と時間。1件ずつ保存すると、ディスクと同期の負担が大きい。
const TITLES_AT_ONCE: usize = 100;
const TITLES_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq)]
enum Kind {
    Body {
        /// 訳文があっても訳し直す。
        again: bool,
    },
    Field(Field),
    /// 引用文献の抄録の原文。取り込んでいない論文なので、訳文は保存しない。
    Cited(Arc<str>),
}

const TITLE: Kind = Kind::Field(Field::Title);
const ABSTRACT: Kind = Kind::Field(Field::Abstract);

#[derive(Clone)]
pub(super) struct Job {
    /// 引用文献の抄録では、それを引用している論文。
    paper: Uuid,
    kind: Kind,
    /// 利用者が頼んだものではない翻訳。訳すものがなくても知らせない。
    auto: bool,
    /// Web版の仮の訳文を訳し直す。終わるまでは、前の訳文を出しておく。
    redo: bool,
}

impl Job {
    fn redo(paper: Uuid, kind: Kind) -> Self {
        Self {
            paper,
            kind,
            auto: true,
            redo: true,
        }
    }

    pub(super) fn is_title(&self) -> bool {
        self.kind == TITLE
    }

    fn is_body(&self) -> bool {
        matches!(self.kind, Kind::Body { .. })
    }

    /// 抄録か。すぐに読みたいものなので、先に訳す。
    fn is_abstract(&self) -> bool {
        matches!(self.kind, ABSTRACT | Kind::Cited(_))
    }
}

/// 画面に出す抄録。
pub(crate) struct Abstract {
    pub text: SharedString,
    /// 翻訳や、原文との切り替えのボタン。日本語の抄録では `None`。
    pub action: Option<SharedString>,
    pub translated: bool,
    /// 訳文を出しているか。
    pub shown: bool,
    pub waiting: bool,
}

impl Abstract {
    /// 見出しの右端に置く、訳文と原文を切り替えるボタン。
    pub fn button(
        &self,
        id: &'static str,
        cx: &App,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Option<Stateful<Div>> {
        let label = self.action.clone()?;
        Some(if self.waiting {
            let muted = cx.theme().muted_foreground;
            div().id(id).text_xs().text_color(muted).child(label)
        } else {
            ui::toggle_button(id, "languages", self.shown, label, cx).on_click(click)
        })
    }
}

type Queue = Arc<Mutex<VecDeque<Job>>>;

/// 訳したが、まだ保存していない題名。
type Titles = Arc<Mutex<Vec<(Uuid, Translated)>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

async fn save_titles(s: &Session, titles: &Titles) -> Result<(), String> {
    let list = std::mem::take(&mut *lock(titles));
    let saved = s.library.set_translated_titles(list).await;
    saved.map_err(|e| e.to_string())
}

enum Event {
    /// 開いている論文と、見ているページ（1から）を尋ねる。
    Where(oneshot::Sender<Option<(Uuid, u32)>>),
    Started(Job, Uuid, Vec<Paragraph>),
    Text(usize, String),
    Finished(Job, Result<(), String>),
    /// 題名か抄録の訳文。訳すものがなければ `None`。
    Field(Job, Result<Option<String>, String>),
}

struct Current {
    paper: Uuid,
    /// 段落ごとの原文の長さ。
    lengths: Vec<usize>,
    /// 訳した段落の、原文の長さの合計。
    done: usize,
    redo: bool,
}

#[derive(Default)]
pub(super) struct Jobs {
    queue: Queue,
    unsaved: Titles,
    current: Option<Current>,
    /// 必要なファイルを探している間も `true`。
    active: bool,
    running: Option<Running>,
    /// 頼まれた題名のうち、終わった数と全部の数。
    titles: (usize, usize),
    /// 一度頼んだ題名。訳せなかったものを、何度も訳し直さないようにする。
    asked: HashSet<Uuid>,
    /// Web版の訳文がないかを確かめた論文。中止した後に、タブを移るだけで始めないようにする。
    checked: HashSet<Uuid>,
    /// 抄録の訳を待っている論文。
    abstracts: HashSet<Uuid>,
    /// 引用文献の抄録の、原文と訳文。待っている間は `None`。
    cited: HashMap<Arc<str>, Option<SharedString>>,
}

impl Jobs {
    /// 論文の進み具合（%）。訳していなければ `None`。
    pub(super) fn progress(&self, paper: Uuid) -> Option<usize> {
        if let Some(c) = self.current.as_ref().filter(|c| c.paper == paper) {
            return Some(c.done * 100 / c.lengths.iter().sum::<usize>().max(1));
        }
        self.waiting(paper).then_some(0)
    }

    /// 論文を閉じたとき。次に開いたら、Web版の訳文がないかを確かめ直す。
    pub(super) fn closed(&mut self, paper: Uuid) {
        self.checked.remove(&paper);
    }

    /// 前の訳文を出したまま、訳し直しているか。
    fn redoing(&self, paper: Uuid) -> bool {
        match self.current.as_ref().filter(|c| c.paper == paper) {
            Some(c) => c.redo,
            None => {
                let ours = |j: &Job| j.redo && j.is_body() && j.paper == paper;
                self.lock().iter().any(ours)
            }
        }
    }

    /// 題名の訳が、待っているか、保存する前か。
    fn has_title(&self, paper: Uuid) -> bool {
        let waiting = |j: &Job| j.paper == paper && j.kind == TITLE;
        self.lock().iter().any(waiting) || lock(&self.unsaved).iter().any(|t| t.0 == paper)
    }

    fn waiting(&self, paper: Uuid) -> bool {
        self.active && self.lock().iter().any(|j| j.is_body() && j.paper == paper)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Job>> {
        lock(&self.queue)
    }

    /// まだ保存していない訳文を、一覧に入れる。
    pub(super) fn fill_titles(&self, rows: &mut [PaperRow]) {
        let unsaved = lock(&self.unsaved);
        for (id, title) in unsaved.iter() {
            if let Some(r) = rows.iter_mut().find(|r| r.id == *id) {
                r.title_ja = title.of(&r.title).map(str::to_owned);
            }
        }
    }

    /// 左の欄に出す、進み具合。
    fn summary(&self) -> Option<SharedString> {
        if !self.active {
            return None;
        }
        let bodies = self.lock().iter().filter(|j| j.is_body()).count();
        if self.current.is_none() && bodies == 0 && self.titles.1 > 0 {
            let (done, n) = self.titles;
            return Some(tr!("translate.titles_running", i = done, n = n));
        }
        let percent = self.current.as_ref().and_then(|c| self.progress(c.paper));
        let percent = percent.unwrap_or(0);
        Some(if bodies > 0 {
            tr!("translate.waiting", percent = percent, n = bodies)
        } else {
            tr!("translate.running", percent = percent)
        })
    }
}

/// 訳すPDFと段落。訳文がすでにあれば `None`。
async fn prepare(
    s: &Session,
    paper: Uuid,
    again: bool,
) -> Result<Option<(Uuid, Vec<Paragraph>)>, String> {
    let error = |e: papermagi_core::Error| e.to_string();
    let repo = s.library.repository();
    let paper = repo.paper(paper).await.map_err(error)?;
    let file = paper.active_files().find(|f| f.role == FileRole::Main);
    let file = file.ok_or_else(|| t!("reader.no_pdf").into_owned())?;
    // 読めないときは、同期の途中かもしれないので、訳し直して上書きしない
    let old = Translation::load(repo, paper.id).await.map_err(error)?;
    if old.is_some_and(|t| t.file_id == file.id && !again) {
        return Ok(None);
    }
    let engine = s.pdf.as_ref();
    let engine = engine.ok_or_else(|| t!("reader.no_pdfium").into_owned())?;
    let (data, _) = s.library.read_pdf(file).await.map_err(error)?;
    let doc = engine.open(data).await.map_err(|e| e.to_string())?;
    let mut pages = vec![];
    for (i, size) in doc.info.pages.iter().enumerate() {
        let chars = doc.text(i).await.map_err(|e| e.to_string())?;
        pages.push((*size, chars));
    }
    let list = paragraphs(&pages);
    if list.is_empty() {
        return Err(t!("translate.no_text").into_owned());
    }
    Ok(Some((file.id, list)))
}

/// 開いている論文と、見ているページ。
async fn looking_at(tx: &UnboundedSender<Event>) -> Option<(Uuid, u32)> {
    let (reply, answer) = oneshot::channel();
    let _ = tx.send(Event::Where(reply));
    answer.await.ok().flatten()
}

/// 次に訳すもの。待たせている抄録、本文、題名の順。本文は、開いている論文を先にする。
async fn next(queue: &Queue, tx: &UnboundedSender<Event>) -> Option<Job> {
    let open = looking_at(tx).await.map(|x| x.0);
    let mut queue = lock(queue);
    let find = |f: &dyn Fn(&Job) -> bool| queue.iter().position(f);
    let i = find(&Job::is_abstract)
        .or_else(|| find(&|j| j.is_body() && Some(j.paper) == open))
        .or_else(|| find(&|j| j.is_body()));
    queue.remove(i.unwrap_or(0))
}

fn next_abstract(queue: &Queue) -> Option<Job> {
    let mut queue = lock(queue);
    let i = queue.iter().position(Job::is_abstract)?;
    queue.remove(i)
}

/// 題名か抄録のうち、まだ訳していない外国語の原文。
async fn untranslated(s: &Session, job: &Job) -> Result<Option<String>, String> {
    let f = match &job.kind {
        Kind::Field(f) => *f,
        Kind::Cited(source) => return Ok(Some(source.to_string())),
        Kind::Body { .. } => return Ok(None),
    };
    let paper = s.library.paper(job.paper).await;
    let paper = paper.map_err(|e| e.to_string())?;
    let source = f.source(&paper).filter(|t| translate::is_foreign(t));
    let source = source.filter(|_| job.redo || f.translated(&paper).is_none());
    Ok(source.map(str::to_owned))
}

/// 翻訳に使うモデル。
struct Model {
    titles: Titles,
    server: Server,
    family: Family,
    name: String,
}

impl Model {
    /// 題名か抄録を訳して保存する。モデルが使えないときだけ失敗を返す。
    async fn field(
        &self,
        s: &Session,
        job: Job,
        source: &str,
        tx: &UnboundedSender<Event>,
    ) -> Result<(), String> {
        let mut translator = Translator::new(self.server.clone(), self.family);
        let mut lines = vec![];
        for line in source.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let text = translator.translate(line).await;
            lines.push(text.map_err(|e| e.to_string())?);
        }
        let result = if lines.is_empty() || lines.iter().any(String::is_empty) {
            Err(t!("translate.failed").into_owned())
        } else {
            let text = lines.join("\n");
            match job.kind {
                TITLE => {
                    let title = Translated::new(source, &text, &self.name);
                    lock(&self.titles).push((job.paper, title));
                    Ok(Some(text))
                }
                Kind::Field(f) => {
                    let saved = s
                        .library
                        .set_translated(job.paper, f, source, &text, &self.name);
                    let saved = saved.await.map_err(|e| e.to_string());
                    saved.map(|saved| saved.then_some(text))
                }
                Kind::Cited(_) | Kind::Body { .. } => Ok(Some(text)),
            }
        };
        let _ = tx.send(Event::Field(job, result));
        Ok(())
    }
}

/// 待っているものがなくなるまで訳す。モデルが使えないときだけ失敗を返す。
async fn work(
    s: Arc<Session>,
    (program, model, family): (PathBuf, PathBuf, Family),
    queue: Queue,
    titles: Titles,
    tx: UnboundedSender<Event>,
) -> Result<(), String> {
    let mut saved_at = Instant::now();
    let mut llama = None;
    let name = model.file_stem().unwrap_or_default().to_string_lossy();
    while let Some(job) = next(&queue, &tx).await {
        let full = lock(&titles).len() >= TITLES_AT_ONCE || saved_at.elapsed() > TITLES_INTERVAL;
        if full || !job.is_title() {
            save_titles(&s, &titles).await?;
            saved_at = Instant::now();
        }
        // 訳すものがあると分かるまで、モデルを読み込まない
        let (body, field) = match job.kind {
            Kind::Body { again } => match prepare(&s, job.paper, again).await {
                Ok(Some(found)) => (Some(found), None),
                other => {
                    let _ = tx.send(Event::Finished(job, other.map(drop)));
                    continue;
                }
            },
            _ => match untranslated(&s, &job).await {
                Ok(Some(source)) => (None, Some(source)),
                other => {
                    let _ = tx.send(Event::Field(job, other.map(|_| None)));
                    continue;
                }
            },
        };
        if let Some((file, list)) = &body {
            let _ = tx.send(Event::Started(job.clone(), *file, list.clone()));
        }
        let running = match llama.take() {
            Some(l) => l,
            None => Llama::start(&program, &model, CONTEXT).await?,
        };
        let model = Model {
            server: running.server.clone(),
            family,
            titles: titles.clone(),
            name: name.to_string(),
        };
        llama = Some(running);
        let Some((file, mut list)) = body else {
            if let Some(source) = field {
                model.field(&s, job, &source, &tx).await?;
            }
            continue;
        };
        let mut translator = Translator::new(model.server.clone(), family);
        let mut done = vec![false; list.len()];
        let mut page = 1;
        loop {
            // 本文は時間がかかるので、抄録を頼まれたら先に訳す
            while let Some(j) = next_abstract(&queue) {
                match untranslated(&s, &j).await {
                    Ok(Some(source)) => {
                        model.field(&s, j, &source, &tx).await?;
                    }
                    other => {
                        let _ = tx.send(Event::Field(j, other.map(|_| None)));
                    }
                }
            }
            // ほかの論文を見ている間は、最後に見ていたページから続ける
            if let Some((_, p)) = looking_at(&tx).await.filter(|x| x.0 == job.paper) {
                page = p;
            }
            let Some(i) = translate::next(&list, &done, page) else {
                break;
            };
            let text = translator.translate(&list[i].source).await;
            list[i].text = text.map_err(|e| e.to_string())?;
            done[i] = true;
            let _ = tx.send(Event::Text(i, list[i].text.clone()));
        }
        let result = if list.iter().all(|p| p.text.is_empty()) {
            Err(t!("translate.failed").into_owned())
        } else {
            let (repo, t) = (
                s.library.repository(),
                Translation::new(job.paper, file, &name, list),
            );
            // 訳している間に削除された論文の訳文を残さない
            let saved = match repo.paper(job.paper).await {
                Ok(_) => t.save(repo).await,
                Err(e) => Err(e),
            };
            saved.map_err(|e| e.to_string())
        };
        let _ = tx.send(Event::Finished(job, result));
    }
    save_titles(&s, &titles).await
}

impl Workspace {
    /// 論文の本文を翻訳する。設定が足りなければ、`window` に設定画面を出す。
    pub(super) fn translate(
        &mut self,
        papers: Vec<Uuid>,
        again: bool,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let job = |paper| Job {
            paper,
            kind: Kind::Body { again },
            auto: false,
            redo: false,
        };
        self.enqueue(papers.into_iter().map(job).collect(), Some(window), cx);
    }

    /// 追加した論文を、設定していれば翻訳する。
    pub(super) fn translate_added(&mut self, papers: Vec<Uuid>, cx: &mut Context<Self>) {
        if self.config.translate.auto {
            let kinds = [ABSTRACT, TITLE, Kind::Body { again: false }];
            let jobs = papers.into_iter().flat_map(|paper| {
                kinds.clone().map(|kind| Job {
                    paper,
                    kind,
                    auto: true,
                    redo: false,
                })
            });
            self.enqueue(jobs.collect(), None, cx);
        }
    }

    /// Web版で訳したものがあれば、この端末のモデルで訳し直す。論文を開いたときに呼ぶ。
    ///
    /// モデルを用意していなければ、何もしない。
    pub(super) fn redo_drafts(&mut self, paper: Uuid, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        if !self.jobs.checked.insert(paper) {
            return;
        }
        self.run(
            async move { s.library.drafts(paper).await },
            move |this, found, cx| {
                // 読めないときは、同期の途中かもしれないので、次に開いたときに確かめる
                let Ok(found) = found else {
                    this.jobs.checked.remove(&paper);
                    return;
                };
                let title = found.title && !this.jobs.has_title(paper);
                let kinds = [
                    (found.abstract_text, ABSTRACT),
                    (title, TITLE),
                    (found.body, Kind::Body { again: true }),
                ];
                let kinds = kinds.into_iter().filter(|k| k.0);
                this.enqueue(kinds.map(|k| Job::redo(paper, k.1)).collect(), None, cx);
            },
            cx,
        );
    }

    /// 論文リストの題名を、訳文と原文で切り替える。
    pub(super) fn toggle_titles(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.config.titles_translated ^= true;
        self.config.save();
        if self.config.titles_translated {
            let queue = self.jobs.lock();
            let titles = queue.iter().filter(|j| j.is_title());
            let waiting = titles.map(|j| j.paper).collect();
            drop(queue);
            self.jobs.asked = waiting;
            self.translate_titles(Some(window.window_handle()), cx);
        }
        cx.notify();
    }

    /// 論文リストの題名のうち、まだ訳していないものを訳す。
    pub(super) fn translate_titles(
        &mut self,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if !self.config.titles_translated || self.scope == Scope::Trash {
            return;
        }
        let rows = self.rows.iter();
        let rows = rows.filter(|r| r.title_ja.is_none() && translate::is_foreign(&r.title));
        let new: Vec<_> = rows
            .map(|r| r.id)
            .filter(|id| !self.jobs.asked.contains(id))
            .collect();
        if !new.is_empty() {
            let auto = window.is_none();
            let job = |paper| Job {
                paper,
                kind: TITLE,
                auto,
                redo: false,
            };
            self.enqueue(new.into_iter().map(job).collect(), window, cx);
        }
        self.redo_titles(cx);
    }

    /// 論文リストの題名のうち、Web版で訳したものを訳し直す。
    fn redo_titles(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let rows = self.rows.iter().filter(|r| r.title_ja.is_some());
        let rows = rows.map(|r| r.id);
        let shown: Vec<_> = rows.filter(|id| !self.jobs.asked.contains(id)).collect();
        if shown.is_empty() {
            return;
        }
        self.run(
            async move { s.library.draft_titles().await },
            move |this, found, cx| {
                let drafts = found.unwrap_or_default();
                let again = |id: &Uuid| drafts.contains(id) && !this.jobs.asked.contains(id);
                let ids: Vec<_> = shown.into_iter().filter(again).collect();
                let jobs = ids.into_iter().map(|id| Job::redo(id, TITLE));
                this.enqueue(jobs.collect(), None, cx);
            },
            cx,
        );
    }

    /// 抄録の訳文か原文。`paper` は取り込み済みの論文。引用文献では `None` のことがある。
    pub(crate) fn abstract_of(&self, paper: Option<&Paper>, source: &str) -> Abstract {
        let (text, waiting) = match paper {
            Some(p) => {
                let text = p.translated_abstract().map(|t| t.to_owned().into());
                (text, self.jobs.abstracts.contains(&p.id))
            }
            None => {
                let found = self.jobs.cited.get(source);
                (found.cloned().flatten(), found.is_some_and(Option::is_none))
            }
        };
        let (translated, original) = (text.is_some(), self.config.abstract_original);
        let action = match (waiting, translated) {
            (true, _) => Some(tr!("translate.working")),
            (_, true) if original => Some(tr!("translate.show")),
            (_, true) => Some(tr!("translate.original")),
            _ => translate::is_foreign(source).then(|| tr!("translate.run")),
        };
        Abstract {
            text: text
                .filter(|_| !original)
                .unwrap_or_else(|| source.to_owned().into()),
            action,
            translated,
            shown: translated && !original,
            waiting,
        }
    }

    /// 抄録の訳文と原文を切り替える。訳文がなければ翻訳する。
    pub(super) fn toggle_abstract(
        &mut self,
        paper: Uuid,
        translated: bool,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.switch_abstract(paper, ABSTRACT, translated, window, cx);
    }

    /// 取り込んでいない引用文献の抄録で、同じことをする。`paper` は引用している論文。
    pub(super) fn toggle_cited_abstract(
        &mut self,
        paper: Uuid,
        source: &str,
        translated: bool,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.switch_abstract(paper, Kind::Cited(source.into()), translated, window, cx);
    }

    fn switch_abstract(
        &mut self,
        paper: Uuid,
        kind: Kind,
        translated: bool,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.config.abstract_original = translated && !self.config.abstract_original;
        self.config.save();
        if !translated {
            let job = Job {
                paper,
                kind,
                auto: false,
                redo: false,
            };
            self.enqueue(vec![job], Some(window), cx);
        }
        cx.notify();
    }

    pub(super) fn enqueue(
        &mut self,
        jobs: Vec<Job>,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        for job in jobs {
            match &job.kind {
                Kind::Body { .. } if self.jobs.progress(job.paper).is_some() => continue,
                &ABSTRACT if !self.jobs.abstracts.insert(job.paper) => continue,
                Kind::Cited(source) => {
                    if self.jobs.cited.contains_key(source) {
                        continue;
                    }
                    self.jobs.cited.insert(source.clone(), None);
                }
                &TITLE => {
                    self.jobs.asked.insert(job.paper);
                    self.jobs.titles.1 += 1;
                }
                _ => {}
            }
            self.jobs.lock().push_back(job);
        }
        self.start_jobs(window, cx);
    }

    /// 頼まれたことができないとき、題名を訳文で表示する設定を戻す。
    fn give_up_titles(&mut self, jobs: &[Job]) {
        if jobs.iter().any(|j| j.kind == TITLE && !j.auto) {
            self.config.titles_translated = false;
            self.config.save();
        }
    }

    fn start_jobs(&mut self, window: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        if self.jobs.active || self.jobs.lock().is_empty() {
            return;
        }
        self.jobs.active = true;
        let places = llama::Places::new(&self.config);
        self.run(
            async move { llama::find(&places) },
            move |this, found, cx| {
                // 探している間に中止したか、別のフォルダを開いた
                let same = this.session.as_ref().is_some_and(|x| Arc::ptr_eq(x, &s));
                if !this.jobs.active || !same {
                    return;
                }
                let model = found.translator(this.config.translate.model.as_ref());
                match (found.program, model) {
                    (_, Some((_, f))) if f.needs_agreement() && !this.config.translate.license => {
                        let jobs: Vec<Job> = this.jobs.lock().drain(..).collect();
                        this.stop_jobs(cx);
                        this.give_up_titles(&jobs);
                        // モデルを用意した後に開いたら、訳し直す
                        this.jobs.checked.clear();
                        let asked: Vec<Job> = jobs.into_iter().filter(|j| !j.auto).collect();
                        if !asked.is_empty() {
                            let next = AfterLicense::Translate(asked);
                            this.close_cited(cx);
                            this.modal = Some(Modal::License(next));
                        }
                    }
                    (Some(program), Some((model, family))) => {
                        this.run_jobs(s, (program, model, family), cx)
                    }
                    _ => {
                        let jobs: Vec<Job> = this.jobs.lock().drain(..).collect();
                        this.stop_jobs(cx);
                        this.give_up_titles(&jobs);
                        // モデルを用意した後に開いたら、訳し直す
                        this.jobs.checked.clear();
                        if let Some(window) = window {
                            this.close_cited(cx);
                            let this = cx.entity();
                            cx.defer(move |cx| {
                                let _ = window.update(cx, |_, window, cx| {
                                    this.update(cx, |this, cx| {
                                        this.open_settings(SettingsTab::Translate, window, cx);
                                    });
                                });
                            });
                        }
                    }
                }
            },
            cx,
        );
    }

    fn run_jobs(
        &mut self,
        s: Arc<Session>,
        files: (PathBuf, PathBuf, Family),
        cx: &mut Context<Self>,
    ) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (queue, titles) = (self.jobs.queue.clone(), self.jobs.unsaved.clone());
        let work = self.runtime.spawn(work(s, files, queue, titles, tx));
        let abort = work.abort_handle();
        let task = cx.spawn(async move |this, cx| {
            while let Some(e) = rx.recv().await {
                let _ = this.update(cx, |this, cx| this.on_translate(e, cx));
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    // 終わる直前に追加された分を続ける
                    Ok(Ok(())) => {
                        (this.jobs.active, this.jobs.running) = (false, None);
                        if this.jobs.lock().is_empty() {
                            this.jobs.titles = (0, 0);
                        }
                        this.start_jobs(None, cx);
                    }
                    Ok(Err(e)) => {
                        this.stop_jobs(cx);
                        this.fail(e, cx);
                    }
                    Err(e) => {
                        this.stop_jobs(cx);
                        this.fail(tr!("common.failed", detail = e), cx);
                    }
                }
                cx.notify();
            });
        });
        self.jobs.running = Some(Running { abort, _task: task });
    }

    /// アプリが終わる前に、訳した題名を保存する。
    pub(super) fn save_titles_now(&self) {
        if let Some(s) = &self.session {
            let _ = self.runtime.block_on(save_titles(s, &self.jobs.unsaved));
        }
    }

    /// 翻訳をやめる。待っている論文も取りやめる。
    pub(super) fn stop_jobs(&mut self, cx: &mut Context<Self>) {
        if !lock(&self.jobs.unsaved).is_empty()
            && let Some(s) = self.session.clone()
        {
            let titles = self.jobs.unsaved.clone();
            self.run(
                async move { save_titles(&s, &titles).await },
                |this, saved, cx| {
                    if let Err(e) = saved {
                        this.fail(e, cx);
                    }
                },
                cx,
            );
        }
        self.jobs.lock().clear();
        (self.jobs.active, self.jobs.running) = (false, None);
        self.jobs.titles = (0, 0);
        self.jobs.abstracts.clear();
        self.jobs.cited.retain(|_, text| text.is_some());
        if let Some(c) = self.jobs.current.take()
            && !c.redo
            && let Some(view) = self.view_of(c.paper)
        {
            view.update(cx, |v, cx| {
                v.drop_translation(cx);
                // 訳し直していたときは、前の訳文に戻す
                v.load_translation(false, cx);
            });
        }
        cx.notify();
    }

    /// 引用文献の枠を閉じる。ダイアログより手前に出るため。
    fn close_cited(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.active_view() {
            view.update(cx, |v, cx| v.close_cited(cx));
        }
    }

    pub(super) fn view_of(&self, paper: Uuid) -> Option<Entity<PdfView>> {
        let tab = self.tabs.iter().find(|t| t.paper_id == paper);
        tab.map(|t| t.view.clone())
    }

    fn on_translate(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::Where(reply) => {
                let view = self.active_view();
                let at = view.map(|v| v.read(cx)).filter(|v| v.is_main());
                let _ = reply.send(at.map(|v| (v.paper_id, v.page().0 as u32)));
                return;
            }
            Event::Started(job, file, list) => {
                self.jobs.current = Some(Current {
                    paper: job.paper,
                    lengths: list.iter().map(|p| p.source.len()).collect(),
                    done: 0,
                    redo: job.redo,
                });
                if !job.redo
                    && let Some(v) = self.view_of(job.paper)
                {
                    v.update(cx, |v, cx| v.set_translation(file, list, !job.auto, cx));
                }
            }
            Event::Text(i, text) => {
                if let Some(c) = &mut self.jobs.current {
                    c.done += c.lengths[i];
                    let (paper, redo) = (c.paper, c.redo);
                    if !redo && let Some(v) = self.view_of(paper) {
                        v.update(cx, |v, cx| v.put_translation(i, &text, cx));
                    }
                }
            }
            Event::Finished(job, result) => {
                self.jobs.current = None;
                let view = self.view_of(job.paper);
                match result {
                    Ok(()) => {
                        if let Some(v) = &view {
                            v.update(cx, |v, cx| {
                                let on = v.shows_translation().unwrap_or(!job.auto);
                                v.load_translation(on, cx);
                            });
                        }
                        // 読んでいる論文なら、見れば分かる
                        let last = self.jobs.lock().is_empty();
                        if !job.auto && last && self.active_view() != view {
                            self.say(tr!("translate.done"), cx);
                        }
                    }
                    Err(e) => {
                        if !job.redo
                            && let Some(v) = view
                        {
                            v.update(cx, |v, cx| v.load_translation(false, cx));
                        }
                        if !job.auto {
                            self.fail(e, cx);
                        }
                    }
                }
            }
            Event::Field(job, result) => {
                match &job.kind {
                    Kind::Cited(source) => {
                        let text = result.as_ref().ok().cloned().flatten();
                        match text {
                            Some(t) => self.jobs.cited.insert(source.clone(), Some(t.into())),
                            None => self.jobs.cited.remove(source),
                        };
                    }
                    &ABSTRACT => {
                        self.jobs.abstracts.remove(&job.paper);
                    }
                    _ => {
                        self.jobs.titles.0 += 1;
                        if let Ok(Some(text)) = &result {
                            let rows = self.rows.iter_mut();
                            let rows = rows.filter(|r| r.id == job.paper);
                            rows.for_each(|r| r.title_ja = Some(text.clone()));
                        }
                    }
                }
                match result {
                    Ok(None) => {}
                    Ok(Some(_)) => {
                        let shown = self.detail.as_ref().map(|d| d.paper.id);
                        if shown == Some(job.paper) && !matches!(job.kind, Kind::Cited(_)) {
                            self.load_detail(cx);
                        }
                        if job.kind == ABSTRACT
                            && let Some(view) = self.active_view()
                        {
                            view.update(cx, |v, cx| v.reload_cited(job.paper, cx));
                        }
                    }
                    // 題名は数が多いので、訳せなかったものは原文のままにする
                    Err(e) if !job.auto && job.is_abstract() => self.fail(e, cx),
                    Err(_) => {}
                }
            }
        }
        cx.notify();
    }

    /// 訳文があれば原文と切り替え、なければ翻訳を始める。
    pub(super) fn toggle_translation(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(view) = self.active_view() else {
            return;
        };
        let v = view.read(cx);
        let paper = v.paper_id;
        if v.shows_translation().is_some() {
            view.update(cx, |v, cx| v.toggle_translation(cx));
        } else if v.is_main() {
            let Some(s) = self.session.clone() else {
                return;
            };
            let window = window.window_handle();
            self.run(
                async move { Translation::load(s.library.repository(), paper).await },
                move |this, found, cx| match found {
                    // 開いた後に、ほかの端末から届いた訳文
                    Ok(Some(t)) => {
                        let shown = view.update(cx, |v, cx| {
                            v.set_translation(t.file_id, t.paragraphs, true, cx);
                            v.shows_translation().is_some()
                        });
                        // 前のPDFの訳文なら、訳し直す
                        if !shown {
                            this.translate(vec![paper], false, window, cx);
                        }
                    }
                    Ok(None) => this.translate(vec![paper], false, window, cx),
                    Err(e) => this.fail(e, cx),
                },
                cx,
            );
        }
    }

    /// PDFの上の帯に置く、訳文と原文の切り替え。
    pub(super) fn render_translate_button(
        &self,
        view: &Entity<PdfView>,
        cx: &mut Context<Self>,
    ) -> Div {
        let v = view.read(cx);
        // 進み具合に変わっても周りがずれないように、幅をそろえる
        let place = div().w(px(38.)).flex_none().flex().justify_center();
        if !v.is_main() {
            return place;
        }
        let shown = v.shows_translation();
        let readable = shown.is_some() && self.jobs.redoing(v.paper_id);
        if let Some(percent) = self.jobs.progress(v.paper_id).filter(|_| !readable) {
            return place.child(
                ui::symbol_button("translate", tr!("translate.stop"), cx)
                    .text_xs()
                    .child(format!("{percent}%"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_jobs(cx))),
            );
        }
        let (on, tip) = match shown {
            Some(true) => (true, tr!("translate.original")),
            Some(false) => (false, tr!("translate.show")),
            None => (false, tr!("translate.run")),
        };
        place.child(
            ui::toggle_button("translate", "languages", on, tip, cx)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_translation(window, cx))),
        )
    }

    /// 左の欄の下に出す、裏で動いている翻訳。
    pub(super) fn render_jobs(&self, cx: &mut Context<Self>) -> Option<Div> {
        let text = self.jobs.summary()?;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pl_4()
                .pr_2()
                .text_color(cx.theme().muted_foreground)
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(
                    icon_button("stop-jobs", "x", None, tr!("translate.stop"), cx)
                        .on_click(cx.listener(|this, _, _, cx| this.stop_jobs(cx))),
                ),
        )
    }
}
