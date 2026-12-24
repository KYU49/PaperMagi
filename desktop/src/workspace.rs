//! ウィンドウ全体。左に分類、中央に一覧とPDFのタブ、右に検索欄と論文の情報を置く。

use crate::{
    config::Config,
    pdf_view::PdfView,
    session::Session,
    ui::{icon, icon_button},
};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    resizable::{h_resizable, resizable_panel},
    tooltip::Tooltip,
};
use papermagi_core::{
    cache::{ListQuery, PaperRow, Scope, SortKey},
    filename, identifiers,
    library::{ImportAction, ImportCandidate},
    model::{AnnotationKind, AnnotationSet, FileRole, LabelSet, Paper},
    repository::layout,
};
use papermagi_pdf::{PdfEngine, search::SearchOptions};
use std::{
    collections::HashSet, future::Future, ops::Range, path::PathBuf, sync::Arc, time::Duration,
};
use tokio::runtime::Handle;
use uuid::Uuid;

actions!(papermagi, [FocusSearch, CloseTab]);

struct Tab {
    paper_id: Uuid,
    title: SharedString,
    view: Entity<PdfView>,
}

/// 右ペインに表示している論文。
struct Detail {
    paper: Paper,
    notes: AnnotationSet,
}

#[derive(Clone, Copy, PartialEq)]
enum InspectorTab {
    Info,
    Notes,
}

enum Modal {
    /// 重複したPDFの扱いを1件ずつ選ぶ。
    Duplicates(Vec<ImportCandidate>),
    AddIdentifiers,
    ConfirmPurge(Vec<Uuid>),
    Settings {
        template: String,
    },
}

/// 一覧からラベルへドラッグしている論文。
#[derive(Clone)]
struct DraggedPapers(Vec<Uuid>);

impl Render for DraggedPapers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
            .text_sm()
            .child(format!("{}件の論文", self.0.len()))
    }
}

pub struct Workspace {
    config: Config,
    runtime: Handle,
    pdf: Option<PdfEngine>,
    session: Option<Arc<Session>>,
    focus: FocusHandle,

    scope: Scope,
    rows: Vec<PaperRow>,
    labels: LabelSet,
    collapsed: HashSet<Uuid>,
    sort: (SortKey, bool),
    search_all: bool,
    selected: Vec<Uuid>,
    anchor: Option<usize>,
    list_scroll: UniformListScrollHandle,

    tabs: Vec<Tab>,
    /// `None` は、閉じられない一覧のタブ。
    active: Option<usize>,

    detail: Option<Detail>,
    inspector: InspectorTab,
    modal: Option<Modal>,
    status: SharedString,
    busy: usize,

    list_search: Entity<InputState>,
    label_input: Entity<InputState>,
    pdf_search: Entity<InputState>,
    template_input: Entity<InputState>,
    identifiers_input: Entity<TextareaState>,
    search_options: SearchOptions,
    show_history: bool,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(
        config: Config,
        runtime: Handle,
        pdf: Option<PdfEngine>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let list_search = input("題名・著者・本文・メモを検索");
        let label_input = input("ラベルを追加（例: RNA/siRNA）");
        let pdf_search = input("PDF内を検索");
        let template_input = input("[{year}_][{journal}_]{title}");
        let identifiers_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("DOI または PMID を1行に1つずつ\n例: 10.1038/nature12373")
        });
        let subscriptions = vec![
            cx.subscribe_in(&list_search, window, |this, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change) {
                    this.refresh(cx);
                }
            }),
            cx.subscribe_in(
                &label_input,
                window,
                |this, input, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::PressEnter { .. }) {
                        let path = input.read(cx).value().trim().to_owned();
                        if !path.is_empty() {
                            input.update(cx, |i, cx| i.set_value("", window, cx));
                            this.add_label(this.selected.clone(), path, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &pdf_search,
                window,
                |this, _, e: &InputEvent, _, cx| match e {
                    InputEvent::Change => {
                        this.show_history = false;
                        this.apply_pdf_search(cx);
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        let query = this.pdf_search.read(cx).value().to_string();
                        if !query.trim().is_empty() {
                            this.config.remember_search(&query);
                            this.step_pdf_search(!shift, cx);
                        }
                    }
                    InputEvent::Focus => {
                        this.show_history = this.pdf_search.read(cx).value().is_empty();
                        cx.notify();
                    }
                    InputEvent::Blur => cx.notify(),
                },
            ),
        ];
        // 他の端末での変更を取り込む
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |this, cx| this.sync(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            config,
            runtime,
            pdf,
            session: None,
            focus: cx.focus_handle(),
            scope: Scope::All,
            rows: vec![],
            labels: LabelSet::default(),
            collapsed: HashSet::new(),
            sort: (SortKey::AddedAt, false),
            search_all: false,
            selected: vec![],
            anchor: None,
            list_scroll: UniformListScrollHandle::new(),
            tabs: vec![],
            active: None,
            detail: None,
            inspector: InspectorTab::Info,
            modal: None,
            status: "".into(),
            busy: 0,
            list_search,
            label_input,
            pdf_search,
            template_input,
            identifiers_input,
            search_options: SearchOptions::default(),
            show_history: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn last_folder(&self) -> Option<PathBuf> {
        self.config.library.clone().filter(|p| p.is_dir())
    }

    pub fn set_status(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = s.into();
        cx.notify();
    }

    /// 別のスレッドで処理し、終わったら結果を画面に反映する。
    fn run<T: Send + 'static>(
        &mut self,
        f: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy += 1;
        let task = self.runtime.spawn(f);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy -= 1;
                match result {
                    Ok(v) => then(this, v, cx),
                    Err(e) => this.status = format!("処理に失敗しました: {e}").into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- 同期フォルダ ----

    pub fn open_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let (pdf, runtime, path) = (self.pdf.clone(), self.runtime.clone(), folder.clone());
        self.status = "ライブラリを開いています…".into();
        self.run(
            async move { Session::open(&path, pdf, runtime).await },
            move |this, result, cx| match result {
                Ok(session) => {
                    this.close_all_tabs(cx);
                    this.session = Some(Arc::new(session));
                    this.config.library = Some(folder);
                    this.config.save();
                    this.status = "".into();
                    this.scope = Scope::All;
                    this.selected.clear();
                    this.detail = None;
                    this.reload(cx);
                }
                Err(e) => this.status = format!("開けませんでした: {e}").into(),
            },
            cx,
        );
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("同期フォルダを選ぶ".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(p) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| this.open_folder(p, cx));
            }
        })
        .detach();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.sync().await },
            |this, result, cx| match result {
                Ok(r) => {
                    if let Some(e) = r.errors.first() {
                        this.status = format!("読めないファイルがあります: {e}").into();
                    }
                    if r.updated + r.removed + r.conflicts_resolved > 0 {
                        this.reload(cx);
                    }
                }
                Err(e) => this.status = format!("同期フォルダを確認できません: {e}").into(),
            },
            cx,
        );
    }

    /// ラベル・一覧・右ペインを読み直す。
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.load_detail(cx);
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.repository().labels().await },
            |this, result, _| match result {
                Ok(l) => this.labels = l,
                Err(e) => this.status = e.to_string().into(),
            },
            cx,
        );
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let search = self.list_search.read(cx).value().to_string();
        let scope = if self.search_all && !search.trim().is_empty() {
            Scope::All
        } else {
            self.scope
        };
        let query = ListQuery {
            scope,
            search,
            sort: self.sort.0,
            ascending: self.sort.1,
            limit: None,
        };
        match s.library.list(&query) {
            Ok(rows) => self.rows = rows,
            Err(e) => self.status = e.to_string().into(),
        }
        cx.notify();
    }

    fn load_detail(&mut self, cx: &mut Context<Self>) {
        let id = match self.active {
            Some(i) => Some(self.tabs[i].paper_id),
            None => self.selected.last().copied(),
        };
        let (Some(s), Some(id)) = (self.session.clone(), id) else {
            self.detail = None;
            cx.notify();
            return;
        };
        self.run(
            async move {
                let repo = s.library.repository();
                Ok::<_, papermagi_core::Error>(Detail {
                    paper: repo.paper(id).await?,
                    notes: repo.annotations(id).await?,
                })
            },
            |this, result, _| this.detail = result.ok(),
            cx,
        );
    }

    /// 選んだ論文それぞれに同じ変更をして、表示を更新する。
    fn change_papers<F, Fut>(&mut self, ids: Vec<Uuid>, f: F, cx: &mut Context<Self>)
    where
        F: Fn(Arc<Session>, Uuid) -> Fut + Send + 'static,
        Fut: Future<Output = papermagi_core::Result<()>> + Send,
    {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move {
                for id in ids {
                    f(s.clone(), id).await?;
                }
                Ok::<_, papermagi_core::Error>(())
            },
            |this, result, cx| {
                if let Err(e) = result {
                    this.status = e.to_string().into();
                }
                this.reload(cx);
            },
            cx,
        );
    }

    fn add_label(&mut self, ids: Vec<Uuid>, path: String, cx: &mut Context<Self>) {
        self.change_papers(
            ids,
            move |s, id| {
                let path = path.clone();
                async move { s.library.add_label(id, &path).await.map(drop) }
            },
            cx,
        );
    }

    fn select_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.selected.clear();
        self.anchor = None;
        self.active = None;
        self.refresh(cx);
        self.load_detail(cx);
    }

    // ---- 取り込み ----

    fn choose_pdfs(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("PDFを選ぶ".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| this.import(paths, cx));
            }
        })
        .detach();
    }

    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.status = format!("{}件のPDFを取り込んでいます…", paths.len()).into();
        self.run(
            async move {
                let (mut added, mut duplicates, mut problems) = (0, vec![], vec![]);
                for p in paths {
                    let name = p
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    let result = async {
                        let data = std::fs::read(&p).map_err(|e| e.to_string())?;
                        let http = s.http.as_ref().map(|h| h as _);
                        let c = s
                            .library
                            .prepare_import(data, &name, http)
                            .await
                            .map_err(|e| e.to_string())?;
                        if let Some(e) = &c.metadata_error {
                            problems.push(format!("{name}の書誌情報を取得できませんでした（{e}）"));
                        }
                        if c.duplicates.is_empty() {
                            s.library
                                .commit_import(c, ImportAction::CreateNew)
                                .await
                                .map_err(|e| e.to_string())?;
                            added += 1;
                        } else {
                            duplicates.push(c);
                        }
                        Ok::<_, String>(())
                    };
                    if let Err(e) = result.await {
                        problems.push(format!("{name}: {e}"));
                    }
                }
                (added, duplicates, problems)
            },
            |this, (added, duplicates, problems), cx| {
                this.status = match problems.first() {
                    Some(p) if problems.len() > 1 => {
                        format!("{added}件を追加。{p} ほか{}件", problems.len() - 1)
                    }
                    Some(p) => format!("{added}件を追加。{p}"),
                    None => format!("{added}件を追加しました"),
                }
                .into();
                if !duplicates.is_empty() {
                    this.modal = Some(Modal::Duplicates(duplicates));
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 重複の先頭の1件を処理する。`None` はスキップ。
    fn resolve_duplicate(&mut self, action: Option<ImportAction>, cx: &mut Context<Self>) {
        let Some(Modal::Duplicates(list)) = &mut self.modal else {
            return;
        };
        let c = list.remove(0);
        if list.is_empty() {
            self.modal = None;
        }
        if let (Some(action), Some(s)) = (action, self.session.clone()) {
            self.run(
                async move { s.library.commit_import(c, action).await },
                |this, result, cx| {
                    if let Err(e) = result {
                        this.status = e.to_string().into();
                    }
                    this.reload(cx);
                },
                cx,
            );
        }
        cx.notify();
    }

    fn add_identifiers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.identifiers_input.read(cx).value().to_string();
        let Some(s) = self.session.clone() else {
            return;
        };
        self.identifiers_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.modal = None;
        self.status = "書誌情報を取得しています…".into();
        self.run(
            async move {
                let Some(http) = &s.http else {
                    return "通信の準備ができていません".to_owned();
                };
                let (mut added, mut known, mut problems) = (0, 0, vec![]);
                for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    let Some(id) = identifiers::parse(line) else {
                        problems.push(format!("DOIでもPMIDでもありません: {line}"));
                        continue;
                    };
                    match s.library.add_by_identifier(http, &id).await {
                        Ok(Ok(_)) => added += 1,
                        Ok(Err(_)) => known += 1,
                        Err(e) => problems.push(format!("{line}: {e}")),
                    }
                }
                let mut out = format!("{added}件を追加しました");
                if known > 0 {
                    out.push_str(&format!("（{known}件は登録済み）"));
                }
                if let Some(p) = problems.first() {
                    out.push_str(&format!("。失敗{}件: {p}", problems.len()));
                }
                out
            },
            |this, status, cx| {
                this.status = status.into();
                this.reload(cx);
            },
            cx,
        );
    }

    // ---- タブ ----

    fn open_paper(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.paper_id == id) {
            self.activate_tab(Some(i), cx);
            return;
        }
        let Some(s) = self.session.clone() else {
            return;
        };
        let session = s.clone();
        self.run(
            async move { s.library.repository().paper(id).await },
            move |this, result, cx| match result {
                // 読み込みを待つ間に、もう一度開かれたとき
                Ok(p) if this.tabs.iter().any(|t| t.paper_id == p.id) => {}
                Ok(p) if p.active_files().next().is_none() => {
                    this.status = "この論文にはPDFがありません".into();
                }
                Ok(p) => {
                    let view = cx.new(|cx| PdfView::new(session, &p, cx));
                    cx.observe(&view, |_, _, cx| cx.notify()).detach();
                    this.tabs.push(Tab {
                        paper_id: p.id,
                        title: p.biblio.title.clone().into(),
                        view,
                    });
                    this.activate_tab(Some(this.tabs.len() - 1), cx);
                }
                Err(e) => this.status = e.to_string().into(),
            },
            cx,
        );
    }

    fn activate_tab(&mut self, tab: Option<usize>, cx: &mut Context<Self>) {
        self.active = tab;
        self.apply_pdf_search(cx);
        self.load_detail(cx);
        cx.notify();
    }

    fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = self.tabs.remove(i);
        tab.view.update(cx, |v, cx| v.close(cx));
        let next = match self.active {
            Some(a) if a > i => Some(a - 1),
            Some(a) if a == i => i.checked_sub(1),
            a => a,
        };
        self.activate_tab(next, cx);
    }

    fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        for t in self.tabs.drain(..) {
            t.view.update(cx, |v, cx| v.close(cx));
        }
        self.active = None;
    }

    fn active_view(&self) -> Option<Entity<PdfView>> {
        self.active.map(|i| self.tabs[i].view.clone())
    }

    fn apply_pdf_search(&mut self, cx: &mut Context<Self>) {
        let query = self.pdf_search.read(cx).value().to_string();
        let options = self.search_options;
        if let Some(v) = self.active_view() {
            v.update(cx, |v, cx| v.set_search(query, options, cx));
        }
        cx.notify();
    }

    fn step_pdf_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.show_history = false;
        if let Some(v) = self.active_view() {
            v.update(cx, |v, cx| v.step_search(forward, cx));
        }
        cx.notify();
    }

    // ---- 一覧の選択 ----

    fn click_row(&mut self, ix: usize, e: &ClickEvent, cx: &mut Context<Self>) {
        let id = self.rows[ix].id;
        let m = e.modifiers();
        if e.click_count() == 2 {
            self.open_paper(id, cx);
            return;
        }
        if m.shift
            && let Some(a) = self.anchor.filter(|a| *a < self.rows.len())
        {
            self.selected = self.rows[a.min(ix)..=a.max(ix)]
                .iter()
                .map(|r| r.id)
                .collect();
        } else {
            if m.secondary(cx) {
                if let Some(at) = self.selected.iter().position(|s| *s == id) {
                    self.selected.remove(at);
                } else {
                    self.selected.push(id);
                }
            } else {
                self.selected = vec![id];
            }
            self.anchor = Some(ix);
        }
        self.load_detail(cx);
        cx.notify();
    }

    // ---- 左ペイン ----

    fn scope_item(
        &self,
        name: &'static str,
        icon_name: &str,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let selected = self.scope == scope;
        let (bg, hover) = (theme.sidebar_accent, theme.list_hover);
        div()
            .id(name)
            .flex()
            .items_center()
            .gap_2()
            .mx_2()
            .px_2()
            .h_7()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |d| d.bg(bg).font_weight(FontWeight::SEMIBOLD))
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .child(icon(icon_name, theme.muted_foreground))
            .child(name)
            .on_click(cx.listener(move |this, _, _, cx| this.select_scope(scope, cx)))
    }

    fn label_items(
        &self,
        parent: Option<Uuid>,
        depth: usize,
        out: &mut Vec<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) {
        let mut children: Vec<_> = self
            .labels
            .labels
            .iter()
            .filter(|l| l.deleted_at.is_none() && l.parent_id == parent)
            .collect();
        children.sort_by(|a, b| {
            a.order
                .total_cmp(&b.order)
                .then_with(|| a.name.cmp(&b.name))
        });
        for l in children {
            // 別々の端末での編集が重なって循環しても止まるようにする
            if depth > 20 {
                return;
            }
            let theme = cx.theme();
            let id = l.id;
            let selected = self.scope == Scope::Label(id);
            let has_children = self
                .labels
                .labels
                .iter()
                .any(|c| c.deleted_at.is_none() && c.parent_id == Some(id));
            let open = !self.collapsed.contains(&id);
            let path = self.labels.path(id).unwrap_or_default();
            let (bg, hover, drop) = (theme.sidebar_accent, theme.list_hover, theme.drop_target);
            let arrow = if open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            let muted = theme.muted_foreground;
            out.push(
                div()
                    .id(SharedString::from(id.to_string()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .mx_2()
                    .pl(px(4.0 + 14.0 * depth as f32))
                    .pr_2()
                    .h_7()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(bg).font_weight(FontWeight::SEMIBOLD))
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .drag_over::<DraggedPapers>(move |s, _, _, _| s.bg(drop))
                    .on_drop(cx.listener(move |this, papers: &DraggedPapers, _, cx| {
                        this.add_label(papers.0.clone(), path.clone(), cx);
                    }))
                    .child(
                        div()
                            .id("toggle")
                            .size_4()
                            .flex_none()
                            .when(has_children, |d| {
                                d.child(icon(arrow, muted)).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if !this.collapsed.remove(&id) {
                                            this.collapsed.insert(id);
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    },
                                ))
                            }),
                    )
                    .child(icon("tag", muted))
                    .child(div().truncate().child(l.name.clone()))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_scope(Scope::Label(id), cx)),
                    ),
            );
            if has_children && open {
                self.label_items(Some(id), depth + 1, out, cx);
            }
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut labels = vec![];
        self.label_items(None, 0, &mut labels, cx);
        let muted = cx.theme().muted_foreground;
        let scopes = [
            ("すべての論文", "library", Scope::All),
            ("お気に入り", "star", Scope::Favorites),
            ("あとで読む", "bookmark", Scope::ReadLater),
            ("最近追加", "clock", Scope::RecentlyAdded { days: 14 }),
            ("最近読んだ", "rotate-ccw-clock", Scope::RecentlyRead),
            ("ラベルなし", "inbox", Scope::Unsorted),
            ("PDFなし", "file-x", Scope::MetadataOnly),
            ("ゴミ箱", "trash", Scope::Trash),
        ];
        let mut items = vec![];
        for (name, icon, scope) in scopes {
            items.push(self.scope_item(name, icon, scope, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .p_2()
                    .child(
                        Button::new("import")
                            .small()
                            .primary()
                            .label("PDFを追加")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_pdfs(cx))),
                    )
                    .child(Button::new("add-id").small().label("DOI / PMID").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.modal = Some(Modal::AddIdentifiers);
                            this.identifiers_input
                                .update(cx, |i, cx| i.focus(window, cx));
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("scopes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_2()
                    .children(items)
                    .child(
                        div()
                            .px_4()
                            .pt_4()
                            .pb_1()
                            .text_xs()
                            .text_color(muted)
                            .child("ラベル"),
                    )
                    .when(labels.is_empty(), |d| {
                        d.child(
                            div()
                                .px_4()
                                .text_xs()
                                .text_color(muted)
                                .child("論文を選び、右の欄からラベルを付けると、ここに並びます"),
                        )
                    })
                    .children(labels),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .p_2()
                    .child(
                        icon_button("folder", "folder-open", None, "別の同期フォルダを開く", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                    )
                    .child(
                        icon_button("settings", "settings", None, "PDFの名前の設定", cx).on_click(
                            cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                        ),
                    )
                    .child(
                        icon_button("sync", "refresh-cw", None, "同期フォルダを今すぐ確認", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                    ),
            )
    }

    // ---- 中央ペイン ----

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let list_active = self.active.is_none();
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .h_9()
            .overflow_x_scroll()
            .bg(theme.tab_bar)
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                // 閉じられないタブなので、色とアイコンで論文のタブと区別する
                div()
                    .id("list-tab")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .cursor_pointer()
                    .bg(if list_active {
                        theme.primary
                    } else {
                        theme.secondary
                    })
                    .text_color(if list_active {
                        theme.primary_foreground
                    } else {
                        theme.foreground
                    })
                    .child(icon(
                        "list",
                        if list_active {
                            theme.primary_foreground
                        } else {
                            theme.foreground
                        },
                    ))
                    .child(self.scope_name())
                    .on_click(cx.listener(|this, _, _, cx| this.activate_tab(None, cx))),
            )
            .children(self.tabs.iter().enumerate().map(|(i, t)| {
                let active = self.active == Some(i);
                let title = t.title.clone();
                div()
                    .id(("tab", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .pr_1()
                    .max_w_56()
                    .border_r_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme.background))
                    .when(!active, |d| d.text_color(theme.muted_foreground))
                    .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
                    .child(div().truncate().child(t.title.clone()))
                    .child(icon_button(("close", i), "x", None, "閉じる", cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(i, cx);
                        }),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(Some(i), cx)))
            }))
    }

    fn scope_name(&self) -> SharedString {
        match self.scope {
            Scope::All => "すべての論文".into(),
            Scope::Favorites => "お気に入り".into(),
            Scope::ReadLater => "あとで読む".into(),
            Scope::RecentlyAdded { .. } => "最近追加".into(),
            Scope::RecentlyRead => "最近読んだ".into(),
            Scope::Unsorted => "ラベルなし".into(),
            Scope::MetadataOnly => "PDFなし".into(),
            Scope::Trash => "ゴミ箱".into(),
            Scope::Label(id) => self
                .labels
                .path(id)
                .unwrap_or_else(|| "ラベル".into())
                .into(),
        }
    }

    fn header_cell(
        &self,
        name: &'static str,
        key: SortKey,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sorted = self.sort.0 == key;
        let arrow = if self.sort.1 { " ▲" } else { " ▼" };
        div()
            .id(name)
            .cursor_pointer()
            .truncate()
            .child(format!("{name}{}", if sorted { arrow } else { "" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                // 日付と年は新しい順、文字は昇順から始める
                let first = !matches!(key, SortKey::AddedAt | SortKey::LastReadAt | SortKey::Year);
                this.sort = (
                    key,
                    if this.sort.0 == key {
                        !this.sort.1
                    } else {
                        first
                    },
                );
                this.refresh(cx);
            }))
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        range
            .filter_map(|ix| Some(self.render_row(ix, self.rows.get(ix)?.clone(), cx)))
            .collect()
    }

    fn render_row(&self, ix: usize, r: PaperRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = r.id;
        let selected = self.selected.contains(&id);
        let dragged = if selected {
            self.selected.clone()
        } else {
            vec![id]
        };
        let (hover, muted) = (theme.list_hover, theme.muted_foreground);
        let date = |s: &str| s.get(..10).unwrap_or(s).to_owned();
        let title = if r.title.is_empty() {
            "（題名なし）".to_owned()
        } else {
            r.title
        };
        div()
            .id(ix)
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h_8()
            .w_full()
            .text_sm()
            .border_b_1()
            .border_color(theme.table_row_border)
            .when(selected, |d| d.bg(theme.list_active))
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .on_click(cx.listener(move |this, e, _, cx| this.click_row(ix, e, cx)))
            .on_drag(DraggedPapers(dragged), |d, _, _, cx| cx.new(|_| d.clone()))
            .child(
                div()
                    .w(px(80.))
                    .flex_none()
                    .flex()
                    .child(
                        icon_button(
                            "star",
                            "star",
                            r.is_favorite.then_some(rgb(0xf5a300).into()),
                            "お気に入り",
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let v = !r.is_favorite;
                            this.change_papers(
                                vec![id],
                                move |s, id| async move {
                                    s.library.set_favorite(id, v).await.map(drop)
                                },
                                cx,
                            );
                        })),
                    )
                    .child(
                        icon_button(
                            "later",
                            "bookmark",
                            r.is_read_later.then_some(theme.blue),
                            "あとで読む",
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let v = !r.is_read_later;
                            this.change_papers(
                                vec![id],
                                move |s, id| async move {
                                    s.library.set_read_later(id, v).await.map(drop)
                                },
                                cx,
                            );
                        })),
                    )
                    .when(r.has_pdf, |d| {
                        d.child(
                            icon_button("open", "file-text", Some(theme.red), "PDFを開く", cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_paper(id, cx);
                                })),
                        )
                    }),
            )
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .truncate()
                    .text_color(muted)
                    .child(r.authors),
            )
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .child(r.year.map(|y| y.to_string()).unwrap_or_default()),
            )
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .truncate()
                    .text_color(muted)
                    .child(r.container_title.unwrap_or_default()),
            )
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .text_color(muted)
                    .child(date(&r.added_at)),
            )
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .text_color(muted)
                    .child(r.last_read_at.as_deref().map(date).unwrap_or_default()),
            )
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let n = self.selected.len();
        let trash = self.scope == Scope::Trash;
        let searching = !self.list_search.read(cx).value().trim().is_empty();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                div()
                    .flex_1()
                    .child(Input::new(&self.list_search).small().cleanable(true)),
            )
            .child(
                Button::new("search-all")
                    .small()
                    .ghost()
                    .label(if self.search_all {
                        "検索範囲: 全論文"
                    } else {
                        "検索範囲: この分類"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_all = !this.search_all;
                        this.refresh(cx);
                    })),
            );
        if n > 0 && trash {
            bar = bar
                .child(
                    Button::new("restore")
                        .small()
                        .label("元に戻す")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let ids = std::mem::take(&mut this.selected);
                            this.change_papers(
                                ids,
                                |s, id| async move { s.library.restore(id).await.map(drop) },
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("purge")
                        .small()
                        .danger()
                        .label("完全に削除")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.modal = Some(Modal::ConfirmPurge(this.selected.clone()));
                            cx.notify();
                        })),
                );
        } else if n > 0 {
            bar = bar.child(
                Button::new("trash")
                    .small()
                    .label(format!("{n}件をゴミ箱へ"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let ids = std::mem::take(&mut this.selected);
                        this.change_papers(
                            ids,
                            |s, id| async move { s.library.trash(id).await.map(drop) },
                            cx,
                        );
                    })),
            );
        }
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .h_7()
            .text_xs()
            .text_color(muted)
            .border_y_1()
            .border_color(border)
            .child(div().w(px(80.)).flex_none())
            .child(self.header_cell("題名", SortKey::Title, cx).flex_1())
            .child(
                self.header_cell("著者", SortKey::Authors, cx)
                    .w(px(150.))
                    .flex_none(),
            )
            .child(
                self.header_cell("年", SortKey::Year, cx)
                    .w(px(44.))
                    .flex_none(),
            )
            .child(
                self.header_cell("掲載誌", SortKey::ContainerTitle, cx)
                    .w(px(150.))
                    .flex_none(),
            )
            .child(
                self.header_cell("追加日", SortKey::AddedAt, cx)
                    .w(px(84.))
                    .flex_none(),
            )
            .child(
                self.header_cell("最後に開いた日", SortKey::LastReadAt, cx)
                    .w(px(84.))
                    .flex_none(),
            );
        let body = if self.rows.is_empty() {
            let text = if searching {
                "見つかりませんでした"
            } else {
                "論文がありません。PDFをここにドロップしても追加できます"
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(text)
                .into_any_element()
        } else {
            uniform_list("papers", self.rows.len(), cx.processor(Self::render_rows))
                .track_scroll(&self.list_scroll)
                .flex_1()
                .into_any_element()
        };
        let drop = cx.theme().drop_target;
        div()
            .size_full()
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import(paths.paths().to_vec(), cx)
            }))
            .child(bar)
            .child(header)
            .child(body)
    }

    // ---- 右ペイン ----

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        tip: &'static str,
        on: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        div()
            .id(id)
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .border_1()
            .border_color(if on { theme.primary } else { theme.border })
            .when(on, |d| {
                d.bg(theme.primary).text_color(theme.primary_foreground)
            })
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .child(label)
    }

    fn render_pdf_search(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (counter, error) = self.active_view().map_or((String::new(), None), |v| {
            let s = &v.read(cx).search;
            let (current, total) = s.counter();
            let shown = !s.query.trim().is_empty() && s.error.is_none();
            let text = if shown {
                format!("{current} / {total}{}", if s.running { "…" } else { "" })
            } else {
                String::new()
            };
            (text, s.error.clone())
        });
        let history =
            (self.show_history && self.active.is_some() && !self.config.search_history.is_empty())
                .then(|| {
                    let hover = theme.list_hover;
                    div()
                        .id("history")
                        .absolute()
                        .top(px(38.))
                        .left_2()
                        .right_2()
                        .max_h_64()
                        .overflow_y_scroll()
                        .occlude()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .shadow_md()
                        .children(self.config.search_history.iter().enumerate().map(|(i, q)| {
                            let query = q.clone();
                            div()
                                .id(i)
                                .px_2()
                                .py_1()
                                .truncate()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child(q.clone())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_history = false;
                                    this.pdf_search
                                        .update(cx, |i, cx| i.set_value(query.clone(), window, cx));
                                    this.apply_pdf_search(cx);
                                }))
                        }))
                });
        div()
            .relative()
            .flex_none()
            .p_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Input::new(&self.pdf_search)
                    .small()
                    .cleanable(true)
                    .disabled(self.active.is_none()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pt_1()
                    .child(
                        self.toggle(
                            "case",
                            "Aa",
                            "大文字と小文字を区別する",
                            self.search_options.case_sensitive,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search_options.case_sensitive ^= true;
                            this.apply_pdf_search(cx);
                        })),
                    )
                    .child(
                        self.toggle(
                            "regex",
                            ".*",
                            "正規表現で検索する",
                            self.search_options.regex,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search_options.regex ^= true;
                            this.apply_pdf_search(cx);
                        })),
                    )
                    .child(
                        icon_button("search-history", "rotate-ccw-clock", None, "検索履歴", cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_history = !this.show_history;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(theme.danger)
                            .children(error),
                    )
                    .child(div().text_xs().child(counter))
                    .child(
                        icon_button("prev", "chevron-up", None, "前へ（Shift+Enter）", cx)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.step_pdf_search(false, cx)),
                            ),
                    )
                    .child(
                        icon_button("next", "chevron-down", None, "次へ（Enter）", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.step_pdf_search(true, cx))),
                    ),
            )
            // 後に描いた部品に隠れないようにする
            .children(history.map(|h| deferred(h).with_priority(1)))
    }

    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, primary) = (theme.muted_foreground, theme.primary);
        let mut tabs = div()
            .flex()
            .flex_none()
            .px_2()
            .gap_3()
            .border_b_1()
            .border_color(theme.border);
        for (name, tab) in [
            ("論文情報", InspectorTab::Info),
            ("メモ", InspectorTab::Notes),
        ] {
            let active = self.inspector == tab;
            tabs = tabs.child(
                div()
                    .id(name)
                    .py_2()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if active { primary } else { transparent_black() })
                    .when(!active, |d| d.text_color(muted))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inspector = tab;
                        cx.notify();
                    })),
            );
        }
        let content = match &self.detail {
            None => div()
                .text_color(muted)
                .child("論文を選ぶと、ここに情報が表示されます"),
            Some(d) if self.inspector == InspectorTab::Info => self.render_info(&d.paper, cx),
            Some(d) => self.render_notes(&d.notes, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_sm()
            .child(self.render_pdf_search(cx))
            .child(tabs)
            .child(
                div()
                    .id("inspector")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(content),
            )
    }

    fn render_info(&self, p: &Paper, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, link) = (theme.muted_foreground, theme.link);
        let b = &p.biblio;
        let id = p.id;
        let field = |name: &'static str| {
            div()
                .pt_3()
                .pb_0p5()
                .text_xs()
                .text_color(muted)
                .child(name)
        };
        let authors = b
            .authors
            .iter()
            .map(|a| a.display())
            .collect::<Vec<_>>()
            .join(", ");
        let mut journal = b.container_title.clone().unwrap_or_default();
        if let Some(v) = &b.volume {
            journal.push_str(&format!(" {v}"));
        }
        if let Some(v) = &b.issue {
            journal.push_str(&format!("({v})"));
        }
        if let Some(v) = &b.page {
            journal.push_str(&format!(", {v}"));
        }
        let issued = b.issued.map(|d| {
            let mut s = d.year.to_string();
            for v in [d.month, d.day].into_iter().flatten() {
                s.push_str(&format!("-{v:02}"));
            }
            s
        });
        let mut out = div().flex().flex_col().child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(b.title.clone()),
        );
        for (name, value) in [
            ("著者", Some(authors)),
            ("掲載誌", Some(journal)),
            ("出版日", issued),
        ] {
            if let Some(v) = value.filter(|v| !v.is_empty()) {
                out = out.child(field(name)).child(div().child(v));
            }
        }
        for (name, value, base) in [
            ("DOI", &b.doi, "https://doi.org/"),
            ("PMID", &b.pmid, "https://pubmed.ncbi.nlm.nih.gov/"),
        ] {
            if let Some(v) = value {
                let url = format!("{base}{v}");
                out = out.child(field(name)).child(
                    div()
                        .id(name)
                        .text_color(link)
                        .cursor_pointer()
                        .child(v.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
        }
        out = out
            .child(field("ラベル"))
            .child(div().flex().flex_wrap().gap_1().pb_1().children(
                p.label_ids.iter().filter_map(|l| {
                    let (l, path) = (*l, self.labels.path(*l)?);
                    Some(
                        div()
                            .id(SharedString::from(format!("label-{l}")))
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .pr_0p5()
                            .rounded_md()
                            .bg(theme.secondary)
                            .child(path)
                            .child(
                                icon_button("remove", "x", None, "ラベルを外す", cx)
                                    .size_5()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.change_papers(
                                            vec![id],
                                            move |s, id| async move {
                                                s.library.remove_label(id, l).await.map(drop)
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    )
                }),
            ));
        // PDFを開いているときは、一覧の選択とは別の論文を見ていることがある
        if self.active.is_none() {
            out = out.child(Input::new(&self.label_input).small());
        }
        out = out.child(field("ファイル"));
        for f in p.active_files() {
            let role = if f.role == FileRole::Main {
                "本文"
            } else {
                "補足"
            };
            let name = f.path.rsplit('/').next().unwrap_or_default().to_owned();
            out = out.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_none().text_color(muted).child(role))
                    .child(name),
            );
        }
        if p.active_files().next().is_none() {
            out = out.child(div().text_color(muted).child("PDFはありません"));
        }
        if let Some(a) = &b.abstract_text {
            out = out.child(field("Abstract")).child(div().child(a.clone()));
        }
        out
    }

    fn render_notes(&self, set: &AnnotationSet, cx: &App) -> Div {
        let muted = cx.theme().muted_foreground;
        let notes: Vec<_> = set
            .annotations
            .iter()
            .filter(|a| a.deleted_at.is_none())
            .collect();
        if notes.is_empty() {
            return div().text_color(muted).child("メモはまだありません");
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(notes.into_iter().map(|a| {
                let text = match &a.kind {
                    AnnotationKind::Highlight { text, .. } => text.clone(),
                    _ => String::new(),
                };
                div()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{}ページ", a.page)),
                    )
                    .child(div().text_color(muted).child(text))
                    .child(a.note.clone())
            }))
    }

    // ---- ダイアログ ----

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let input = self.template_input.clone();
        let handle = window.window_handle();
        self.run(
            async move { s.library.repository().settings().await },
            move |this, result, cx| match result {
                Ok(settings) => {
                    let template = settings.pdf_filename_template;
                    this.modal = Some(Modal::Settings {
                        template: template.clone(),
                    });
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            input.update(cx, |i, cx| i.set_value(template, window, cx));
                        });
                    });
                }
                Err(e) => this.status = e.to_string().into(),
            },
            cx,
        );
    }

    fn apply_template(&mut self, rename: bool, cx: &mut Context<Self>) {
        let template = self.template_input.read(cx).value().trim().to_owned();
        let Some(s) = self.session.clone() else {
            return;
        };
        self.modal = None;
        self.run(
            async move {
                s.library.set_filename_template(&template).await?;
                if !rename {
                    return Ok(None);
                }
                s.library.rename_all_pdfs(false).await.map(Some)
            },
            |this, result: papermagi_core::Result<_>, cx| {
                this.status = match result {
                    Err(e) => e.to_string(),
                    Ok(None) => "名前の書式を保存しました".into(),
                    Ok(Some((done, errors))) if errors.is_empty() => {
                        format!("{}件の名前を変えました", done.len())
                    }
                    Ok(Some((done, errors))) => {
                        format!(
                            "{}件の名前を変えました。{}件は変えられませんでした: {}",
                            done.len(),
                            errors.len(),
                            errors[0]
                        )
                    }
                }
                .into();
                this.reload(cx);
            },
            cx,
        );
    }

    fn render_modal(&self, modal: &Modal, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let cancel = |label: &'static str, cx: &Context<Self>| {
            Button::new("cancel")
                .small()
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }))
        };
        let buttons = div().flex().flex_wrap().justify_end().gap_2().pt_2();
        let heading = |s: String| div().text_base().font_weight(FontWeight::SEMIBOLD).child(s);
        let mut card = div()
            .w(px(560.))
            .p_5()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .shadow_lg()
            .bg(theme.background)
            .text_sm();
        card =
            match modal {
                Modal::Duplicates(list) => {
                    let c = &list[0];
                    let d = &c.duplicates[0];
                    let paper_id = d.paper_id;
                    let action = |id: &'static str,
                                  label: &'static str,
                                  a: Option<ImportAction>,
                                  cx: &Context<Self>| {
                        Button::new(id).small().label(label).on_click(
                            cx.listener(move |this, _, _, cx| this.resolve_duplicate(a, cx)),
                        )
                    };
                    let attach = ImportAction::AttachTo {
                        paper_id,
                        role: FileRole::Supporting,
                    };
                    card.child(heading("同じ論文が登録されています".into()))
                        .child(format!("取り込むPDF: {}", c.file_name))
                        .child(format!(
                            "登録済み: {}{}",
                            d.title,
                            if d.in_trash {
                                "（ゴミ箱の中）"
                            } else {
                                ""
                            }
                        ))
                        .when(list.len() > 1, |x| {
                            x.child(
                                div()
                                    .text_color(muted)
                                    .child(format!("残り{}件", list.len())),
                            )
                        })
                        .child(
                            buttons
                                .child(action(
                                    "new",
                                    "別の論文として登録",
                                    Some(ImportAction::CreateNew),
                                    cx,
                                ))
                                .child(action("attach", "補足資料として追加", Some(attach), cx))
                                .child(action(
                                    "merge",
                                    "統合する",
                                    Some(ImportAction::MergeInto { paper_id }),
                                    cx,
                                ))
                                .child(action("skip", "取り込まない", None, cx).primary()),
                        )
                }
                Modal::AddIdentifiers => card
                    .child(heading("DOI / PMIDから追加".into()))
                    .child(
                        div()
                            .h(px(140.))
                            .child(Textarea::new(&self.identifiers_input).size_full()),
                    )
                    .child(buttons.child(cancel("やめる", cx)).child(
                        Button::new("add").small().primary().label("追加").on_click(
                            cx.listener(|this, _, window, cx| this.add_identifiers(window, cx)),
                        ),
                    )),
                Modal::ConfirmPurge(ids) => {
                    let ids = ids.clone();
                    card.child(heading(format!(
                        "{}件の論文を完全に削除しますか？",
                        ids.len()
                    )))
                    .child("PDFとメモも同期フォルダから消えます。元に戻せません。")
                    .child(
                        buttons.child(cancel("やめる", cx)).child(
                            Button::new("purge-ok")
                                .small()
                                .danger()
                                .label("完全に削除")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.modal = None;
                                    this.selected.clear();
                                    this.change_papers(
                                        ids.clone(),
                                        |s, id| async move { s.library.purge(id).await },
                                        cx,
                                    );
                                })),
                        ),
                    )
                }
                Modal::Settings { template } => {
                    let current = self.template_input.read(cx).value().to_string();
                    let valid = filename::resolve_template(&current);
                    // 選んでいる論文を例にする
                    let example = self.detail.as_ref().map(|d| &d.paper.biblio).and_then(|b| {
                        let stem = filename::stem(valid.as_ref().ok()?, b, FileRole::Main).ok()?;
                        let path = layout::pdf(&stem).ok()?;
                        Some(format!("例: {}", path.file_name()))
                    });
                    let hover = theme.list_hover;
                    let selected_bg = theme.list_active;
                    card.child(heading("PDFの名前".into()))
                        .children(filename::PRESETS.iter().map(|(_, t)| {
                            div()
                                .id(*t)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(*t == current, |d| d.bg(selected_bg))
                                .hover(move |s| s.bg(hover))
                                .child(describe_template(t))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.template_input
                                        .update(cx, |i, cx| i.set_value(*t, window, cx));
                                    cx.notify();
                                }))
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .pt_2()
                                .child("書式を直接編集することもできます"),
                        )
                        .child(Input::new(&self.template_input).small())
                        .child(match &valid {
                            Err(e) => div().text_xs().text_color(danger).child(e.to_string()),
                            Ok(_) => div()
                                .text_xs()
                                .text_color(muted)
                                .child(example.unwrap_or_default()),
                        })
                        .child(
                            buttons
                                .child(cancel("やめる", cx))
                                .child(
                                    Button::new("template-new")
                                        .small()
                                        .disabled(valid.is_err() || *template == current)
                                        .label("これから追加するPDFだけ")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_template(false, cx)
                                        })),
                                )
                                .child(
                                    Button::new("template-all")
                                        .small()
                                        .primary()
                                        .disabled(valid.is_err())
                                        .label("既存のPDFにも適用")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_template(true, cx)
                                        })),
                                ),
                        )
                }
            };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.overlay)
            .child(card)
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("PaperMagi"))
            .child("Google DriveやOneDriveなどの同期フォルダの中に、論文を保存するフォルダを1つ用意してください。")
            .child(
                Button::new("choose")
                    .primary()
                    .label("フォルダを選ぶ")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
            )
    }
}

/// 書式を読みやすい日本語にする。
fn describe_template(t: &str) -> String {
    let mut s = t.replace(['[', ']'], "");
    for (from, to) in [
        ("{title_full}", "題名（全体）"),
        ("{title}", "題名"),
        ("{year}", "年"),
        ("{journal_short}", "略誌名"),
        ("{journal}", "誌名"),
        ("{author}", "著者"),
    ] {
        s = s.replace(from, to);
    }
    s
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = if self.busy > 0 && self.status.is_empty() {
            "処理中…".into()
        } else {
            self.status.clone()
        };
        let body = if self.session.is_none() {
            self.render_welcome(cx).into_any_element()
        } else {
            let center = match self.active_view() {
                Some(v) => v.into_any_element(),
                None => self.render_list(cx).into_any_element(),
            };
            h_resizable("panes")
                .child(
                    resizable_panel()
                        .size(px(220.))
                        .size_range(px(160.)..px(400.))
                        .child(self.render_sidebar(cx)),
                )
                .child(
                    resizable_panel().child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .child(self.render_tabs(cx))
                            .child(div().flex_1().min_h_0().child(center)),
                    ),
                )
                .child(
                    resizable_panel()
                        .size(px(320.))
                        .size_range(px(240.)..px(560.))
                        .child(self.render_inspector(cx)),
                )
                .into_any_element()
        };
        let theme = cx.theme();
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                // PDFを開いていればPDF内検索、そうでなければ一覧の検索
                let input = if this.active.is_some() {
                    &this.pdf_search
                } else {
                    &this.list_search
                };
                input.update(cx, |i, cx| i.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                if let Some(i) = this.active {
                    this.close_tab(i, cx);
                }
            }))
            .child(div().flex_1().min_h_0().child(body))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_6()
                    .px_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .border_t_1()
                    .border_color(theme.border)
                    .child(div().flex_1().truncate().child(status))
                    .child(format!("{}件", self.rows.len())),
            )
            .children(
                self.modal
                    .as_ref()
                    .map(|m| self.render_modal(m, cx).into_any_element()),
            )
    }
}
