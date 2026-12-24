//! 左の欄。分類、マーク、ラベルで一覧を絞り込む。

use super::*;
use gpui_component::{
    Sizable,
    input::{Escape, Input},
};

/// 名前を入力している、作りかけのラベル。
pub(super) struct NewLabel {
    parent: Option<Uuid>,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl Workspace {
    /// ラベルの行の右端に置く、その下にラベルを追加するボタン。
    fn add_label_button(&self, parent: Option<Uuid>, cx: &mut Context<Self>) -> Stateful<Div> {
        icon_button("add-label", "plus", None, tr!("label.add"), cx)
            .size(px(20.))
            .min_w(px(20.))
            .ml(px(4.))
            .mr(px(-6.))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_label(parent, window, cx);
            }))
    }

    fn start_label(&mut self, parent: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_label(cx);
        self.labels_closed = false;
        if let Some(id) = parent {
            self.collapsed.remove(&id);
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("label.new_placeholder")));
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
        input.update(cx, |i, cx| i.focus(window, cx));
        self.new_label = Some(NewLabel {
            parent,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// 入力された名前でラベルを作る。空なら何もしない。
    fn finish_label(&mut self, cx: &mut Context<Self>) {
        let Some(new) = self.new_label.take() else {
            return;
        };
        cx.notify();
        let name = new.input.read(cx).value().trim().to_owned();
        let Some(s) = self.session.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        self.run(
            async move { s.library.create_label(new.parent, &name).await },
            |this, result, cx| match result {
                Ok(_) => this.reload(cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// `parent` の下に作っている途中のラベルの入力欄。
    fn new_label_row(
        &self,
        parent: Option<Uuid>,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let new = self.new_label.as_ref().filter(|n| n.parent == parent)?;
        Some(
            div()
                .id("new-label")
                .flex_none()
                .pl(px(14. * depth as f32 + 20.))
                .py(px(2.))
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.new_label = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(ime::field(&new.input, Input::new(&new.input).small())),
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

    fn scope_item(
        &self,
        name: SharedString,
        count: usize,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.is_browsing(scope);
        ui::nav_row(name.clone(), 0, None, name, Some(count), selected, cx)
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
                    Some(ui::mark_icon(Some((&m.shape, &m.color))).into_any_element()),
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
        out.extend(self.new_label_row(parent, depth, cx));
        let children_of = |parent| {
            let labels = self.labels.labels.iter();
            labels.filter(move |l| l.deleted_at.is_none() && l.parent_id == parent)
        };
        let mut children: Vec<_> = children_of(parent).collect();
        children.sort_by(|a, b| {
            a.order
                .total_cmp(&b.order)
                .then_with(|| a.name.cmp(&b.name))
        });
        for l in children {
            let id = l.id;
            let has_children = children_of(Some(id)).next().is_some();
            let open = !self.collapsed.contains(&id);
            let naming = self
                .new_label
                .as_ref()
                .is_some_and(|n| n.parent == Some(id));
            let path = self.labels.path(id).unwrap_or_default();
            let drop = cx.theme().drop_target;
            let toggle = has_children.then(|| {
                ui::symbol_button("toggle", tr!("label.toggle"), cx)
                    .size(px(20.))
                    .min_w(px(20.))
                    .child(ui::arrow(open, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(&id) {
                            this.collapsed.insert(id);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .into_any_element()
            });
            out.push(
                ui::nav_row(
                    SharedString::from(id.to_string()),
                    depth,
                    toggle,
                    l.name.clone(),
                    Some(self.counts.labels.get(&id).copied().unwrap_or_default()),
                    self.is_browsing(Scope::Label(id)),
                    cx,
                )
                .child(self.add_label_button(Some(id), cx))
                .drag_over::<DraggedPapers>(move |s, _, _, _| s.bg(drop))
                .on_drop(cx.listener(move |this, papers: &DraggedPapers, _, cx| {
                    this.add_label(papers.0.clone(), path.clone(), cx);
                }))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.select_scope(Scope::Label(id), cx)),
                ),
            );
            if (has_children && open) || naming {
                self.label_items(Some(id), depth + 1, out, cx);
            }
        }
    }

    /// 「マーク」「ラベル」の見出し。押すと中身を畳む。
    fn section(
        &self,
        name: SharedString,
        open: bool,
        toggle: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let arrow = ui::arrow(open, cx).into_any_element();
        ui::nav_row(name.clone(), 0, Some(arrow), name, None, false, cx)
            .mt(px(14.))
            .font_weight(FontWeight::BOLD)
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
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
            (tr!("scope.trash"), c.trash, Scope::Trash),
        ] {
            items.push(self.scope_item(name, count, scope, cx));
        }
        items.push(self.section(
            tr!("mark.title"),
            !self.marks_closed,
            |this| this.marks_closed ^= true,
            cx,
        ));
        if !self.marks_closed {
            items.extend(self.mark_items(cx));
        }
        items.push(self.section(
            tr!("label.title"),
            !self.labels_closed,
            |this| this.labels_closed ^= true,
            cx,
        ));
        if let Some(row) = items.pop() {
            items.push(row.child(self.add_label_button(None, cx)));
        }
        if !self.labels_closed {
            self.label_items(None, 0, &mut items, cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("scopes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .px(px(8.))
                    .py(px(12.))
                    .children(items),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .p_2()
                    .child(
                        icon_button("folder", "library-folder", None, tr!("folder.other"), cx)
                            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                    )
                    .child(
                        icon_button("sync", "refresh-cw", None, tr!("folder.check"), cx)
                            .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                    )
                    .child(
                        icon_button("settings", "settings", None, tr!("settings.title"), cx)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            ),
                    ),
            )
    }
}
