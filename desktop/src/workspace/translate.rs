//! 本文の翻訳。1件ずつ、見ているページから訳し、終わったら `llama-server` を止める。

use super::*;
use crate::llama::{self, Llama};
use papermagi_core::{
    download::Family,
    model::FileRole,
    translate::{self, Paragraph, Translation, Translator},
};
use papermagi_pdf::paragraphs::paragraphs;
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// 1段落ずつ訳すので、短くてよい。
const CONTEXT: u32 = 8192;

#[derive(Clone, Copy)]
struct Job {
    paper: Uuid,
    /// 追加したときの自動の翻訳。訳すものがなくても知らせない。
    auto: bool,
    /// 訳文があっても訳し直す。
    again: bool,
}

type Queue = Arc<Mutex<VecDeque<Job>>>;

enum Event {
    /// 開いている論文と、見ているページ（1から）を尋ねる。
    Where(oneshot::Sender<Option<(Uuid, u32)>>),
    Started(Job, Uuid, Vec<Paragraph>),
    Text(usize, String),
    Finished(Job, Result<(), String>),
}

struct Current {
    paper: Uuid,
    /// 段落ごとの原文の長さ。
    lengths: Vec<usize>,
    /// 訳した段落の、原文の長さの合計。
    done: usize,
}

#[derive(Default)]
pub(super) struct Jobs {
    queue: Queue,
    current: Option<Current>,
    /// 必要なファイルを探している間も `true`。
    active: bool,
    running: Option<Running>,
}

impl Jobs {
    /// 論文の進み具合（%）。訳していなければ `None`。
    pub(super) fn progress(&self, paper: Uuid) -> Option<usize> {
        if let Some(c) = self.current.as_ref().filter(|c| c.paper == paper) {
            return Some(c.done * 100 / c.lengths.iter().sum::<usize>().max(1));
        }
        self.waiting(paper).then_some(0)
    }

    fn waiting(&self, paper: Uuid) -> bool {
        self.active && self.lock().iter().any(|j| j.paper == paper)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Job>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 訳している論文の進み具合（%）と、待っている論文の数。
    fn summary(&self) -> Option<(usize, usize)> {
        let percent = self.current.as_ref().and_then(|c| self.progress(c.paper));
        self.active
            .then(|| (percent.unwrap_or(0), self.lock().len()))
    }
}

/// 訳すPDFと段落。訳文がすでにあれば `None`。
async fn prepare(s: &Session, job: Job) -> Result<Option<(Uuid, Vec<Paragraph>)>, String> {
    let error = |e: papermagi_core::Error| e.to_string();
    let repo = s.library.repository();
    let paper = repo.paper(job.paper).await.map_err(error)?;
    let file = paper.active_files().find(|f| f.role == FileRole::Main);
    let file = file.ok_or_else(|| t!("reader.no_pdf").into_owned())?;
    // 読めないときは、同期の途中かもしれないので、訳し直して上書きしない
    let old = Translation::load(repo, job.paper).await.map_err(error)?;
    if old.is_some_and(|t| t.file_id == file.id && !job.again) {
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

/// 次に訳す論文。開いている論文が待っていれば、それを先にする。
async fn next(queue: &Queue, tx: &UnboundedSender<Event>) -> Option<Job> {
    let open = looking_at(tx).await.map(|x| x.0);
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    let i = queue.iter().position(|j| Some(j.paper) == open);
    queue.remove(i.unwrap_or(0))
}

/// 待っている論文がなくなるまで訳す。モデルが使えないときだけ失敗を返す。
async fn work(
    s: Arc<Session>,
    (program, model, family): (PathBuf, PathBuf, Family),
    queue: Queue,
    tx: UnboundedSender<Event>,
) -> Result<(), String> {
    let mut llama = None;
    while let Some(job) = next(&queue, &tx).await {
        let (file, mut list) = match prepare(&s, job).await {
            Ok(Some(found)) => found,
            other => {
                let _ = tx.send(Event::Finished(job, other.map(drop)));
                continue;
            }
        };
        let _ = tx.send(Event::Started(job, file, list.clone()));
        let running = match llama.take() {
            Some(l) => l,
            None => Llama::start(&program, &model, CONTEXT).await?,
        };
        let mut translator = Translator::new(running.server.clone(), family);
        let mut done = vec![false; list.len()];
        let mut page = 1;
        loop {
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
        llama = Some(running);
        let name = model.file_stem().unwrap_or_default().to_string_lossy();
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
    Ok(())
}

impl Workspace {
    /// 論文を翻訳する。設定が足りなければ、`window` に設定画面を出す。
    pub(super) fn translate(
        &mut self,
        papers: Vec<Uuid>,
        again: bool,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.enqueue(papers, again, false, Some(window), cx);
    }

    /// 追加した論文を、設定していれば翻訳する。
    pub(super) fn translate_added(&mut self, papers: Vec<Uuid>, cx: &mut Context<Self>) {
        if self.config.translate.auto {
            self.enqueue(papers, false, true, None, cx);
        }
    }

    fn enqueue(
        &mut self,
        papers: Vec<Uuid>,
        again: bool,
        auto: bool,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        for paper in papers {
            if self.jobs.progress(paper).is_none() {
                self.jobs.lock().push_back(Job { paper, auto, again });
            }
        }
        self.start_jobs(window, cx);
    }

    fn start_jobs(&mut self, window: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        if self.jobs.active || self.jobs.lock().is_empty() {
            return;
        }
        self.jobs.active = true;
        let config = self.config.translate.clone();
        self.run(
            async move { llama::find(&config) },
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
                        let asked: Vec<Job> = jobs.into_iter().filter(|j| !j.auto).collect();
                        if !asked.is_empty() {
                            let again = asked.iter().any(|j| j.again);
                            let papers = asked.iter().map(|j| j.paper).collect();
                            let next = AfterLicense::Translate(papers, again);
                            this.modal = Some(Modal::License(next));
                        }
                    }
                    (Some(program), Some((model, family))) => {
                        this.run_jobs(s, (program, model, family), cx)
                    }
                    _ => {
                        this.stop_jobs(cx);
                        if let Some(window) = window {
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
        let work = self
            .runtime
            .spawn(work(s, files, self.jobs.queue.clone(), tx));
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

    /// 翻訳をやめる。待っている論文も取りやめる。
    pub(super) fn stop_jobs(&mut self, cx: &mut Context<Self>) {
        self.jobs.lock().clear();
        (self.jobs.active, self.jobs.running) = (false, None);
        if let Some(c) = self.jobs.current.take()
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

    fn view_of(&self, paper: Uuid) -> Option<Entity<PdfView>> {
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
                });
                if let Some(v) = self.view_of(job.paper) {
                    v.update(cx, |v, cx| v.set_translation(file, list, !job.auto, cx));
                }
            }
            Event::Text(i, text) => {
                if let Some(c) = &mut self.jobs.current {
                    c.done += c.lengths[i];
                    let paper = c.paper;
                    if let Some(v) = self.view_of(paper) {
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
                        if let Some(v) = view {
                            v.update(cx, |v, cx| v.load_translation(false, cx));
                        }
                        if !job.auto {
                            self.fail(e, cx);
                        }
                    }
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
        if let Some(percent) = self.jobs.progress(v.paper_id) {
            return place.child(
                ui::symbol_button("translate", tr!("translate.stop"), cx)
                    .text_xs()
                    .child(format!("{percent}%"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_jobs(cx))),
            );
        }
        let (on, tip) = match v.shows_translation() {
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
        let (percent, waiting) = self.jobs.summary()?;
        let text = if waiting > 0 {
            tr!("translate.waiting", percent = percent, n = waiting)
        } else {
            tr!("translate.running", percent = percent)
        };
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
