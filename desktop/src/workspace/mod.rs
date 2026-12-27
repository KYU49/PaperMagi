//! ウィンドウ全体の状態と操作。画面の部品ごとの描画は、下のモジュールに分けている。
//!
//! いちばん左に固定した「論文リスト」と、開いた論文をタブで切り替える。論文を開いている間は
//! 一覧を出さず、PDFを広く表示する。

mod ai_settings;
mod chat;
mod cite;
mod dialogs;
mod drive;
mod edit;
mod files;
mod info;
mod list;
mod marks;
mod memo;
mod mendeley;
mod merge;
mod models;
mod network_settings;
mod palette;
mod reader;
mod sidebar;
mod translate;
mod translate_settings;

use crate::{
    config::{Appearance, Config, LastView},
    ime,
    llama::{ChatServer, Found},
    locale,
    pdf_view::{ClearSelection, PdfEvent, PdfView},
    session::Session,
    theme,
    ui::{self, Kind, button, icon_button},
};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme,
    input::{Escape, InputEvent, InputState, TextareaState},
    resizable::{ResizableState, h_resizable, resizable_panel, resize_handle},
    scroll::ScrollableElement,
};
use models::Download;
use papermagi_core::{
    cache::{Counts, LabelSort, ListQuery, PaperRow, Scope, SortKey},
    identifiers,
    library::{
        ImportAction, ImportCandidate, KnownReference, LinkedPdf, Loading, MissingFile, OpenLink,
        RETRACTION_INTERVAL, SyncReport,
    },
    model::{AnnotationSet, LabelSet, MarkSet, Paper, PaperFile},
    references,
};
use papermagi_pdf::{PdfEngine, search::SearchOptions};
use rust_i18n::t;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::runtime::Handle;
use translate_settings::AfterLicense;
use uuid::Uuid;

actions!(
    papermagi,
    [
        FocusSearch,
        CloseTab,
        CloseDialog,
        CopyReferences,
        DeleteLabel,
        RenameLabel,
        OpenPalette
    ]
);

struct Tab {
    paper_id: Uuid,
    title: SharedString,
    view: Entity<PdfView>,
}

/// 選んでいるか、開いている論文。
struct Detail {
    paper: Paper,
    notes: AnnotationSet,
}

/// PDFの右側に出すもの。
#[derive(Clone, Copy, PartialEq)]
enum ReaderSide {
    Notes,
    Info,
    Ai,
}

#[derive(Clone, Copy, PartialEq)]
enum SettingsTab {
    General,
    Network,
    Ai,
    Translate,
}

/// 裏の処理。捨てると止まる。
struct Running {
    abort: tokio::task::AbortHandle,
    _task: Task<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

struct Status {
    text: SharedString,
    error: bool,
    /// 「一覧」を押すと出す内容。
    problems: Option<Rc<Problems>>,
    /// この論文を読んでいる間だけ出す。
    paper: Option<Uuid>,
}

/// 知らせの中に入れる、論文のタイトル。
fn shorten(title: &str) -> String {
    match title.char_indices().nth(TITLE_IN_MESSAGE) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_owned(),
    }
}

/// 取り込めなかったもの。
#[derive(Default)]
struct Problems {
    missing: Vec<MissingFile>,
    errors: Vec<String>,
}

/// 取り込みの結果。
#[derive(Default)]
struct Imported {
    added: usize,
    papers: Vec<Uuid>,
    known: usize,
    problems: Problems,
    duplicates: Vec<ImportCandidate>,
    fillable: Vec<KnownReference>,
    /// 文献ファイルに書かれていたPDF。
    pdfs: Vec<LinkedPdf>,
}

/// PDFではなく、文献ファイルとして読むもの。
fn is_reference_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        let known = references::EXTENSIONS.iter();
        known.into_iter().any(|x| e.eq_ignore_ascii_case(x))
    })
}

/// 同期フォルダの変更の知らせを受けてから、読み直すまでの時間。
const SETTLE: Duration = Duration::from_secs(1);
/// 続けて届いているとき、取り込みの間を空ける時間。すべてのファイルを調べるので、負担が大きい。
const SYNC_INTERVAL: Duration = Duration::from_secs(5);
/// 開いてから最初の同期の間に、読めた論文を画面に出す間隔。
const LOADING_INTERVAL: Duration = Duration::from_secs(1);
/// 知らせに入れるタイトルの長さ。
const TITLE_IN_MESSAGE: usize = 40;
/// 並べ替えの初期状態（追加した日の新しい順）。
const DEFAULT_SORT: (SortKey, bool) = (SortKey::AddedAt, false);

enum Modal {
    /// 重複したPDFの扱いを1件ずつ選ぶ。
    Duplicates(Vec<ImportCandidate>),
    /// 登録済みの論文に、文献ファイルにあった情報を書き足すか選ぶ。
    KnownReferences(Vec<KnownReference>),
    AddIdentifiers,
    /// 取得できなかったPDFを、ブラウザで開いてもらう。
    OpenLinks(Vec<OpenLink>),
    /// 重複した論文の統合。
    Merge(merge::MergeDialog),
    /// Mendeley Desktopから取り込む内容の確認。
    Mendeley(mendeley::MendeleyDialog),
    /// 取り込めなかったものの一覧。
    Problems(Rc<Problems>),
    ConfirmPurge(Vec<Uuid>),
    RemoveLabel {
        papers: Vec<Uuid>,
        label: Uuid,
        /// 下位のラベルも外す。
        below: bool,
        name: SharedString,
    },
    DeleteLabel(Uuid),
    TrashFile {
        paper: Uuid,
        file: files::Item,
    },
    /// PDFの注釈の削除。
    DeleteNote(Entity<PdfView>, String),
    /// PDFを待っている注釈の削除。
    DeleteWaiting(Uuid, String),
    ClearChat(Uuid),
    Settings {
        tab: SettingsTab,
        /// PDFのファイル名の形式。ライブラリを開いていなければ `None`。
        template: Option<String>,
        network: Box<network_settings::NetworkSettings>,
        ai: Box<ai_settings::AiSettings>,
        /// 手元にあるモデル。`None` は確認中。
        found: Option<Found>,
    },
    /// 翻訳モデルの利用条件。
    License(AfterLicense),
    Marks(marks::MarkEditor),
    Drive(Box<drive::DriveWizard>),
    Cite(cite::CiteDialog),
    Edit(Box<edit::BiblioEditor>),
}

/// 一覧からラベルへドラッグしている論文。
#[derive(Clone)]
struct DraggedPapers(Vec<Uuid>);

impl Render for DraggedPapers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::drag_tag(tr!("list.dragging", n = self.0.len()), cx)
    }
}

/// 並べ替えるためにドラッグしているラベル。
#[derive(Clone)]
struct DraggedLabel(Uuid, SharedString);

impl Render for DraggedLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::drag_tag(self.1.clone(), cx)
    }
}

/// ドラッグしている、右の欄の境目。
struct DetailEdge;

impl Render for DetailEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub struct Workspace {
    config: Config,
    runtime: Handle,
    pdf: Option<PdfEngine>,
    session: Option<Arc<Session>>,
    /// 保存先を開いている途中。
    opening: bool,
    /// 開いてから最初の同期の間だけ `Some`。中身は、画面に出す進み具合。
    loading: Option<Option<Loading>>,
    focus: FocusHandle,

    scope: Scope,
    rows: Vec<PaperRow>,
    counts: Counts,
    labels: LabelSet,
    marks: MarkSet,
    label_naming: Option<sidebar::LabelInput>,
    /// ドラッグしているラベル。
    dragged_label: Option<Uuid>,
    sidebar_scroll: ScrollHandle,
    /// 右クリックしたラベルと、メニューを出す位置。
    label_menu: Option<(Uuid, Point<Pixels>)>,
    /// ラベルの並べ替えのメニュー。
    label_sort_menu: Option<Point<Pixels>>,
    /// 一覧の論文を右クリックしたときのメニュー。選んでいる論文に効く。
    paper_menu: Option<Point<Pixels>>,
    /// 書誌情報の著者名が、2行に収まらないか。
    authors_long: bool,
    /// 著者名を全て出しているか。論文を変えたら閉じる。
    authors_open: bool,
    sort: (SortKey, bool),
    search_all: bool,
    selected: Vec<Uuid>,
    anchor: Option<usize>,
    list_scroll: UniformListScrollHandle,
    column_drag: Option<list::ColumnDrag>,
    /// 右の欄の幅を変えている間か。
    detail_drag: bool,
    /// 右の欄の、今の幅。
    detail_width: f32,
    /// 論文リストが狭いので、日付の列を出さない。
    narrow: bool,

    tabs: Vec<Tab>,
    /// `None` は、閉じられない一覧のタブ。
    active: Option<usize>,

    detail: Option<Detail>,
    reader_side: ReaderSide,
    /// 読み込んだ、AIとの会話。
    chats: HashMap<Uuid, chat::Chat>,
    chat_input: Entity<TextareaState>,
    chat_server: ChatServer,
    /// 質問がしばらくないときに、`chat_server` を止める。
    chat_idle: Option<Task<()>>,
    jobs: translate::Jobs,
    /// ダウンロード中の翻訳モデル。
    downloads: HashMap<usize, Download>,
    /// マークを選ぶメニューの対象と、出す位置。
    mark_menu: Option<(Vec<Uuid>, Point<Pixels>)>,
    /// Mendeley Desktopから取り込んでいる間だけ `Some`。
    mendeley: Option<mendeley::Importing>,
    /// 追加の方法を選ぶメニューを出す位置。
    import_menu: Option<Point<Pixels>>,
    /// 保存先を選ぶメニューを出す位置。
    library_menu: Option<Point<Pixels>>,
    /// 手順の画面のほかで、ブラウザでのログインを待っている。
    signing_in: Option<Running>,
    /// ファイルを右クリックしたときのメニューの対象と、出す位置。
    file_menu: Option<(Uuid, files::Item, Point<Pixels>)>,
    modal: Option<Modal>,
    palette: Option<palette::Palette>,
    /// 書式付きのコピーに使う。Linuxでは、これを捨てるとコピーした内容も消える。
    clipboard: Option<arboard::Clipboard>,
    status: Option<Status>,
    status_timer: Option<Task<()>>,
    busy: usize,

    list_search: Entity<InputState>,
    label_input: Entity<InputState>,
    memo: memo::MemoBox,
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
        let mut input = || cx.new(|cx| InputState::new(window, cx));
        let (list_search, label_input, pdf_search, template_input) =
            (input(), input(), input(), input());
        let identifiers_input = cx.new(|cx| TextareaState::new(window, cx));
        let chat_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &chat_input,
                window,
                |this, _, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::PressEnter { shift: false, .. }) {
                        this.send_chat(window, cx);
                    }
                },
            ),
            // 終了する前に、書き込み待ちの注釈をPDFに書き込む
            cx.on_app_quit(|this, cx| {
                for t in &this.tabs {
                    t.view.update(cx, |v, cx| v.save_all(cx));
                }
                this.save_memo_now(cx);
                this.save_titles_now();
                this.remember_view(cx);
                this.stop_jobs(cx);
                this.stop_loading();
                async {}
            }),
            // 他のアプリから戻ってきたら、そこでの変更をすぐに取り込む
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.sync(cx);
                }
            }),
            // OSの明るさの設定が変わったとき
            cx.observe_window_appearance(window, |this, window, cx| {
                theme::follow(this.config.appearance, window, cx);
            }),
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
                            let ids = match this.active {
                                // PDFを開いているときは、一覧の選択ではなく、読んでいる論文に付ける
                                Some(i) => vec![this.tabs[i].paper_id],
                                None => this.selected.clone(),
                            };
                            this.add_label(ids, path, cx);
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
        // 変更の知らせが届かないフォルダや、Google Driveのために、定期的にも確かめる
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
        let mut this = Self {
            config,
            runtime,
            pdf,
            session: None,
            focus: cx.focus_handle(),
            scope: Scope::All,
            rows: vec![],
            counts: Counts::default(),
            labels: LabelSet::default(),
            marks: MarkSet::default(),
            label_naming: None,
            dragged_label: None,
            sidebar_scroll: ScrollHandle::new(),
            label_menu: None,
            label_sort_menu: None,
            paper_menu: None,
            authors_long: false,
            authors_open: false,
            sort: DEFAULT_SORT,
            search_all: false,
            selected: vec![],
            anchor: None,
            list_scroll: UniformListScrollHandle::new(),
            column_drag: None,
            detail_drag: false,
            detail_width: ui::DETAIL_WIDTH,
            narrow: false,
            tabs: vec![],
            active: None,
            detail: None,
            reader_side: ReaderSide::Notes,
            chats: HashMap::new(),
            chat_input,
            chat_server: ChatServer::default(),
            chat_idle: None,
            jobs: translate::Jobs::default(),
            downloads: HashMap::new(),
            mark_menu: None,
            mendeley: None,
            import_menu: None,
            library_menu: None,
            signing_in: None,
            file_menu: None,
            modal: None,
            palette: None,
            clipboard: None,
            status: None,
            status_timer: None,
            busy: 0,
            opening: false,
            loading: None,
            list_search,
            label_input,
            memo: memo::MemoBox::new(window, cx),
            pdf_search,
            template_input,
            identifiers_input,
            search_options: SearchOptions::default(),
            show_history: false,
            _subscriptions: subscriptions,
        };
        this.set_placeholders(window, cx);
        theme::follow(this.config.appearance, window, cx);
        this
    }

    /// 左の欄の幅を変え終えたら、次に開いたときのために残す。
    fn remember_sidebar(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&Entity<ResizableState>, &mut Window, &mut App) + 'static {
        let this = cx.entity();
        move |state, _, cx| {
            let width = state.read(cx).sizes().first().copied();
            if let Some(width) = width {
                this.update(cx, |this, _| {
                    this.config.sidebar_width = Some(width.into());
                    this.config.save();
                });
            }
        }
    }

    /// 右の欄の幅。一覧でも論文を読むときも同じ。狭いウィンドウでは、残りの半分までにする。
    fn fit_detail(&self, window: &Window) -> f32 {
        let sidebar = self.config.sidebar_width.unwrap_or(ui::SIDEBAR_WIDTH);
        let (min, max) = ui::DETAIL_RANGE.into_inner();
        let room = (f32::from(window.viewport_size().width) - sidebar) / 2.;
        let width = self.config.detail_width.unwrap_or(ui::DETAIL_WIDTH);
        width.clamp(min, max.min(room).max(min))
    }

    /// `main` の右に、幅を変えられる欄を置く。`side` がなければ、境目だけを重ねる。
    fn beside(
        &self,
        main: impl IntoElement,
        side: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = || div().w(px(self.detail_width)).h_full().flex_none();
        let edge = resize_handle("detail-edge", Axis::Horizontal)
            .on_drag(DetailEdge, |_, _, _, cx| cx.new(|_| DetailEdge));
        div()
            .relative()
            .size_full()
            .flex()
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DetailEdge>, _, cx| {
                let width = f32::from(e.bounds.right() - e.event.position.x);
                let (min, max) = ui::DETAIL_RANGE.into_inner();
                this.config.detail_width = Some(width.clamp(min, max));
                this.detail_drag = true;
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().h_full().child(main))
            .children(side.map(|side| pane().child(side)))
            .child(pane().absolute().top_0().right_0().child(edge))
    }

    fn set_appearance(&mut self, to: Appearance, window: &Window, cx: &mut Context<Self>) {
        self.config.appearance = to;
        self.config.save();
        theme::follow(to, window, cx);
        cx.notify();
    }

    fn set_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (input, text) in [
            (&self.list_search, tr!("list.search")),
            (&self.label_input, tr!("label.placeholder")),
            (&self.pdf_search, tr!("reader.search")),
        ] {
            input.update(cx, |i, cx| i.set_placeholder(text, window, cx));
        }
        let text = format!(
            "{}\n{}",
            tr!("import.identifier_placeholder"),
            tr!("import.example")
        );
        self.identifiers_input
            .update(cx, |i, cx| i.set_placeholder(text, window, cx));
        let text = tr!("ai.placeholder");
        self.chat_input
            .update(cx, |i, cx| i.set_placeholder(text, window, cx));
    }

    /// 表示する言語を変える。`None` はOSに合わせる。
    fn set_language(
        &mut self,
        language: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let resolved = locale::resolve(language.as_deref());
        self.config.language = language;
        self.config.save();
        papermagi_core::set_locale(&resolved);
        theme::set_language(&resolved, cx);
        self.set_placeholders(window, cx);
        cx.notify();
    }

    /// 起動したとき、最後に開いたものを開く。
    pub fn open_last(&mut self, cx: &mut Context<Self>) {
        if self.config.last_drive
            && let Some(library) = self.config.drive.clone()
        {
            self.open_drive(library, false, cx);
        } else if let Some(folder) = self.config.library.clone().filter(|p| p.is_dir()) {
            self.open_folder(folder, cx);
        }
    }

    /// 結果を知らせる。しばらくすると消える。
    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(Status {
            text: text.into(),
            error: false,
            problems: None,
            paper: None,
        });
        self.status_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                this.status = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// 失敗を知らせる。読み落とさないように、閉じるまで残す。
    pub fn fail(&mut self, text: impl ToString, cx: &mut Context<Self>) {
        self.opening = false;
        self.status = Some(Status {
            text: text.to_string().into(),
            error: true,
            problems: None,
            paper: None,
        });
        self.status_timer = None;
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
                    Err(e) => this.fail(tr!("common.failed", detail = e), cx),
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
        self.start_opening(cx);
        self.run(
            async move { Session::open(&path, pdf, runtime).await },
            move |this, result, cx| match result {
                Ok(session) => {
                    this.config.library = Some(folder);
                    this.config.last_drive = false;
                    this.opened(session, cx);
                }
                Err(e) => this.fail(tr!("folder.open_failed", detail = e), cx),
            },
            cx,
        );
    }

    fn start_opening(&mut self, cx: &mut Context<Self>) {
        self.opening = true;
        self.status = None;
        cx.notify();
    }

    fn opened(&mut self, mut session: Session, cx: &mut Context<Self>) {
        self.stop_jobs(cx);
        self.stop_loading();
        self.opening = false;
        self.close_all_tabs(cx);
        let last = self.config.last_view.clone();
        let last = last.filter(|v| v.library == session.id);
        let changes = session.watch();
        let session = Arc::new(session);
        if let Some(mut changes) = changes {
            let library = Arc::downgrade(&session);
            cx.spawn(async move |this, cx| {
                while let Some(first) = changes.recv().await {
                    // 同期ソフトは、いくつものファイルを続けて書き込む
                    cx.background_executor().timer(SETTLE).await;
                    let mut paths = HashSet::from([first]);
                    while let Ok(path) = changes.try_recv() {
                        paths.insert(path);
                    }
                    let Some(s) = library.upgrade() else { return };
                    let news = cx.background_spawn(async move {
                        for path in paths {
                            let news = match &path {
                                Some(p) => s.library.is_news(p).await,
                                None => true,
                            };
                            if news {
                                return true;
                            }
                        }
                        false
                    });
                    let news = news.await;
                    let done = this.update(cx, |this, cx| match news {
                        true => this.sync(cx),
                        false => this.check_files(cx),
                    });
                    if done.is_err() {
                        return;
                    }
                    if news {
                        cx.background_executor().timer(SYNC_INTERVAL).await;
                    }
                }
            })
            .detach();
        }
        self.session = Some(session);
        self.signing_in = None;
        self.config.save();
        self.status = None;
        self.scope = last.as_ref().map_or(Scope::All, |v| v.scope);
        self.selected.clear();
        self.detail = None;
        self.reload(cx);
        if let Some(last) = last {
            self.restore_tabs(last, cx);
        }
        self.load(cx);
    }

    /// 開いた後に、同期フォルダを裏で調べる。読めた論文から一覧に出す。
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.loading = Some(None);
        let library = s.clone();
        let task = self
            .runtime
            .spawn(async move { library.library.sync().await });
        cx.spawn(async move |this, cx| {
            while !task.is_finished() {
                cx.background_executor().timer(LOADING_INTERVAL).await;
                let same = this.update(cx, |this, cx| {
                    let same = this.shows(&s);
                    if same && !task.is_finished() {
                        this.show_loading(s.library.loading(), cx);
                    }
                    same
                });
                if !same.unwrap_or(false) {
                    return;
                }
            }
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this.shows(&s) {
                    return;
                }
                this.loading = None;
                match result {
                    Ok(r) => this.synced(r, cx),
                    Err(e) => this.fail(tr!("common.failed", detail = e), cx),
                }
                this.check_retractions(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn shows(&self, session: &Arc<Session>) -> bool {
        let shown = self.session.as_ref();
        shown.is_some_and(|s| Arc::ptr_eq(s, session))
    }

    fn show_loading(&mut self, now: Option<Loading>, cx: &mut Context<Self>) {
        if now.is_some() && self.loading != Some(now) {
            self.loading = Some(now);
            self.refresh(cx);
            self.refresh_counts(cx);
            cx.notify();
        }
    }

    /// 開いているフォルダを裏で調べていれば、やめる。
    fn stop_loading(&mut self) {
        self.loading = None;
        if let Some(s) = &self.session {
            s.library.stop();
        }
    }

    /// 前に開いていたタブを戻す。PDFは、見るときまで読み込まない。
    fn restore_tabs(&mut self, last: LastView, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone().filter(|_| !last.tabs.is_empty()) else {
            return;
        };
        let session = s.clone();
        self.run(
            async move {
                let mut found = vec![];
                for (i, (id, file)) in last.tabs.into_iter().enumerate() {
                    // 消えた論文と、ゴミ箱に入れた論文は開かない
                    if let Ok(p) = s.library.repository().paper(id).await
                        && p.deleted_at.is_none()
                        && p.active_files().next().is_some()
                    {
                        found.push((p, file, last.active == Some(i)));
                    }
                }
                found
            },
            move |this, found, cx| {
                let same = this.shows(&session);
                // 読み込みを待つ間に、利用者が操作したとき
                if !same || !this.tabs.is_empty() {
                    return;
                }
                let mut active = None;
                for (p, file, on) in found {
                    this.add_tab(session.clone(), &p, file, cx);
                    if on {
                        active = Some(this.tabs.len() - 1);
                    }
                }
                if active.is_some() {
                    this.activate_tab(active, cx);
                }
                this.remember_view(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// 開いているタブと選んでいる分類を覚える。
    fn remember_view(&mut self, cx: &App) {
        let Some(library) = self.session.as_ref().map(|s| s.id) else {
            return;
        };
        let tab = |t: &Tab| {
            let v = t.view.read(cx);
            (t.paper_id, v.files.get(v.file).map(|f| f.id))
        };
        let view = Some(LastView {
            library,
            scope: self.scope,
            tabs: self.tabs.iter().map(tab).collect(),
            active: self.active,
        });
        if self.config.last_view != view {
            self.config.last_view = view;
            self.config.save();
        }
    }

    /// 撤回された論文がないかを、裏で調べる。通信できなければ、次に開いたときに調べる。
    fn check_retractions(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let library = s.clone();
        let task = self.runtime.spawn(async move {
            let mut found = 0;
            while let Some(http) = &s.http {
                let Ok(r) = s.library.check_retractions(http).await else {
                    break;
                };
                found += r.found;
                if !r.more {
                    break;
                }
                tokio::time::sleep(RETRACTION_INTERVAL).await;
            }
            found
        });
        cx.spawn(async move |this, cx| {
            let found = task.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                // 調べている間に、別のライブラリを開いたとき
                let same = this.shows(&library);
                if found > 0 && same {
                    this.say(tr!("retraction.found", n = found), cx);
                    this.reload(cx);
                }
            });
        })
        .detach();
    }

    /// 無料で公開されているPDFを探して追加する。
    fn find_pdfs(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.say(tr!("pdf.finding"), cx);
        self.run(
            async move {
                match &s.http {
                    Some(http) => s.library.find_open_pdfs(http, &ids).await,
                    None => Err(papermagi_core::Error::Http(
                        t!("import.offline").into_owned(),
                    )),
                }
            },
            |this, result, cx| match result {
                Ok(r) => {
                    let text = r.summary();
                    if r.error.is_some() {
                        this.fail(text, cx);
                    } else if text.is_empty() {
                        this.status = None;
                    } else {
                        this.say(text, cx);
                    }
                    if !r.links.is_empty() && this.modal.is_none() {
                        this.modal = Some(Modal::OpenLinks(r.links));
                    }
                    this.reload(cx);
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("folder.choose_prompt")),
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

    /// 開いているPDFが、ほかのアプリで変わっていないか確かめる。
    fn check_files(&mut self, cx: &mut Context<Self>) {
        for t in &self.tabs {
            t.view.update(cx, |v, cx| v.check_file(cx));
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone().filter(|_| !self.signed_out()) else {
            return;
        };
        self.check_files(cx);
        self.run(
            async move { s.library.sync().await },
            |this, result, cx| this.synced(result, cx),
            cx,
        );
    }

    fn synced(&mut self, result: papermagi_core::Result<SyncReport>, cx: &mut Context<Self>) {
        match result {
            Ok(r) => {
                if let Some(e) = r.errors.first() {
                    self.fail(tr!("folder.unreadable", detail = e), cx);
                }
                if r.updated + r.removed + r.conflicts_resolved > 0 {
                    self.reload(cx);
                }
            }
            // 別のフォルダに切り替えた
            Err(papermagi_core::Error::Stopped) => {}
            // ログインが切れたときは、別の知らせを出す
            Err(_) if self.signed_out() => {}
            Err(e) => self.fail(tr!("folder.check_failed", detail = e), cx),
        }
    }

    /// 一覧、件数、ラベルなどをすべて読み直す。
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.refresh_counts(cx);
        self.load_detail(cx);
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move {
                let repo = s.library.repository();
                Ok::<_, papermagi_core::Error>((repo.labels().await?, repo.marks().await?))
            },
            |this, result, cx| match result {
                Ok((labels, marks)) => {
                    (this.labels, this.marks) = (labels, marks);
                    let gone = match this.scope {
                        Scope::Label(id) => this.labels.path(id).is_none(),
                        Scope::Mark(id) => !this.marks.active().iter().any(|m| m.id == id),
                        _ => false,
                    };
                    // 前に選んでいたラベルが、ほかの端末で削除されたとき
                    if gone {
                        this.scope = Scope::All;
                        this.refresh(cx);
                    }
                }
                Err(e) => this.fail(e, cx),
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
            Ok(rows) => {
                self.rows = rows;
                self.jobs.fill_titles(&mut self.rows);
                self.translate_titles(None, cx);
            }
            Err(e) => self.fail(e, cx),
        }
        cx.notify();
    }

    fn refresh_counts(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.library.counts() },
            |this, result, cx| match result {
                Ok(c) => this.counts = c,
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    fn load_detail(&mut self, cx: &mut Context<Self>) {
        self.load_chat(cx);
        let id = match self.active {
            Some(i) => Some(self.tabs[i].paper_id),
            None => self.selected.last().copied(),
        };
        let (Some(s), Some(id)) = (self.session.clone(), id) else {
            self.detail = None;
            self.show_memo(cx);
            cx.notify();
            return;
        };
        self.run(
            async move {
                let repo = s.library.repository();
                Ok::<_, papermagi_core::Error>(Detail {
                    paper: s.library.paper(id).await?,
                    notes: repo.annotations(id).await?,
                })
            },
            |this, result, cx| {
                let before = this.detail.take().map(|d| d.paper.id);
                this.detail = result.ok();
                if before != this.detail.as_ref().map(|d| d.paper.id) {
                    this.authors_open = false;
                }
                this.show_memo(cx);
                if let (Some(d), Some(v)) = (&this.detail, this.active_view())
                    && v.read(cx).paper_id == d.paper.id
                {
                    let notes = d.notes.annotations.clone();
                    v.update(cx, |v, cx| v.set_notes(notes, cx));
                }
                // PDFのない論文は、選んだときを「開いたとき」とみなす
                if let Some(Detail { paper, .. }) = &this.detail
                    && paper.active_files().next().is_none()
                    && paper.abstract_ja.as_ref().is_some_and(|t| t.is_draft())
                {
                    this.redo_drafts(paper.id, cx);
                }
            },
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
                    this.fail(e, cx);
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
        self.remember_view(cx);
    }

    // ---- 取り込み ----

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("import.choose")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| this.import(paths, cx));
            }
        })
        .detach();
    }

    /// PDFと文献ファイル（BibTeX / RIS / CSL-JSON）を取り込む。
    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.say(tr!("import.running", n = paths.len()), cx);
        self.run(
            async move {
                let mut out = Imported::default();
                for p in paths {
                    let name = p
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    let result = async {
                        let data = std::fs::read(&p).map_err(|e| e.to_string())?;
                        if is_reference_file(&p) {
                            let r = s.library.import_references(&data, p.parent()).await;
                            let r = r.map_err(|e| e.to_string())?;
                            out.added += r.added;
                            out.known += r.known;
                            out.fillable.extend(r.fillable);
                            out.pdfs.extend(r.pdfs);
                            out.problems.missing.extend(r.missing);
                            let problems = r.problems.into_iter();
                            let problems = problems.map(|t| format!("{name}: {t}"));
                            out.problems.errors.extend(problems);
                            return Ok(());
                        }
                        let http = s.http.as_ref().map(|h| h as _);
                        let c = s
                            .library
                            .prepare_import(data, &name, http)
                            .await
                            .map_err(|e| e.to_string())?;
                        if let Some(e) = &c.metadata_error {
                            out.problems.errors.push(
                                t!("import.no_metadata", file = name, detail = e).into_owned(),
                            );
                        }
                        if c.duplicates.is_empty() {
                            let paper = s.library.commit_import(c, ImportAction::CreateNew);
                            let paper = paper.await.map_err(|e| e.to_string())?;
                            out.papers.push(paper.id);
                            out.added += 1;
                        } else {
                            out.duplicates.push(c);
                        }
                        Ok::<_, String>(())
                    };
                    if let Err(e) = result.await {
                        out.problems.errors.push(format!("{name}: {e}"));
                    }
                }
                out
            },
            |this, r, cx| {
                this.translate_added(r.papers, cx);
                let (added, known, mut problems) = (r.added, r.known, r.problems);
                let report = move |this: &mut Self, more, cx: &mut Context<Self>| {
                    problems.errors.extend(more);
                    this.report_added(added, known, problems, cx);
                };
                this.attach_pdfs(r.pdfs, report, cx);
                if !r.duplicates.is_empty() {
                    // 書き足すかどうかは、同じファイルを入れ直せばもう一度選べる
                    this.modal = Some(Modal::Duplicates(r.duplicates));
                } else if !r.fillable.is_empty() {
                    this.modal = Some(Modal::KnownReferences(r.fillable));
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 文献ファイルに書かれていたPDFを、論文に追加する。終わったら、失敗したものの説明を `then` に渡す。
    /// 途中の表示で消えないように、取り込みの結果は `then` で知らせる。
    fn attach_pdfs(
        &mut self,
        pdfs: Vec<LinkedPdf>,
        then: impl FnOnce(&mut Self, Vec<String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.clone().filter(|_| !pdfs.is_empty()) else {
            return then(self, vec![], cx);
        };
        let n = pdfs.len();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        cx.spawn(async move |this, cx| {
            while let Some(i) = rx.recv().await {
                let text = tr!("references.pdf_running", i = i, n = n);
                let _ = this.update(cx, |this, cx| this.say(text, cx));
            }
        })
        .detach();
        self.run(
            async move {
                let (mut papers, mut problems) = (vec![], vec![]);
                for (i, p) in pdfs.iter().enumerate() {
                    let _ = tx.send(i + 1);
                    match s.library.attach_pdf(p).await {
                        Ok(()) => papers.push(p.paper_id),
                        Err(e) => problems.push(e.to_string()),
                    }
                }
                (papers, problems)
            },
            |this, (mut papers, problems), cx| {
                then(this, problems, cx);
                papers.dedup();
                this.translate_added(papers, cx);
                this.reload(cx);
            },
            cx,
        );
    }

    fn fill_references(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::KnownReferences(list)) = self.modal.take() else {
            return;
        };
        let Some(s) = self.session.clone() else {
            return;
        };
        let pdfs = list.iter().flat_map(|k| k.pdfs.clone()).collect();
        self.run(
            async move { s.library.fill_references(list).await },
            |this, result, cx| {
                match result {
                    Ok(n) => {
                        let report =
                            move |this: &mut Self,
                                  problems: Vec<String>,
                                  cx: &mut Context<Self>| {
                                let problems = Problems {
                                    errors: problems,
                                    ..Default::default()
                                };
                                let done = tr!("references.done", n = n);
                                this.report(vec![done], problems, cx);
                            };
                        this.attach_pdfs(pdfs, report, cx);
                    }
                    Err(e) => this.fail(e, cx),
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
        if let Some(ImportAction::MergeInto { paper_id }) = action {
            // 残りにも同じ論文があれば、次からは補足資料になる
            let rest = list.iter_mut().flat_map(|c| &mut c.duplicates);
            rest.filter(|d| d.paper_id == paper_id)
                .for_each(|d| d.has_main = true);
        }
        if list.is_empty() {
            self.modal = None;
        }
        if let (Some(action), Some(s)) = (action, self.session.clone()) {
            self.run(
                async move {
                    let target = match action {
                        ImportAction::CreateNew => None,
                        ImportAction::AttachTo { paper_id, .. }
                        | ImportAction::MergeInto { paper_id } => Some(paper_id),
                    };
                    let before = match target {
                        Some(id) => s.library.repository().paper(id).await?.files.len(),
                        None => 0,
                    };
                    let paper = s.library.commit_import(c, action).await?;
                    let added = paper.files.len() > before;
                    Ok::<_, papermagi_core::Error>(added.then_some(paper.id))
                },
                |this, result, cx| {
                    match result {
                        Ok(Some(id)) => this.translate_added(vec![id], cx),
                        // 中身が同じPDFは、二重に保存しない
                        Ok(None) => this.say(tr!("duplicate.same_pdf"), cx),
                        Err(e) => this.fail(e, cx),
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
        self.say(tr!("import.fetching"), cx);
        self.run(
            async move {
                let Some(http) = &s.http else {
                    return (0, 0, vec![t!("import.offline").into_owned()]);
                };
                let (mut added, mut known, mut problems) = (0, 0, vec![]);
                for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    let Some(id) = identifiers::parse(line) else {
                        problems.push(t!("import.not_identifier", text = line).into_owned());
                        continue;
                    };
                    match s.library.add_by_identifier(http, &id).await {
                        Ok(Ok(_)) => added += 1,
                        Ok(Err(_)) => known += 1,
                        Err(e) => problems.push(format!("{line}: {e}")),
                    }
                }
                (added, known, problems)
            },
            |this, (added, known, problems), cx| {
                let problems = Problems {
                    errors: problems,
                    ..Default::default()
                };
                this.report_added(added, known, problems, cx);
                this.reload(cx);
            },
            cx,
        );
    }

    fn report_added(
        &mut self,
        added: usize,
        known: usize,
        problems: Problems,
        cx: &mut Context<Self>,
    ) {
        let mut parts = vec![];
        let failed = !problems.missing.is_empty() || !problems.errors.is_empty();
        if added > 0 || (known == 0 && !failed) {
            parts.push(tr!("import.added", n = added));
        }
        if known > 0 {
            parts.push(tr!("import.known", n = known));
        }
        self.report(parts, problems, cx);
    }

    /// 結果と、できなかったことを知らせる。
    fn report(&mut self, mut parts: Vec<SharedString>, problems: Problems, cx: &mut Context<Self>) {
        let (missing, errors) = (problems.missing.len(), problems.errors.len());
        if missing > 0 {
            parts.push(tr!("references.pdf_missing", n = missing));
        }
        if let Some(p) = problems.errors.first() {
            parts.push(if errors == 1 {
                p.clone().into()
            } else {
                tr!("import.failed", n = errors, detail = p)
            });
        }
        let text = parts.join(" / ");
        if missing + errors == 0 {
            return self.say(text, cx);
        }
        self.fail(text, cx);
        // 1件だけなら、知らせに全部出ている
        if (missing > 0 || errors > 1)
            && let Some(s) = &mut self.status
        {
            s.problems = Some(Rc::new(problems));
        }
    }

    /// 一覧で、その論文を選んで見せる。
    fn show_in_list(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.list_search
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.select_scope(Scope::All, cx);
        if let Some(ix) = self.rows.iter().position(|r| r.id == id) {
            self.selected = vec![id];
            self.anchor = Some(ix);
            self.list_scroll.scroll_to_item(ix, ScrollStrategy::Center);
            self.load_detail(cx);
        }
    }

    // ---- タブ ----

    /// タブを加える。PDFは、選ぶまで読み込まない。
    fn add_tab(
        &mut self,
        session: Arc<Session>,
        p: &Paper,
        file: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        let spread = self.config.spread;
        let workspace = cx.weak_entity();
        let view = cx.new(|cx| {
            let mut v = PdfView::new(session, workspace, p, file, cx);
            v.set_spread(spread, cx);
            v
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&view, |this, view, e: &PdfEvent, cx| match e {
            PdfEvent::Notes(set) => {
                let id = view.read(cx).paper_id;
                if let Some(d) = this.detail.as_mut().filter(|d| d.paper.id == id) {
                    d.notes = set.clone();
                }
                cx.notify();
            }
            PdfEvent::Picked => {
                if this.reader_side != ReaderSide::Notes {
                    this.show_side(ReaderSide::Notes, cx);
                }
            }
            PdfEvent::Failed(text) => this.fail(text, cx),
            PdfEvent::NotWritten { refused, detail } => {
                let id = view.read(cx).paper_id;
                let tab = this.tabs.iter().find(|t| t.paper_id == id);
                let title = tab.map(|t| shorten(&t.title)).unwrap_or_default();
                let text = if *refused {
                    tr!("note.refused", title = title, detail = detail)
                } else {
                    tr!("note.write_failed", title = title, detail = detail)
                };
                this.fail(text, cx);
                if let Some(s) = &mut this.status {
                    s.paper = Some(id);
                }
            }
            PdfEvent::Open { id, has_pdf: true } => this.open_paper(*id, None, cx),
            // PDFがなければ、一覧で書誌情報を見せる
            PdfEvent::Open { id, .. } => {
                let (id, this) = (*id, cx.entity());
                cx.defer(move |cx| {
                    let Some(window) = cx.windows().first().copied() else {
                        return;
                    };
                    let _ = window.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.show_in_list(id, window, cx));
                    });
                });
            }
            PdfEvent::Abstract {
                paper,
                source,
                translated,
                window,
            } => match paper {
                Some(id) => this.toggle_abstract(*id, *translated, *window, cx),
                None => {
                    let citing = view.read(cx).paper_id;
                    this.toggle_cited_abstract(citing, source, *translated, *window, cx)
                }
            },
            PdfEvent::Delete(id) => {
                this.modal = Some(Modal::DeleteNote(view, id.clone()));
                cx.notify();
            }
        })
        .detach();
        self.tabs.push(Tab {
            paper_id: p.id,
            title: p.biblio.title.clone().into(),
            view,
        });
    }

    /// `file` は表示するPDF。`None` なら、開いているときはそのまま、開いていなければ本文。
    fn open_paper(&mut self, id: Uuid, file: Option<PaperFile>, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.paper_id == id) {
            if let Some(f) = file {
                self.tabs[i].view.update(cx, |v, cx| v.show_file(&f, cx));
            }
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
                    this.say(tr!("reader.no_pdf"), cx);
                }
                Ok(p) => {
                    this.add_tab(session, &p, file.map(|f| f.id), cx);
                    this.activate_tab(Some(this.tabs.len() - 1), cx);
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// いくつもの論文を、それぞれのタブで開く。PDFのない論文は開かない。
    fn open_papers(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let (session, wanted) = (s.clone(), ids.clone());
        self.run(
            async move {
                let mut found = vec![];
                for id in ids {
                    found.push(s.library.repository().paper(id).await?);
                }
                Ok::<_, papermagi_core::Error>(found)
            },
            move |this, result, cx| match result {
                Ok(papers) => {
                    if !this.shows(&session) {
                        return;
                    }
                    for p in papers {
                        let open = this.tabs.iter().any(|t| t.paper_id == p.id);
                        if !open && p.active_files().next().is_some() {
                            this.add_tab(session.clone(), &p, None, cx);
                        }
                    }
                    let place = |id: &Uuid| this.tabs.iter().position(|t| t.paper_id == *id);
                    match wanted.iter().find_map(place) {
                        None => this.say(tr!("reader.no_pdf"), cx),
                        first => this.activate_tab(first, cx),
                    }
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// PDFを他のアプリに渡す。
    fn with_pdf_path(
        &mut self,
        file: PaperFile,
        f: impl FnOnce(&Path, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.clone() else {
            return;
        };
        self.run(
            async move { s.pdf_path(&file).await },
            |this, result, cx| match result {
                Ok(path) => f(&path, cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// 論文のPDFを1つ、OSのゴミ箱に入れる。
    fn trash_file(&mut self, paper: Uuid, file: Uuid, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let view = self.tabs.iter().find(|t| t.paper_id == paper);
        // 捨てるPDFにも、書きかけの注釈を残しておく
        let write = view.and_then(|t| t.view.update(cx, |v, _| v.pending_write()));
        self.run(
            async move {
                if let Some(write) = write {
                    write.await;
                }
                s.library.trash_file(paper, file).await
            },
            move |this, result, cx| {
                if let Err(e) = result {
                    this.fail(e, cx);
                } else if let Some(i) = this.tabs.iter().position(|t| t.paper_id == paper) {
                    let view = this.tabs[i].view.clone();
                    view.update(cx, |v, cx| v.forget_file(file, cx));
                    if view.read(cx).files.is_empty() {
                        this.close_tab(i, cx);
                    }
                }
                this.reload(cx);
            },
            cx,
        );
    }

    /// 知らせが、読んでいる論文か、全体についてのものか。
    fn concerns_view(&self, s: &Status) -> bool {
        let reading = self.active.and_then(|i| self.tabs.get(i));
        s.paper.is_none() || s.paper == reading.map(|t| t.paper_id)
    }

    fn activate_tab(&mut self, tab: Option<usize>, cx: &mut Context<Self>) {
        self.active = tab;
        if self.status.as_ref().is_some_and(|s| !self.concerns_view(s)) {
            self.status = None;
        }
        if let Some(i) = tab {
            self.tabs[i].view.update(cx, |v, cx| v.wake(cx));
            self.redo_drafts(self.tabs[i].paper_id, cx);
        }
        self.remember_view(cx);
        self.mark_menu = None;
        self.apply_pdf_search(cx);
        self.load_detail(cx);
        cx.notify();
    }

    fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = self.tabs.remove(i);
        self.jobs.closed(tab.paper_id);
        tab.view.update(cx, |v, cx| v.close(cx));
        let next = match self.active {
            Some(a) if a > i => Some(a - 1),
            Some(a) if a == i => i.checked_sub(1),
            a => a,
        };
        // 論文を閉じたときは、開いた日などが変わっている
        if next.is_none() {
            self.refresh(cx);
            self.refresh_counts(cx);
        }
        self.activate_tab(next, cx);
    }

    fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        for t in self.tabs.drain(..) {
            t.view.update(cx, |v, cx| v.close(cx));
        }
        self.chats.clear();
        self.active = None;
    }

    fn toggle_spread(&mut self, cx: &mut Context<Self>) {
        self.config.spread ^= true;
        self.config.save();
        for t in &self.tabs {
            t.view
                .update(cx, |v, cx| v.set_spread(self.config.spread, cx));
        }
        cx.notify();
    }

    /// PDFを開いていればPDF内検索、そうでなければ一覧の検索。
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = if self.active.is_some() {
            &self.pdf_search
        } else {
            &self.list_search
        };
        input.update(cx, |i, cx| i.focus(window, cx));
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

    /// 右クリックした論文を選び、メニューを開く。選んである論文なら、選択を変えない。
    fn open_paper_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let id = self.rows[ix].id;
        if !self.selected.contains(&id) {
            self.selected = vec![id];
            self.anchor = Some(ix);
            self.load_detail(cx);
        }
        self.paper_menu = Some(at);
        cx.notify();
    }

    fn click_row(&mut self, ix: usize, e: &ClickEvent, cx: &mut Context<Self>) {
        let id = self.rows[ix].id;
        let m = e.modifiers();
        if e.click_count() == 2 {
            self.open_paper(id, None, cx);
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

    // ---- 描画 ----

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let open = theme.background;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::TAB_HEIGHT))
            .px(px(6.))
            .gap(px(2.))
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                ui::switch("list-tab", tr!("list.title"), self.active.is_none(), cx)
                    .flex_none()
                    .when(self.active.is_none(), |d| d.bg(open))
                    .on_click(cx.listener(|this, _, _, cx| this.activate_tab(None, cx))),
            )
            .children(self.tabs.iter().enumerate().map(|(i, t)| {
                let title = t.title.clone();
                div()
                    .id(("tab-area", i))
                    .flex()
                    .items_center()
                    .min_w(px(60.))
                    .max_w(px(236.))
                    .pr_1()
                    .rounded(theme.radius)
                    .when(self.active == Some(i), |d| d.bg(open))
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                    })
                    .child(
                        ui::switch(("tab", i), t.title.clone(), self.active == Some(i), cx)
                            .flex_1()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.activate_tab(Some(i), cx)),
                            ),
                    )
                    .child(
                        icon_button(("close", i), "x", None, tr!("reader.close"), cx)
                            .size(px(20.))
                            .min_w(px(20.))
                            .on_click(cx.listener(move |this, _, _, cx| this.close_tab(i, cx))),
                    )
            }))
    }

    fn render_status(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let message = self
            .render_login_status(cx)
            .or_else(|| self.render_message(cx))
            .or_else(|| self.render_importing(cx))
            .or_else(|| self.render_loading(cx))?;
        // 右下では気づきにくいので、中央に出す
        Some(
            div()
                .absolute()
                .bottom_4()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(message),
        )
    }

    fn render_message(&self, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.as_ref().filter(|s| self.concerns_view(s));
        let (text, error, problems) = match status {
            Some(s) => (s.text.clone(), s.error, s.problems.clone()),
            None if self.busy > 0 && self.session.is_none() && !self.opening => {
                (tr!("common.working"), false, None)
            }
            None => return None,
        };
        let danger = cx.theme().danger;
        let message = ui::popup(cx)
            .max_w(px(720.))
            .pl_3()
            .flex()
            .items_center()
            .gap_2()
            .when(error, |d| {
                d.border_color(danger)
                    .text_color(danger)
                    .child(ui::icon("circle-alert", danger))
            })
            .child(div().min_w_0().child(text))
            .children(problems.map(|p| {
                button("problems", tr!("import.problems"), Kind::Outline).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::Problems(p.clone()));
                        cx.notify();
                    },
                ))
            }))
            .child(
                icon_button("close-status", "x", None, tr!("reader.close"), cx).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.status = None;
                        cx.notify();
                    }),
                ),
            );
        Some(message)
    }

    fn render_loading(&self, cx: &App) -> Option<Div> {
        let text = match self.loading.flatten() {
            Some(l) if l.all > 0 => tr!("folder.reading", done = l.done, all = l.all),
            Some(_) => tr!("folder.opening"),
            None if self.opening && self.session.is_some() => tr!("folder.opening"),
            None => return None,
        };
        Some(ui::popup(cx).px_3().child(text))
    }

    fn render_opening(&self, cx: &App) -> Div {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(tr!("folder.opening"))
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let last = self.other_drive();
        let choose = if last.is_some() {
            Kind::Quiet
        } else {
            Kind::Primary
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("PaperMagi"),
            )
            .child(div().max_w(px(560.)).child(tr!("folder.welcome")))
            .children(last.map(|library| {
                let label = tr!("drive.open", name = library.folder.name);
                button("last-drive", label, Kind::Primary).on_click(
                    cx.listener(move |this, _, _, cx| this.open_drive(library.clone(), true, cx)),
                )
            }))
            .child(
                button("choose", tr!("folder.choose"), choose)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
            )
            .child(self.connect_button(Kind::Quiet, cx))
            .child(
                button("settings", tr!("settings.title"), Kind::Quiet).on_click(cx.listener(
                    |this, _, window, cx| this.open_settings(SettingsTab::General, window, cx),
                )),
            )
            .child(self.render_languages(cx))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.detail_width = self.fit_detail(window);
        self.narrow = f32::from(window.viewport_size().width) - self.side_widths() < list::NARROW;
        if !cx.has_active_drag() {
            self.dragged_label = None;
            if self.column_drag.take().is_some() {
                self.config.save();
            }
            if std::mem::take(&mut self.detail_drag) {
                self.config.save();
            }
        }
        let body = if self.session.is_none() && self.opening {
            self.render_opening(cx).into_any_element()
        } else if self.session.is_none() {
            self.render_welcome(cx).into_any_element()
        } else {
            let main = match self.active_view() {
                Some(v) => self.render_reader(&v, cx).into_any_element(),
                None => self.render_list(cx).into_any_element(),
            };
            h_resizable("panes")
                .child(
                    resizable_panel()
                        .size(px(self.config.sidebar_width.unwrap_or(ui::SIDEBAR_WIDTH)))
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
                            .child(div().flex_1().min_h_0().child(main)),
                    ),
                )
                .on_resize(self.remember_sidebar(cx))
                .into_any_element()
        };
        let theme = cx.theme();
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(px(13.))
            .line_height(relative(1.55))
            .font_family(theme.font_family.clone())
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &RenameLabel, window, cx| {
                if let (None, None, Scope::Label(id)) = (this.active, &this.modal, this.scope) {
                    this.rename_label(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyReferences, _, cx| this.copy_references(cx)))
            // 入力欄やPDFにもEscの操作があるので、先に受け取る
            .capture_action(cx.listener(|this, _: &CloseDialog, w, cx| this.escape(w, cx)))
            .capture_action(cx.listener(|this, _: &Escape, w, cx| this.escape(w, cx)))
            .capture_action(cx.listener(|this, _: &ClearSelection, w, cx| this.escape(w, cx)))
            .on_action(cx.listener(|this, _: &DeleteLabel, _, cx| {
                // 一覧でラベルを開いているときだけ。論文を読んでいる間は何もしない
                if let (None, None, Scope::Label(id)) = (this.active, &this.modal, this.scope) {
                    this.modal = Some(Modal::DeleteLabel(id));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                if let Some(i) = this.active {
                    this.close_tab(i, cx);
                }
            }))
            .child(body)
            .children(self.render_mark_menu(cx))
            .children(self.render_import_menu(cx))
            .children(self.render_library_menu(cx))
            .children(self.render_file_menu(cx))
            .children(self.render_label_menu(cx))
            .children(self.render_label_sort_menu(cx))
            .children(self.render_paper_menu(cx))
            .children(
                self.modal
                    .as_ref()
                    .map(|m| self.render_modal(m, cx).into_any_element()),
            )
            .children(self.render_palette(cx))
            .children(self.render_status(cx))
    }
}
