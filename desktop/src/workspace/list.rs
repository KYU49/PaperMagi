//! 論文リスト。左に表、右に選んだ論文の情報を出す。

use super::*;
use crate::config::Columns;
use gpui_component::{Sizable, input::Input, scroll::ScrollableElement};
use std::ops::Range;

/// 印の列に並べる数。これより多く付いているときは、先頭から出す。
const MARKS_IN_ROW: usize = 4;

/// 題名の幅の下限。
const MIN_TITLE: f32 = 240.;
/// 一覧の幅がこれより狭いときは、題名と著者を優先して、日付の列を出さない。
pub(super) const NARROW: f32 = 700.;
/// まとめて開ける論文の数。間違えて全ての論文を選んだまま開かないようにする。
const MAX_OPEN: usize = 50;
/// ほかの列の幅の下限。
const MIN_COLUMN: f32 = 40.;

/// 幅を変えるためにドラッグしている、列の境目。
#[derive(Clone)]
struct ColumnEdge;

impl Render for ColumnEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// 列の幅を変えている間の、始めたときの状態。
pub(super) struct ColumnDrag {
    /// 境目の右の列。
    right: usize,
    x: Pixels,
    before: Columns,
}

/// 並んだ著者名を、最後の著者とその前に分ける。
fn split_authors(authors: &str) -> (Option<&str>, &str) {
    match authors.rsplit_once(", ") {
        Some((others, last)) => (Some(others), last),
        None => (None, authors),
    }
}

impl Workspace {
    /// 一覧の左右の欄の幅。
    pub(super) fn side_widths(&self) -> f32 {
        let detail = self.config.detail_width.unwrap_or(ui::DETAIL_WIDTH);
        self.config.sidebar_width.unwrap_or(ui::SIDEBAR_WIDTH)
            + self.detail.as_ref().map_or(0., |_| detail)
    }

    /// 見出しと行で、列の幅をそろえる。
    fn cell(&self, column: usize) -> Div {
        let d = div().px(px(8.)).overflow_hidden();
        match column {
            0 => d.w(px(50.)).flex_none(),
            1 => d.flex_1().min_w(px(MIN_TITLE)),
            // ウィンドウが狭いときは縮める
            _ => d
                .w(px(self.config.columns.0[column - 2]))
                .flex_shrink(1.)
                .min_w(px(MIN_COLUMN)),
        }
    }

    /// 列の境目を動かす。題名との境目では著者の列だけを、ほかでは左右の列の幅を変える。
    fn resize_column(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(d) = &self.column_drag else {
            return;
        };
        let (i, before) = (d.right, d.before.0);
        let mut by = f32::from(x - d.x).min(before[i] - MIN_COLUMN);
        if i > 0 {
            by = by.max(MIN_COLUMN - before[i - 1]);
            self.config.columns.0[i - 1] = before[i - 1] + by;
        }
        self.config.columns.0[i] = (before[i] - by).min(600.);
        cx.notify();
    }

    pub(super) fn scope_name(&self) -> SharedString {
        match self.scope {
            Scope::All => tr!("scope.all"),
            Scope::ReadLater => tr!("scope.read_later"),
            Scope::RecentlyAdded => tr!("scope.recently_added"),
            Scope::RecentlyRead => tr!("scope.recently_read"),
            Scope::Unsorted => tr!("scope.unsorted"),
            Scope::MetadataOnly => tr!("scope.metadata_only"),
            Scope::Retracted => tr!("scope.retracted"),
            Scope::Duplicates => tr!("scope.duplicates"),
            Scope::Trash => tr!("scope.trash"),
            Scope::Label(id) => self.labels.path(id).unwrap_or_default().into(),
            Scope::Mark(id) => self
                .marks
                .active()
                .into_iter()
                .find(|m| m.id == id)
                .map(locale::mark_name)
                .unwrap_or_default(),
        }
    }

    fn header_cell(
        &self,
        column: usize,
        name: SharedString,
        key: SortKey,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sorted = self.sort.0 == key;
        // 日付と年は新しい順、文字は昇順から始める
        let first = !matches!(key, SortKey::LastReadAt | SortKey::Year);
        let this = cx.entity();
        let edge = (column > 1).then(|| {
            div()
                .id("edge")
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(9.))
                .cursor_col_resize()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(1.))
                        .h(px(16.))
                        .bg(cx.theme().muted_foreground.opacity(0.4)),
                )
                .on_drag(ColumnEdge, move |d, _, window, cx| {
                    let x = window.mouse_position().x;
                    this.update(cx, |this, _| {
                        this.column_drag = Some(ColumnDrag {
                            right: column - 2,
                            x,
                            before: this.config.columns,
                        })
                    });
                    cx.new(|_| d.clone())
                })
                // 並べ替えないようにする
                .on_click(|_, _, cx| cx.stop_propagation())
        });
        self.cell(column)
            .id(column)
            .relative()
            .h_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1()
            .child(div().truncate().child(name))
            .children(edge)
            .when(sorted, |d| {
                let up = if self.sort.1 {
                    "chevron-up"
                } else {
                    "chevron-down"
                };
                d.text_color(cx.theme().foreground)
                    .child(ui::icon(up, cx.theme().foreground).size(px(12.)))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                // 順、逆順、初期状態（追加した順）の3つを切り替える
                this.sort = if this.sort.0 != key {
                    (key, first)
                } else if this.sort.1 == first {
                    (key, !first)
                } else {
                    DEFAULT_SORT
                };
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
        let target = if selected {
            self.selected.clone()
        } else {
            vec![id]
        };
        let dragged = DraggedPapers(target.clone());
        let (active, hover) = (theme.list_active, theme.list_hover);
        let original = if r.title.is_empty() {
            tr!("list.no_title")
        } else {
            SharedString::from(r.title)
        };
        let translated = r.title_ja.filter(|_| self.config.titles_translated);
        let full = match &translated {
            Some(t) => format!("{t}\n{original}").into(),
            None => original.clone(),
        };
        let title = translated.map_or(original, SharedString::from);
        // 印の列に、2つずつ並べる
        let marks = MARKS_IN_ROW - usize::from(r.is_read_later);
        let mut symbols = self.mark_icons(&r.mark_ids, marks, cx);
        if r.is_read_later {
            symbols.push(ui::icon("bookmark", theme.foreground).size(px(14.)));
        }
        if symbols.is_empty() {
            symbols.push(ui::mark_icon(None, cx));
        }
        let (others, last) = split_authors(&r.authors);
        let line = theme.border;
        let two_lines = || {
            div()
                .line_height(relative(1.4))
                .line_clamp(2)
                .text_ellipsis()
        };
        div()
            .id(ix)
            .flex()
            .items_center()
            .h(px(ui::ROW_HEIGHT))
            .w_full()
            .pl(px(6.))
            .pr(px(14.))
            .border_b_1()
            .border_color(line)
            .text_color(theme.muted_foreground)
            .map(|d| {
                if selected {
                    d.bg(active)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, e, _, cx| this.click_row(ix, e, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.open_paper_menu(ix, e.position, cx)
                }),
            )
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .child(
                self.cell(0).px(px(2.)).child(
                    div().flex().child(
                        ui::symbol_button("marks", self.mark_hint(), cx)
                            .flex_wrap()
                            .h_auto()
                            .min_h(px(26.))
                            .max_w(px(42.))
                            .p(px(5.))
                            .children(symbols)
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_mark_menu(target.clone(), e.position(), cx);
                            })),
                    ),
                ),
            )
            .child(
                self.cell(1)
                    .text_color(theme.foreground)
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(r.is_retracted, |d| {
                        d.child(ui::tag(tr!("retraction.tag"), cx))
                    })
                    .child(
                        two_lines()
                            .id("title")
                            .min_w_0()
                            .child(title)
                            // 開いているメニューに重ねない
                            .when(self.paper_menu.is_none() && self.mark_menu.is_none(), |d| {
                                d.tooltip(ui::long_tooltip(full))
                            }),
                    ),
            )
            .child(
                self.cell(2)
                    .children(others.map(|a| div().truncate().child(a.to_owned())))
                    .child(div().truncate().child(last.to_owned())),
            )
            .child(
                self.cell(3)
                    .child(r.year.map(|y| y.to_string()).unwrap_or_default()),
            )
            .child(
                self.cell(4)
                    .child(two_lines().child(r.container_title.unwrap_or_default())),
            )
            .when(!self.narrow, |d| {
                let added = locale::parse(&r.added_at).map(locale::short_date);
                let read = r.last_read_at.as_deref().and_then(locale::parse);
                let read = read.map(locale::short_time);
                d.child(self.cell(5).child(added.unwrap_or_default()))
                    .child(self.cell(6).child(read.unwrap_or_default()))
            })
            .into_any_element()
    }

    fn render_list_toolbar(&self, searching: bool, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let n = self.selected.len();
        let everywhere = searching && self.search_all;
        let scope = if everywhere {
            tr!("scope.all")
        } else {
            self.scope_name()
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(ui::TOOLBAR_HEIGHT))
            .px_3()
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w(px(300.)).child(ime::field(
                &self.list_search,
                Input::new(&self.list_search).small().cleanable(true),
            )))
            .child(
                div()
                    .ml_2()
                    .flex()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .text_color(muted)
                    .child(div().truncate().child(scope))
                    .child(
                        div()
                            .flex_none()
                            .child(tr!("list.count", n = self.rows.len())),
                    ),
            )
            .when(searching && self.scope != Scope::All, |d| {
                let label = if everywhere {
                    tr!("list.search_scope")
                } else {
                    tr!("list.search_all")
                };
                d.child(
                    button("search-all", label, Kind::Quiet).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.search_all = !this.search_all;
                            this.refresh(cx);
                        },
                    )),
                )
            })
            .child(div().flex_1());
        if self.scope != Scope::Trash {
            let on = self.config.titles_translated;
            let label = if on {
                tr!("translate.titles_original")
            } else {
                tr!("translate.titles")
            };
            bar = bar.child(
                ui::toggle_button("titles", "languages", on, label, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_titles(window, cx))),
            );
        }
        if n > 1 && self.scope != Scope::Trash
            || self.scope == Scope::Duplicates && !self.rows.is_empty()
        {
            bar = bar.child(button("merge", tr!("merge.merge"), Kind::Quiet).on_click(
                cx.listener(|this, _, _, cx| {
                    let ids = this.chosen();
                    this.open_merge(ids, cx);
                }),
            ));
        }
        if n > 0 && self.scope == Scope::Trash {
            bar = bar
                .child(
                    button("restore", tr!("list.restore"), Kind::Quiet)
                        .on_click(cx.listener(|this, _, _, cx| this.restore_selected(cx))),
                )
                .child(
                    button("purge", tr!("list.purge"), Kind::Danger).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.modal = Some(Modal::ConfirmPurge(this.selected.clone()));
                            cx.notify();
                        },
                    )),
                );
        } else if n > 0 && self.scope == Scope::MetadataOnly {
            bar = bar.child(button("find-pdfs", tr!("pdf.find"), Kind::Quiet).on_click(
                cx.listener(|this, _, _, cx| {
                    let ids = this.chosen();
                    this.find_pdfs(ids, cx);
                }),
            ));
        }
        let arrow = ui::icon("chevron-down", muted).size(px(14.));
        bar.child(
            icon_button("import", "file-plus", None, tr!("import.files"), cx)
                .ml_1()
                .on_click(cx.listener(|this, _, _, cx| this.choose_files(cx))),
        )
        .child(
            ui::symbol_button("import-menu", "", cx)
                .min_w(px(18.))
                .child(arrow)
                .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                    this.import_menu = Some(e.position());
                    cx.notify();
                })),
        )
    }

    fn restore_selected(&mut self, cx: &mut Context<Self>) {
        let ids = std::mem::take(&mut self.selected);
        let restore = |s: Arc<Session>, id| async move { s.library.restore(id).await.map(drop) };
        self.change_papers(ids, restore, cx);
    }

    /// 論文を右クリックしたときのメニュー。
    pub(super) fn render_paper_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.paper_menu?;
        let ids = self.chosen();
        let n = ids.len();
        let item = |id: &'static str, text: SharedString, cx: &mut Context<Self>| {
            // どの項目でも、押したら閉じる
            ui::menu_item(id, text, cx).on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.paper_menu = None;
                    cx.notify();
                }),
            )
        };
        let mut menu = ui::popup(cx).min_w(px(180.));
        if self.scope == Scope::Trash {
            menu = menu
                .child(
                    item("restore", tr!("list.restore"), cx)
                        .on_click(cx.listener(|this, _, _, cx| this.restore_selected(cx))),
                )
                .child(item("purge", tr!("list.purge"), cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::ConfirmPurge(ids.clone()));
                        cx.notify();
                    },
                )));
        } else {
            let readable = |r: &&PaperRow| r.has_pdf && ids.contains(&r.id);
            let pdfs: Vec<_> = self.rows.iter().filter(readable).map(|r| r.id).collect();
            if (1..=MAX_OPEN).contains(&pdfs.len()) {
                let text = match pdfs.len() {
                    1 => tr!("paper.open"),
                    n => tr!("list.open", n = n),
                };
                let open = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_papers(pdfs.clone(), cx)
                });
                menu = menu.child(item("open", text, cx).on_click(open));
            }
            let (cited, marked, trashed) = (ids.clone(), ids.clone(), ids.clone());
            menu = menu
                .child(item("marks", tr!("mark.change"), cx).on_click(
                    cx.listener(move |this, _, _, cx| this.open_mark_menu(marked.clone(), at, cx)),
                ))
                .child(
                    item("cite", tr!("cite.title"), cx).on_click(
                        cx.listener(move |this, _, _, cx| this.open_cite(cited.clone(), cx)),
                    ),
                )
                .child(ui::divider(cx));
            if let Scope::Label(label) = self.scope
                && let Some(l) = self.labels.get(label)
            {
                let name = SharedString::from(l.name.clone());
                let text = tr!("label.leave", name = name);
                menu = menu.child(item("leave-label", text, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::RemoveLabel {
                            papers: ids.clone(),
                            label,
                            below: true,
                            name: name.clone(),
                        });
                        cx.notify();
                    },
                )));
            }
            let text = match n {
                1 => tr!("paper.trash_file"),
                n => tr!("list.to_trash", n = n),
            };
            menu = menu.child(item("trash", text, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.selected.clear();
                    let trash =
                        |s: Arc<Session>, id| async move { s.library.trash(id).await.map(drop) };
                    this.change_papers(trashed.clone(), trash, cx);
                },
            )));
        }
        let menu = menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.paper_menu = None;
            cx.notify();
        }));
        Some(ui::menu_at(at, menu))
    }

    /// 追加のボタンの右の、下向きの矢印で開くメニュー。
    pub(super) fn ask_identifiers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(Modal::AddIdentifiers);
        self.identifiers_input
            .update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    pub(super) fn render_import_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.import_menu?;
        let menu = ui::popup(cx)
            .child(
                ui::menu_item("add-id", tr!("import.identifier"), cx).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.import_menu = None;
                        this.ask_identifiers(window, cx);
                    },
                )),
            )
            .child(
                ui::menu_item("mendeley", tr!("mendeley.title"), cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.import_menu = None;
                        this.open_mendeley(None, cx);
                    },
                )),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.import_menu = None;
                cx.notify();
            }));
        Some(ui::menu_at(at, menu))
    }

    pub(super) fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let searching = !self.list_search.read(cx).value().trim().is_empty();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.))
            .pl(px(6.))
            .pr(px(14.))
            .bg(cx.theme().table_head)
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(muted)
            .child(self.cell(0))
            .child(self.header_cell(1, tr!("column.title"), SortKey::Title, cx))
            .child(self.header_cell(2, tr!("column.authors"), SortKey::Authors, cx))
            .child(self.header_cell(3, tr!("column.year"), SortKey::Year, cx))
            .child(self.header_cell(4, tr!("column.journal"), SortKey::ContainerTitle, cx))
            .when(!self.narrow, |d| {
                d.child(self.header_cell(5, tr!("column.added"), SortKey::AddedAt, cx))
                    .child(self.header_cell(6, tr!("column.opened"), SortKey::LastReadAt, cx))
            });
        let body = if self.rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(if self.loading.is_some() {
                    tr!("folder.opening")
                } else if searching {
                    tr!("list.not_found")
                } else {
                    tr!("list.empty")
                })
                .into_any_element()
        } else {
            let rows = uniform_list("papers", self.rows.len(), cx.processor(Self::render_rows))
                .track_scroll(&self.list_scroll)
                .size_full();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(rows)
                .vertical_scrollbar(&self.list_scroll)
                .into_any_element()
        };
        let drop = cx.theme().drop_target;
        let table = div()
            .size_full()
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import(paths.paths().to_vec(), cx)
            }))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ColumnEdge>, _, cx| {
                this.resize_column(e.event.position.x, cx)
            }))
            .child(self.render_list_toolbar(searching, cx))
            .child(header)
            .child(body);
        // 右の欄が隠れている間に決まった幅を引き継がない
        h_resizable(if self.detail.is_some() {
            "list-panes"
        } else {
            "list-alone"
        })
        .child(resizable_panel().child(table))
        .child(
            resizable_panel()
                .visible(self.detail.is_some())
                .size(px(self.config.detail_width.unwrap_or(ui::DETAIL_WIDTH)))
                .size_range(px(240.)..px(560.))
                .child(self.render_detail(cx)),
        )
        .on_resize(self.remember_width(1, |c| &mut c.detail_width, cx))
    }
}
