//! 左の欄。分類、マーク、ラベルで一覧を絞り込む。

use super::*;

impl Workspace {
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
                .drag_over::<DraggedPapers>(move |s, _, _, _| s.bg(drop))
                .on_drop(cx.listener(move |this, papers: &DraggedPapers, _, cx| {
                    this.add_label(papers.0.clone(), path.clone(), cx);
                }))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.select_scope(Scope::Label(id), cx)),
                ),
            );
            if has_children && open {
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
        let mut empty = false;
        if !self.labels_closed {
            let before = items.len();
            self.label_items(None, 0, &mut items, cx);
            empty = items.len() == before;
        }
        let muted = cx.theme().muted_foreground;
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
                    .children(items)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(px(20.))
                                .text_xs()
                                .text_color(muted)
                                .child(tr!("label.empty")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .p_2()
                    .child(
                        icon_button("folder", "folder-open", None, tr!("folder.other"), cx)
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
