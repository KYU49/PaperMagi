//! 論文リスト。左に表、右に選んだ論文の情報を出す。

use super::*;
use gpui_component::{Sizable, input::Input};
use std::ops::Range;

/// 印の列に並べる数。これより多く付いているときは、先頭から出す。
const MARKS_IN_ROW: usize = 4;

/// 見出しと行で、列の幅をそろえる。
fn cell(column: usize) -> Div {
    let d = div().px(px(10.)).truncate();
    match column {
        0 => d.w(px(92.)).flex_none(),
        1 => d.flex_1().min_w_0(),
        2 => d.w(relative(0.19)).flex_none(),
        3 => d.w(px(56.)).flex_none(),
        4 => d.w(relative(0.17)).flex_none(),
        _ => d.w(px(92.)).flex_none(),
    }
}

impl Workspace {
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
        cell(column)
            .id(column)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1()
            .child(div().truncate().child(name))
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
        let title = if r.title.is_empty() {
            tr!("list.no_title")
        } else {
            r.title.into()
        };
        let mut symbols = self.mark_icons(&r.mark_ids, MARKS_IN_ROW);
        if r.is_read_later {
            symbols.push(ui::icon("bookmark", theme.foreground).size(px(14.)));
        }
        if symbols.is_empty() {
            symbols.push(ui::mark_icon(None));
        }
        div()
            .id(ix)
            .flex()
            .items_center()
            .h(px(ui::ROW_HEIGHT))
            .w_full()
            .px(px(6.))
            .text_color(theme.muted_foreground)
            .map(|d| {
                if selected {
                    d.bg(active)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, e, _, cx| this.click_row(ix, e, cx)))
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .child(
                cell(0).px(px(4.)).child(
                    div().flex().child(
                        ui::symbol_button("marks", self.mark_hint(), cx)
                            .px(px(6.))
                            .children(symbols)
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_mark_menu(target.clone(), e.position(), cx);
                            })),
                    ),
                ),
            )
            .child(
                cell(1)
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
                    .child(div().min_w_0().truncate().child(title)),
            )
            .child(cell(2).child(r.authors))
            .child(cell(3).child(r.year.map(|y| y.to_string()).unwrap_or_default()))
            .child(cell(4).child(r.container_title.unwrap_or_default()))
            .child(cell(5).child(locale::short_date_from(&r.added_at)))
            .child(
                cell(6).child(
                    r.last_read_at
                        .as_deref()
                        .map(locale::short_date_from)
                        .unwrap_or_default(),
                ),
            )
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
            .h(px(54.))
            .px_4()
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
                    button("restore", tr!("list.restore"), Kind::Quiet).on_click(cx.listener(
                        |this, _, _, cx| {
                            let ids = std::mem::take(&mut this.selected);
                            this.change_papers(
                                ids,
                                |s, id| async move { s.library.restore(id).await.map(drop) },
                                cx,
                            );
                        },
                    )),
                )
                .child(
                    button("purge", tr!("list.purge"), Kind::Danger).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.modal = Some(Modal::ConfirmPurge(this.selected.clone()));
                            cx.notify();
                        },
                    )),
                );
        } else if n > 0 {
            if self.scope == Scope::MetadataOnly {
                bar = bar.child(button("find-pdfs", tr!("pdf.find"), Kind::Quiet).on_click(
                    cx.listener(|this, _, _, cx| {
                        let ids = this.chosen();
                        this.find_pdfs(ids, cx);
                    }),
                ));
            }
            bar = bar.child(
                button("cite-list", tr!("cite.title"), Kind::Quiet).on_click(cx.listener(
                    |this, _, _, cx| {
                        let ids = this.chosen();
                        this.open_cite(ids, cx);
                    },
                )),
            );
            bar = bar.child(
                button("trash", tr!("list.to_trash", n = n), Kind::Quiet).on_click(cx.listener(
                    |this, _, _, cx| {
                        let ids = std::mem::take(&mut this.selected);
                        this.change_papers(
                            ids,
                            |s, id| async move { s.library.trash(id).await.map(drop) },
                            cx,
                        );
                    },
                )),
            );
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
            .h(px(32.))
            .px(px(6.))
            .text_xs()
            .text_color(muted)
            .child(cell(0))
            .child(self.header_cell(1, tr!("column.title"), SortKey::Title, cx))
            .child(self.header_cell(2, tr!("column.authors"), SortKey::Authors, cx))
            .child(self.header_cell(3, tr!("column.year"), SortKey::Year, cx))
            .child(self.header_cell(4, tr!("column.journal"), SortKey::ContainerTitle, cx))
            .child(self.header_cell(5, tr!("column.added"), SortKey::AddedAt, cx))
            .child(self.header_cell(6, tr!("column.opened"), SortKey::LastReadAt, cx));
        let body = if self.rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(if searching {
                    tr!("list.not_found")
                } else {
                    tr!("list.empty")
                })
                .into_any_element()
        } else {
            uniform_list("papers", self.rows.len(), cx.processor(Self::render_rows))
                .track_scroll(&self.list_scroll)
                .flex_1()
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
            .child(self.render_list_toolbar(searching, cx))
            .child(header)
            .child(body);
        h_resizable("list-panes")
            .child(resizable_panel().child(table))
            .child(
                resizable_panel()
                    .visible(self.detail.is_some())
                    .size(px(ui::DETAIL_WIDTH))
                    .size_range(px(240.)..px(560.))
                    .child(self.render_detail(cx)),
            )
    }
}
