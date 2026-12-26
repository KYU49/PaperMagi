//! 左の欄。分類、マーク、ラベルで一覧を絞り込む。

use super::*;
use gpui_component::{
    Sizable,
    input::{Escape, Input},
};

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    /// 指定したラベルの下に作る。
    New(Option<Uuid>),
    Rename(Uuid),
}

/// ラベルの行にマウスを乗せているかを、行の中の部品に伝える名前。
const LABEL_ROW: &str = "label-row";

/// ラベルの名前を入力している欄。
pub(super) struct LabelInput {
    target: Naming,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl Workspace {
    /// ラベルの行の右端に置く、その下にラベルを追加するボタン。
    fn add_label_button(&self, parent: Option<Uuid>, cx: &mut Context<Self>) -> Stateful<Div> {
        icon_button("add-label", "plus", None, tr!("label.add"), cx)
            .size(px(20.))
            .min_w(px(20.))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_label(Naming::New(parent), window, cx);
            }))
    }

    pub(super) fn rename_label(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.start_label(Naming::Rename(id), window, cx);
    }

    fn start_label(&mut self, target: Naming, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_label(cx);
        self.config.labels_closed = false;
        let mut name = String::new();
        match target {
            Naming::New(Some(id)) => {
                self.config.collapsed.remove(&id);
            }
            Naming::New(None) => {}
            Naming::Rename(id) => {
                let Some(l) = self.labels.get(id) else {
                    return;
                };
                name.clone_from(&l.name);
            }
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("label.new_placeholder"))
                .default_value(name)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => {
                    this.finish_label(cx);
                    window.focus(&this.focus, cx);
                }
                InputEvent::Blur => this.finish_label(cx),
                _ => {}
            },
        );
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        self.label_naming = Some(LabelInput {
            target,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// 入力された名前でラベルを作るか、名前を変える。空なら何もしない。
    fn finish_label(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = self.label_naming.take() else {
            return;
        };
        cx.notify();
        let name = naming.input.read(cx).value().trim().to_owned();
        let Some(s) = self.session.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        let target = naming.target;
        self.change_labels(
            async move {
                match target {
                    Naming::New(parent) => s.library.create_label(parent, &name).await.map(drop),
                    Naming::Rename(id) => s.library.rename_label(id, &name).await,
                }
            },
            cx,
        );
    }

    /// ラベルを変更して、表示を更新する。
    fn change_labels(
        &mut self,
        f: impl Future<Output = papermagi_core::Result<()>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run(
            f,
            |this, result, cx| match result {
                Ok(()) => this.reload(cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    fn move_label(
        &mut self,
        id: Uuid,
        parent: Option<Uuid>,
        before: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.session.clone() {
            if let Some(p) = parent {
                self.config.collapsed.remove(&p);
            }
            self.change_labels(
                async move { s.library.move_label(id, parent, before).await },
                cx,
            );
        }
    }

    /// 名前を入力している途中なら、その入力欄。
    fn label_input_row(
        &self,
        target: Naming,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let naming = self.label_naming.as_ref().filter(|n| n.target == target)?;
        Some(
            div()
                .id("label-input")
                .flex_none()
                .pl(px(14. * depth as f32 + 20.))
                .py(px(2.))
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.label_naming = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(ime::field(&naming.input, Input::new(&naming.input).small())),
        )
    }

    pub(super) fn delete_label(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let parent = self.labels.get(id).and_then(|l| l.parent_id);
        self.run(
            async move { s.library.delete_label(id).await },
            move |this, result, cx| match result {
                Ok(()) => {
                    // 開いているラベルがなくなるので、1つ上に移る
                    if this.scope == Scope::Label(id) {
                        this.select_scope(parent.map_or(Scope::All, Scope::Label), cx);
                    }
                    this.reload(cx);
                }
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// 行の先頭に置く、下にあるものを畳む矢印。
    fn toggle(
        &self,
        open: bool,
        f: impl Fn(&mut Config) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::symbol_button("toggle", tr!("label.toggle"), cx)
            .size(px(20.))
            .min_w(px(20.))
            .child(ui::arrow(open, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                f(&mut this.config);
                this.config.save();
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    fn scope_item(
        &self,
        name: SharedString,
        count: usize,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.is_browsing(scope);
        let toggle = (scope == Scope::All).then(|| {
            let open = !self.config.scopes_closed;
            self.toggle(open, |c| c.scopes_closed ^= true, cx)
        });
        ui::nav_row(name.clone(), 0, toggle, name, Some(count), selected, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.select_scope(scope, cx)))
    }

    /// 一覧でその分類を見ているか。論文を開いている間は、どれも選んでいない見た目にする。
    fn is_browsing(&self, scope: Scope) -> bool {
        self.active.is_none() && self.scope == scope
    }

    fn mark_items(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let mut out = vec![];
        for m in self.marks.active() {
            let id = m.id;
            let drop = cx.theme().drop_target;
            out.push(
                ui::nav_row(
                    SharedString::from(id.to_string()),
                    0,
                    Some(ui::mark_icon(Some((&m.shape, &m.color)), cx).into_any_element()),
                    locale::mark_name(m),
                    Some(self.counts.marks.get(&id).copied().unwrap_or_default()),
                    self.is_browsing(Scope::Mark(id)),
                    cx,
                )
                .drag_over::<DraggedPapers>(move |s, _, _, _| s.bg(drop))
                .on_drop(cx.listener(move |this, papers: &DraggedPapers, _, cx| {
                    this.set_mark(papers.0.clone(), id, true, cx);
                }))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.select_scope(Scope::Mark(id), cx)),
                ),
            );
        }
        out
    }

    fn label_items(
        &self,
        parent: Option<Uuid>,
        depth: usize,
        out: &mut Vec<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) {
        // 別々の端末での編集が重なって循環しても止まるようにする
        if depth > 20 {
            return;
        }
        out.extend(self.label_input_row(Naming::New(parent), depth, cx));
        let mut children = self.labels.children(parent);
        let sort = self.config.label_sort;
        self.counts.sort_labels(&mut children, sort);
        for (i, l) in children.iter().enumerate() {
            let id = l.id;
            let has_children = !self.labels.children(Some(id)).is_empty();
            let open = !self.config.collapsed.contains(&id);
            let input = self.label_naming.as_ref();
            let naming = input.is_some_and(|n| n.target == Naming::New(Some(id)));
            let path = self.labels.path(id).unwrap_or_default();
            let drop = cx.theme().drop_target;
            let toggle = has_children.then(|| {
                let flip = move |c: &mut Config| {
                    if !c.collapsed.remove(&id) {
                        c.collapsed.insert(id);
                    }
                };
                self.toggle(open, flip, cx)
            });
            // 自分や、自分の下には移せない
            let target = self
                .dragged_label
                .filter(|d| *d != id && !self.labels.descendants(*d).contains(&id));
            // 開いているラベルのすぐ下は、その子の場所になる
            let below = (!(has_children && open)).then(|| children.get(i + 1).map(|n| n.id));
            // 自動で並べているときは、間に落とせない
            let gaps = target.filter(|_| sort == LabelSort::Manual).map(|_| {
                let above = self.label_gap("above", parent, Some(id), cx).top_0();
                let below = below.map(|b| self.label_gap("below", parent, b, cx).bottom_0());
                [Some(above), below].into_iter().flatten()
            });
            let (this, dragged) = (cx.entity(), DraggedLabel(id, l.name.clone().into()));
            let row = self.label_input_row(Naming::Rename(id), depth, cx);
            let count = self.counts.labels.get(&id).copied().unwrap_or_default();
            // マウスを乗せている間は、件数の代わりに追加のボタンを出す
            let trailing = div()
                .relative()
                .flex_none()
                .min_w(px(20.))
                .h(px(20.))
                .flex()
                .items_center()
                .justify_end()
                .child(ui::count(count, cx).group_hover(LABEL_ROW, |s| s.invisible()))
                .child(
                    div()
                        .absolute()
                        .right(px(-6.))
                        .invisible()
                        .group_hover(LABEL_ROW, |s| s.visible())
                        .child(self.add_label_button(Some(id), cx)),
                );
            out.push(row.unwrap_or_else(|| {
                ui::nav_row(
                    SharedString::from(id.to_string()),
                    depth,
                    toggle,
                    l.name.clone(),
                    None,
                    self.is_browsing(Scope::Label(id)),
                    cx,
                )
                .group(LABEL_ROW)
                .relative()
                .child(trailing)
                .on_drag(dragged, move |d, _, _, cx| {
                    this.update(cx, |this, _| this.dragged_label = Some(d.0));
                    cx.new(|_| d.clone())
                })
                .when(target.is_some(), |d| {
                    d.drag_over::<DraggedLabel>(move |s, _, _, _| s.bg(drop))
                        .on_drop(cx.listener(move |this, d: &DraggedLabel, _, cx| {
                            this.move_label(d.0, Some(id), None, cx);
                        }))
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.label_menu = Some((id, e.position));
                        cx.notify();
                    }),
                )
                .drag_over::<DraggedPapers>(move |s, _, _, _| s.bg(drop))
                .on_drop(cx.listener(move |this, papers: &DraggedPapers, _, cx| {
                    this.add_label(papers.0.clone(), path.clone(), cx);
                }))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.select_scope(Scope::Label(id), cx)),
                )
                .children(gaps.into_iter().flatten())
            }));
            if (has_children && open) || naming {
                self.label_items(Some(id), depth + 1, out, cx);
            }
        }
    }

    /// ラベルとラベルの間。ここに落とすと、その位置に並べる。
    fn label_gap(
        &self,
        id: &'static str,
        parent: Option<Uuid>,
        before: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let line = cx.theme().drag_border;
        div()
            .id(id)
            .absolute()
            .left_0()
            .right_0()
            .h(px(8.))
            // 下の行に落としたことにならないようにする
            .occlude()
            .drag_over::<DraggedLabel>(move |s, _, _, _| {
                let s = s.border_color(line);
                if id == "above" {
                    s.border_t_2()
                } else {
                    s.border_b_2()
                }
            })
            .on_drop(cx.listener(move |this, d: &DraggedLabel, _, cx| {
                this.move_label(d.0, parent, before, cx);
            }))
    }

    fn label_sort_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        // 開いているメニューに重ねない
        let tip = match self.label_sort_menu {
            Some(_) => SharedString::default(),
            None => tr!("label.sort"),
        };
        icon_button("sort-labels", "arrow-up-down", None, tip, cx)
            .size(px(20.))
            .min_w(px(20.))
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.label_sort_menu = Some(e.position());
                cx.notify();
            }))
    }

    pub(super) fn render_label_sort_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.label_sort_menu?;
        let mut menu = ui::popup(cx).min_w(px(180.));
        for (id, name, sort) in [
            ("name", tr!("label.sort_name"), LabelSort::Name),
            ("read", tr!("label.sort_read"), LabelSort::LastRead),
            ("edited", tr!("label.sort_edited"), LabelSort::LastEdited),
            ("added", tr!("label.sort_added"), LabelSort::LastAdded),
            ("manual", tr!("label.sort_manual"), LabelSort::Manual),
        ] {
            let on = self.config.label_sort == sort;
            menu = menu.child(ui::check_item(id, None, name, on, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.label_sort_menu = None;
                    this.config.label_sort = sort;
                    this.config.save();
                    cx.notify();
                },
            )));
        }
        let menu = menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.label_sort_menu = None;
            cx.notify();
        }));
        Some(ui::menu_at(at, menu))
    }

    /// ラベルを右クリックしたときのメニュー。
    pub(super) fn render_label_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.label_menu?;
        let menu = ui::popup(cx)
            .min_w(px(140.))
            .child(
                ui::menu_item("rename-label", tr!("label.rename"), cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.label_menu = None;
                        this.rename_label(id, window, cx);
                    },
                )),
            )
            .child(
                ui::menu_item("delete-label", tr!("label.delete"), cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.label_menu = None;
                        this.modal = Some(Modal::DeleteLabel(id));
                        cx.notify();
                    },
                )),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.label_menu = None;
                cx.notify();
            }));
        Some(ui::menu_at(at, menu))
    }

    /// 「マーク」「ラベル」の見出し。押すと中身を畳む。
    fn section(
        &self,
        name: SharedString,
        open: bool,
        toggle: impl Fn(&mut Config) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let arrow = ui::arrow(open, cx).into_any_element();
        ui::nav_row(name.clone(), 0, Some(arrow), name, None, false, cx)
            .mt(px(14.))
            .font_weight(FontWeight::BOLD)
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(&mut this.config);
                this.config.save();
                cx.notify();
            }))
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = &self.counts;
        let mut items = vec![];
        for (name, count, scope) in [
            (tr!("scope.all"), c.all, Scope::All),
            (tr!("scope.read_later"), c.read_later, Scope::ReadLater),
            (
                tr!("scope.recently_added"),
                c.recently_added,
                Scope::RecentlyAdded,
            ),
            (
                tr!("scope.recently_read"),
                c.recently_read,
                Scope::RecentlyRead,
            ),
            (tr!("scope.unsorted"), c.unsorted, Scope::Unsorted),
            (
                tr!("scope.metadata_only"),
                c.metadata_only,
                Scope::MetadataOnly,
            ),
            (tr!("scope.retracted"), c.retracted, Scope::Retracted),
            (tr!("scope.duplicates"), c.duplicates, Scope::Duplicates),
            (tr!("scope.trash"), c.trash, Scope::Trash),
        ] {
            // ないことが多いので、あるときだけ出す
            let rare = [Scope::Retracted, Scope::Duplicates].contains(&scope);
            let folded = self.config.scopes_closed && scope != Scope::All;
            // 開いているものは、畳んでも残す
            if (folded || rare && count == 0) && self.scope != scope {
                continue;
            }
            items.push(self.scope_item(name, count, scope, cx));
        }
        items.push(self.section(
            tr!("mark.title"),
            !self.config.marks_closed,
            |c| c.marks_closed ^= true,
            cx,
        ));
        if !self.config.marks_closed {
            items.extend(self.mark_items(cx));
        }
        items.push(self.section(
            tr!("label.title"),
            !self.config.labels_closed,
            |c| c.labels_closed ^= true,
            cx,
        ));
        if let Some(row) = items.pop() {
            let drop = cx.theme().drop_target;
            items.push(
                row.child(self.label_sort_button(cx))
                    .child(self.add_label_button(None, cx).mr(px(-6.)))
                    // 見出しに落とすと、一番上の階層の最後に移す
                    .drag_over::<DraggedLabel>(move |s, _, _, _| s.bg(drop))
                    .on_drop(cx.listener(|this, d: &DraggedLabel, _, cx| {
                        this.move_label(d.0, None, None, cx);
                    })),
            );
        }
        if !self.config.labels_closed {
            self.label_items(None, 0, &mut items, cx);
        }
        // メニューを開いている間は、説明が重ならないようにする
        let library = match self.library_menu {
            Some(_) => SharedString::default(),
            None => self.library_place(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .id("scopes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .px(px(8.))
                    .py(px(12.))
                    .children(items),
            )
            .children(self.render_jobs(cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        icon_button("folder", "library-folder", None, library, cx).on_click(
                            cx.listener(|this, e: &ClickEvent, _, cx| {
                                this.library_menu = Some(e.position());
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon_button("sync", "refresh-cw", None, tr!("folder.check"), cx)
                            .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                    )
                    .child(
                        icon_button("settings", "settings", None, tr!("settings.title"), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(SettingsTab::General, window, cx)
                            })),
                    ),
            )
    }
}
