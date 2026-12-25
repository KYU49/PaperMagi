//! 重複した論文を、1組ずつ確かめて統合する画面。

use super::*;
use crate::ai;
use gpui_component::Disableable;
use papermagi_core::{
    cache::{DuplicateGroup, DuplicateReason},
    library::{DuplicateChoices, Merged},
};

pub(super) struct MergeDialog {
    /// 先頭が、今出している組。
    groups: Vec<DuplicateGroup>,
    choices: DuplicateChoices,
    keep: Uuid,
    /// 自分で選んだ論文か。
    chosen: bool,
    busy: bool,
}

#[derive(Clone, Copy)]
enum Step {
    Merge,
    /// 確かめなくてよい組を、まとめて統合する。
    Certain,
    /// 重複ではない。`Some` なら、その論文だけを外す。
    Apart(Option<Uuid>),
}

fn reason_text(r: DuplicateReason) -> SharedString {
    match r {
        DuplicateReason::Doi => tr!("merge.doi"),
        DuplicateReason::Pmid => tr!("merge.pmid"),
        DuplicateReason::SameFile => tr!("merge.same_file"),
        DuplicateReason::SameContent => tr!("merge.same_content"),
        DuplicateReason::Title => tr!("merge.same_title"),
    }
}

impl Workspace {
    /// 2件以上選んでいればその論文、そうでなければ重複していそうな組を、選んだものから順に出す。
    pub(super) fn open_merge(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let Some(s) = self.session.clone() else {
            return;
        };
        let chosen = ids.len() > 1;
        self.run(
            async move {
                if chosen {
                    return Ok(vec![DuplicateGroup {
                        ids,
                        reasons: vec![],
                        certain: false,
                    }]);
                }
                let mut groups = s.library.duplicate_groups()?;
                if let Some(i) = groups
                    .iter()
                    .position(|g| ids.iter().any(|x| g.ids.contains(x)))
                {
                    groups.rotate_left(i);
                }
                Ok::<_, papermagi_core::Error>(groups)
            },
            move |this, result, cx| match result {
                Ok(groups) => this.show_group(groups, chosen, cx),
                Err(e) => this.fail(e, cx),
            },
            cx,
        );
    }

    /// 先頭の組を出す。なければ閉じる。
    fn show_group(&mut self, groups: Vec<DuplicateGroup>, chosen: bool, cx: &mut Context<Self>) {
        let (Some(s), Some(ids)) = (self.session.clone(), groups.first().map(|g| g.ids.clone()))
        else {
            self.modal = None;
            cx.notify();
            return;
        };
        self.run(
            async move { s.library.duplicate_choices(&ids).await },
            move |this, result, cx| match result {
                Ok(choices) => {
                    this.modal = Some(Modal::Merge(MergeDialog {
                        groups,
                        keep: choices.keep,
                        choices,
                        chosen,
                        busy: false,
                    }));
                }
                Err(e) => {
                    this.modal = None;
                    this.fail(e, cx);
                }
            },
            cx,
        );
    }

    /// 統合などをして、残りの組に進む。
    fn merge_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let (Some(s), Some(Modal::Merge(d))) = (self.session.clone(), &mut self.modal) else {
            return;
        };
        if std::mem::replace(&mut d.busy, true) {
            return;
        }
        let (mut groups, keep, chosen) = (d.groups.clone(), d.keep, d.chosen);
        let ids = groups[0].ids.clone();
        let involved: Vec<Uuid> = match step {
            Step::Merge => ids.clone(),
            Step::Certain => {
                let certain = groups.iter().filter(|g| g.certain);
                certain.flat_map(|g| g.ids.clone()).collect()
            }
            Step::Apart(_) => vec![],
        };
        // 開いているPDFに書きかけの注釈があれば、先に書き込む
        let mut writes = vec![];
        for t in self.tabs.iter().filter(|t| involved.contains(&t.paper_id)) {
            writes.extend(t.view.update(cx, |v, _| v.pending_write()));
        }
        self.run(
            async move {
                for w in writes {
                    w.await;
                }
                let lib = &s.library;
                let (mut done, mut error) = (vec![], None);
                match step {
                    Step::Merge => {
                        let others = ids.into_iter().filter(|id| *id != keep).collect();
                        done.push(Merged { keep, others });
                        for other in &done[0].others {
                            lib.merge_papers(keep, *other).await?;
                        }
                        groups.remove(0);
                    }
                    Step::Certain => {
                        (done, error) = lib.merge_certain().await?;
                        groups = lib.duplicate_groups()?;
                    }
                    Step::Apart(None) => {
                        lib.mark_distinct(&ids, &ids).await?;
                        groups.remove(0);
                    }
                    Step::Apart(Some(id)) => {
                        groups[0].ids.retain(|x| *x != id);
                        lib.mark_distinct(&[id], &groups[0].ids).await?;
                    }
                }
                for m in &done {
                    for other in &m.others {
                        ai::merge(s.id, m.keep, *other)?;
                    }
                }
                Ok::<_, papermagi_core::Error>((groups, done, error))
            },
            move |this, result, cx| {
                match result {
                    Ok((groups, done, error)) => {
                        // 開いていたPDFは、統合で中身や組み合わせが変わっている
                        for m in &done {
                            for id in m.others.iter().chain([&m.keep]) {
                                this.chats.remove(id);
                                if let Some(i) = this.tabs.iter().position(|t| t.paper_id == *id) {
                                    this.close_tab(i, cx);
                                }
                            }
                        }
                        this.selected.clear();
                        match error {
                            Some(e) => this.fail(e, cx),
                            None if matches!(step, Step::Certain) => {
                                this.say(tr!("merge.done", n = done.len()), cx);
                            }
                            None => {}
                        }
                        this.show_group(groups, chosen, cx);
                    }
                    Err(e) => {
                        this.modal = None;
                        this.fail(e, cx);
                    }
                }
                this.reload(cx);
            },
            cx,
        );
    }

    pub(super) fn render_merge(&self, d: &MergeDialog, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let (border, picked) = (cx.theme().border, cx.theme().foreground);
        let several = d.choices.papers.len() > 2 && !d.chosen;
        let papers = d.choices.papers.iter().map(|p| {
            let (id, on) = (p.id, p.id == d.keep);
            let mut facts = vec![];
            if let Some(doi) = &p.doi {
                facts.push(format!("DOI {doi}").into());
            }
            if p.pdfs > 0 {
                facts.push(tr!("merge.pdfs", n = p.pdfs));
            }
            if p.notes > 0 {
                facts.push(tr!("merge.notes", n = p.notes));
            }
            facts.extend(p.labels.iter().map(|l| l.replace('/', " / ").into()));
            div()
                .id(SharedString::from(id.to_string()))
                .flex()
                .gap_3()
                .p_3()
                .rounded(px(6.))
                .border_1()
                .border_color(if on { picked } else { border })
                .cursor_pointer()
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .mt(px(3.))
                        .p(px(3.))
                        .rounded_full()
                        .border_1()
                        .border_color(if on { picked } else { muted })
                        .when(on, |x| x.child(div().size_full().rounded_full().bg(picked))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::BOLD).child(p.title.clone()))
                        .child(div().truncate().child(p.authors.clone()))
                        .child(div().text_color(muted).child(p.source.clone()))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x_3()
                                .text_color(muted)
                                .children(facts.into_iter().map(|f: SharedString| div().child(f))),
                        )
                        .when(!p.memo.is_empty(), |x| {
                            x.child(div().pt_1().line_clamp(2).child(p.memo.clone()))
                        }),
                )
                .when(several, |x| {
                    let name = SharedString::from(format!("apart-{id}"));
                    x.child(
                        icon_button(name, "x", None, tr!("merge.apart"), cx).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.merge_step(Step::Apart(Some(id)), cx);
                            },
                        )),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Modal::Merge(d)) = &mut this.modal {
                        d.keep = id;
                        cx.notify();
                    }
                }))
        });
        let step = |id: &'static str, label: SharedString, kind, step: Step| {
            button(id, label, kind)
                .disabled(d.busy)
                .on_click(cx.listener(move |this, _, _, cx| this.merge_step(step, cx)))
        };
        let certain = d.groups.iter().filter(|g| g.certain).count();
        let reasons = d.groups[0].reasons.iter().map(|r| reason_text(*r));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(tr!("merge.keep"))
                    .child(div().flex_1())
                    .children(reasons.map(|r| div().text_color(muted).child(r))),
            )
            .child(
                div()
                    .id("merge-papers")
                    .h_auto()
                    .max_h(px(420.))
                    .pr_4()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(papers),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_3()
                    .when(d.groups.len() > 1, |x| {
                        let left = tr!("merge.remaining", n = d.groups.len());
                        x.child(div().text_color(muted).child(left))
                    })
                    .when(certain > 1, |x| {
                        let label = tr!("merge.certain", n = certain);
                        x.child(step("certain", label, Kind::Quiet, Step::Certain))
                    })
                    .child(div().flex_1())
                    .when(!d.chosen, |x| {
                        let label = tr!("merge.apart");
                        x.child(step("apart", label, Kind::Quiet, Step::Apart(None)))
                    })
                    .child(step(
                        "merge-ok",
                        tr!("merge.merge"),
                        Kind::Primary,
                        Step::Merge,
                    )),
            )
    }
}
