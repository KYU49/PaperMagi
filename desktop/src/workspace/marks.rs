//! マークを付け外しするメニューと、マークの種類を変える画面。

use super::*;
use crate::assets::{COLORS, SHAPES};
use gpui_component::{Sizable, input::Input};

/// 編集中のマーク。保存を押すまで、元のデータは変えない。
#[derive(Clone)]
pub(super) struct MarkEditor {
    rows: Vec<MarkRow>,
    /// 形と色を選んでいる行。
    picking: Option<usize>,
}

#[derive(Clone)]
struct MarkRow {
    /// `None` は、これから追加するマーク。
    id: Option<Uuid>,
    shape: SharedString,
    color: SharedString,
    name: Entity<InputState>,
    /// 開いたときの名前。変えていなければ、最初から入っているマークの名前は言語に合わせたままにする。
    original: SharedString,
    deleted: bool,
}

impl Workspace {
    /// 付いているマークの印。並び順は、どの論文でも同じにする。
    pub(super) fn mark_icons(&self, ids: &[Uuid], max: usize) -> Vec<Svg> {
        self.marks
            .active()
            .into_iter()
            .filter(|m| ids.contains(&m.id))
            .take(max)
            .map(|m| ui::mark_icon(Some((&m.shape, &m.color))))
            .collect()
    }

    /// 論文のマークと、「あとで読む」。
    pub(super) fn marks_of(&self, id: Uuid) -> (&[Uuid], bool) {
        if let Some(d) = self.detail.as_ref().filter(|d| d.paper.id == id) {
            (&d.paper.mark_ids, d.paper.is_read_later)
        } else if let Some(r) = self.rows.iter().find(|r| r.id == id) {
            (&r.mark_ids, r.is_read_later)
        } else {
            (&[], false)
        }
    }

    pub(super) fn set_mark(
        &mut self,
        ids: Vec<Uuid>,
        mark: Uuid,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.change_papers(
            ids,
            move |s, id| async move { s.library.set_mark(id, mark, on).await.map(drop) },
            cx,
        );
    }

    /// マークの印の説明。メニューを開いている間は、重なるので出さない。
    pub(super) fn mark_hint(&self) -> SharedString {
        match self.mark_menu {
            Some(_) => "".into(),
            None => tr!("mark.change"),
        }
    }

    pub(super) fn open_mark_menu(
        &mut self,
        ids: Vec<Uuid>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.mark_menu = Some((ids, at));
        cx.notify();
    }

    pub(super) fn render_mark_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ids, at) = self.mark_menu.clone()?;
        let foreground = cx.theme().foreground;
        // 複数の論文を選んでいるときは、全部に付いている場合だけチェックを出す
        let all = |f: &dyn Fn(&[Uuid], bool) -> bool| {
            ids.iter().all(|id| {
                let (marks, later) = self.marks_of(*id);
                f(marks, later)
            })
        };
        let item = |id: SharedString, symbol: Svg, name: SharedString, on: bool, cx: &App| {
            ui::choice_row(id, None, cx)
                .gap(px(10.))
                .px_2()
                .child(symbol)
                .child(div().flex_1().child(name))
                .when(on, |d| d.child(ui::icon("check", foreground).size(px(14.))))
        };
        let mut menu = ui::popup(cx).min_w(px(196.)).flex().flex_col();
        for m in self.marks.active() {
            let (mark, ids) = (m.id, ids.clone());
            let on = all(&|marks, _| marks.contains(&mark));
            menu = menu.child(
                item(
                    mark.to_string().into(),
                    ui::mark_icon(Some((&m.shape, &m.color))),
                    locale::mark_name(m),
                    on,
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_mark(ids.clone(), mark, !on, cx)),
                ),
            );
        }
        let later = all(&|_, later| later);
        let menu = menu
            .child(ui::divider(cx))
            .child(
                item(
                    "read-later".into(),
                    ui::icon("bookmark", foreground).size(px(14.)),
                    tr!("scope.read_later"),
                    later,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_papers(
                        ids.clone(),
                        move |s, id| async move {
                            s.library.set_read_later(id, !later).await.map(drop)
                        },
                        cx,
                    );
                })),
            )
            .child(ui::divider(cx))
            .child(
                ui::choice_row("edit-marks", None, cx)
                    .px_2()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr!("mark.edit"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_mark_editor(window, cx))),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.mark_menu = None;
                cx.notify();
            }));
        Some(
            deferred(
                anchored()
                    .position(at + point(px(-10.), px(14.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    // ---- 種類の編集 ----

    fn open_mark_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = vec![];
        for m in self.marks.active() {
            let name = locale::mark_name(m);
            rows.push(MarkRow {
                id: Some(m.id),
                shape: m.shape.clone().into(),
                color: m.color.clone().into(),
                name: name_input(name.clone(), window, cx),
                original: name,
                deleted: false,
            });
        }
        self.mark_menu = None;
        self.modal = Some(Modal::Marks(MarkEditor {
            rows,
            picking: None,
        }));
        cx.notify();
    }

    /// 開いている編集画面の内容を変える。
    fn edit_marks(&mut self, f: impl FnOnce(&mut MarkEditor), cx: &mut Context<Self>) {
        if let Some(Modal::Marks(e)) = &mut self.modal {
            f(e);
            cx.notify();
        }
    }

    pub(super) fn save_marks(&mut self, cx: &mut Context<Self>) {
        let (Some(Modal::Marks(editor)), Some(s)) = (self.modal.take(), self.session.clone())
        else {
            return;
        };
        let rows: Vec<_> = editor
            .rows
            .into_iter()
            .map(|r| {
                let name = r.name.read(cx).value().trim().to_owned();
                // 空にされたら、元の名前のままにする
                let renamed = !name.is_empty() && name != r.original.as_ref();
                (r, renamed.then_some(name))
            })
            .collect();
        let fallback = tr!("mark.new");
        self.run(
            async move {
                s.library
                    .update_marks(move |set| {
                        for (r, name) in rows {
                            match r.id {
                                Some(id) => set.edit(id, |m| {
                                    if r.deleted {
                                        m.deleted_at = Some(papermagi_core::model::now());
                                        return;
                                    }
                                    m.shape = r.shape.to_string();
                                    m.color = r.color.to_string();
                                    if name.is_some() {
                                        m.name = name;
                                    }
                                }),
                                None if r.deleted => {}
                                None => {
                                    let name = name.unwrap_or_else(|| fallback.to_string());
                                    set.add(&name, &r.shape, &r.color);
                                }
                            }
                        }
                    })
                    .await
            },
            |this, result, cx| {
                match result {
                    // 見ていたマークを削除したとき
                    Ok(set) => {
                        if let Scope::Mark(id) = this.scope
                            && !set.active().iter().any(|m| m.id == id)
                        {
                            this.select_scope(Scope::All, cx);
                        }
                    }
                    Err(e) => this.fail(e, cx),
                }
                this.reload(cx);
            },
            cx,
        );
    }

    pub(super) fn render_mark_editor(&self, editor: &MarkEditor, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let mut out = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().pb_2().text_color(muted).child(tr!("mark.edit_hint")));
        for (i, r) in editor.rows.iter().enumerate().filter(|(_, r)| !r.deleted) {
            let used =
                r.id.and_then(|id| self.counts.marks.get(&id))
                    .copied()
                    .unwrap_or_default();
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::symbol_button(("shape", i), tr!("mark.shape"), cx)
                            .child(ui::mark_icon(Some((&r.shape, &r.color))))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_marks(
                                    |e| e.picking = (e.picking != Some(i)).then_some(i),
                                    cx,
                                );
                            })),
                    )
                    .child(div().flex_1().child(Input::new(&r.name).small()))
                    .child(
                        div()
                            .w(px(72.))
                            .text_right()
                            .text_xs()
                            .text_color(muted)
                            .when(used > 0, |d| d.child(tr!("mark.used", n = used))),
                    )
                    .child(
                        icon_button(("delete", i), "trash", None, tr!("mark.delete"), cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.edit_marks(|e| e.rows[i].deleted = true, cx)
                            }),
                        ),
                    ),
            );
            if editor.picking == Some(i) {
                out = out.child(self.render_mark_picker(i, r, cx));
            }
        }
        out.child(div().flex().pt_1().child(
            button("add-mark", tr!("mark.add"), Kind::Quiet).on_click(cx.listener(
                |this, _, window, cx| {
                    let name = name_input(tr!("mark.new"), window, cx);
                    this.edit_marks(
                        |e| {
                            // まだ使っていない形と色を選ぶ
                            let n = e.rows.iter().filter(|r| !r.deleted).count();
                            e.picking = Some(e.rows.len());
                            e.rows.push(MarkRow {
                                id: None,
                                shape: SHAPES[n % SHAPES.len()].into(),
                                color: COLORS[n % COLORS.len()].into(),
                                name,
                                original: "".into(),
                                deleted: false,
                            });
                        },
                        cx,
                    );
                },
            )),
        ))
    }

    fn render_mark_picker(&self, i: usize, r: &MarkRow, cx: &mut Context<Self>) -> Div {
        let selected = cx.theme().foreground;
        let clear = transparent_black();
        let frame = |on: bool| if on { selected } else { clear };
        let mut shapes = div().flex().gap_1();
        for s in SHAPES {
            shapes = shapes.child(
                ui::symbol_button(s, tr!("mark.shape"), cx)
                    .border_1()
                    .border_color(frame(r.shape == s))
                    .child(ui::mark_icon(Some((s, &r.color))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_marks(|e| e.rows[i].shape = s.into(), cx)
                    })),
            );
        }
        let mut colors = div().flex().gap_1();
        for c in COLORS {
            colors = colors.child(
                ui::symbol_button(c, tr!("mark.shape"), cx)
                    .border_1()
                    .border_color(frame(r.color.eq_ignore_ascii_case(c)))
                    .child(div().size(px(16.)).rounded(px(3.)).bg(theme::parse(c)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_marks(|e| e.rows[i].color = c.into(), cx)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pl(px(34.))
            .py_1()
            .child(shapes)
            .child(colors)
    }
}

fn name_input(
    name: SharedString,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder(tr!("mark.name"));
        input.set_value(name, window, cx);
        input
    })
}
