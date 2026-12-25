//! コマンドパレット（Ctrl+K）。操作、分類、ラベル、論文を、名前で探して実行する。

#[cfg(windows)]
use super::cite::WordAction;
use super::*;
use gpui_component::input::{Escape, Input, MoveDown, MoveUp};
use std::rc::Rc;

/// 一緒に出す論文の件数。
const PAPERS: u32 = 8;

type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

#[derive(Clone)]
struct Item {
    icon: &'static str,
    name: SharedString,
    /// 名前の右に薄く出す補足。
    hint: SharedString,
    run: Run,
}

impl Item {
    fn new(
        icon: &'static str,
        name: impl Into<SharedString>,
        run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> Self {
        Self {
            icon,
            name: name.into(),
            hint: SharedString::default(),
            run: Rc::new(run),
        }
    }
}

pub(super) struct Palette {
    input: Entity<InputState>,
    items: Vec<Item>,
    at: usize,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

/// 空白で区切った語を、全て含むか。
fn matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query.split_whitespace().all(|w| name.contains(w))
}

impl Workspace {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() || self.modal.is_some() || self.palette.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("common.palette")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => this.search_palette(cx),
                InputEvent::PressEnter { .. } => {
                    let at = this.palette.as_ref().map(|p| p.at);
                    this.run_palette(at.unwrap_or_default(), window, cx);
                }
                _ => {}
            },
        );
        input.update(cx, |i, cx| i.focus(window, cx));
        self.palette = Some(Palette {
            input,
            items: vec![],
            at: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        });
        self.search_palette(cx);
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn run_palette(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.palette.as_ref().and_then(|p| p.items.get(i).cloned()) else {
            return;
        };
        // 入力欄に移る操作もあるので、先に閉じる
        self.close_palette(window, cx);
        (item.run)(self, window, cx);
    }

    fn step_palette(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.palette.as_mut().filter(|p| !p.items.is_empty()) {
            let n = p.items.len();
            p.at = (p.at + if down { 1 } else { n - 1 }) % n;
            p.scroll.scroll_to_item(p.at);
            cx.notify();
        }
    }

    fn search_palette(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else { return };
        let text = p.input.read(cx).value().trim().to_owned();
        let query = text.to_lowercase();
        let mut items = self.commands(cx);
        items.retain(|i| matches(&i.name, &query));
        if !text.is_empty() {
            items.extend(self.find_papers(text));
        }
        if let Some(p) = &mut self.palette {
            (p.items, p.at) = (items, 0);
            p.scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    fn find_papers(&self, search: String) -> Vec<Item> {
        let query = ListQuery {
            scope: Scope::All,
            search,
            sort: SortKey::Relevance,
            ascending: false,
            limit: Some(PAPERS),
        };
        let rows = self.session.as_ref().map(|s| s.library.list(&query));
        let rows = rows.and_then(Result::ok).unwrap_or_default();
        let item = |r: PaperRow| {
            let (id, has_pdf) = (r.id, r.has_pdf);
            let name = if r.title.is_empty() {
                tr!("list.no_title")
            } else {
                r.title.into()
            };
            let year = r.year.map(|y| y.to_string()).unwrap_or_default();
            let mut hint = format!("{} {year}", r.authors).trim().to_owned();
            if r.is_retracted {
                hint = format!("{}  {hint}", t!("retraction.tag"));
            }
            Item {
                hint: hint.into(),
                ..Item::new("file-text", name, move |this, _, cx| {
                    if has_pdf {
                        this.open_paper(id, None, cx);
                    } else {
                        this.select_scope(Scope::All, cx);
                        this.selected = vec![id];
                        this.load_detail(cx);
                    }
                })
            }
        };
        rows.into_iter().map(item).collect()
    }

    /// 今の画面でできる操作と、移動できる分類。
    fn commands(&self, cx: &App) -> Vec<Item> {
        let mut out = vec![];
        if let Some(view) = self.active_view() {
            let on_view = |icon, name, f: fn(&mut PdfView, &mut Context<PdfView>)| {
                let view = view.clone();
                Item::new(icon, name, move |_, _, cx| view.update(cx, f))
            };
            out.push(Item::new("search", tr!("reader.search"), |this, w, cx| {
                this.focus_search(w, cx)
            }));
            for (icon, name, tool) in reader::tools() {
                let view = view.clone();
                out.push(Item::new(icon, name, move |_, _, cx| {
                    view.update(cx, |v, cx| {
                        if v.tool() != tool {
                            v.set_tool(tool, cx);
                        }
                    })
                }));
            }
            out.push(on_view("move-horizontal", tr!("reader.fit"), |v, cx| {
                v.fit_width(cx)
            }));
            out.push(Item::new(
                "book-open",
                tr!("reader.spread"),
                |this, _, cx| this.toggle_spread(cx),
            ));
            let v = view.read(cx);
            if let Some(on) = v.shows_translation() {
                let name = if on {
                    tr!("translate.original")
                } else {
                    tr!("translate.show")
                };
                out.push(Item::new("languages", name, |this, w, cx| {
                    this.toggle_translation(w, cx)
                }));
                let id = v.paper_id;
                out.push(Item::new(
                    "languages",
                    tr!("translate.again"),
                    move |this, w, cx| this.translate(vec![id], true, w.window_handle(), cx),
                ));
            }
            if v.has_outline() {
                out.push(on_view("list", tr!("reader.outline"), |v, cx| {
                    v.toggle_outline(cx)
                }));
            }
            for (icon, name, side) in [
                ("highlighter", tr!("reader.notes"), ReaderSide::Notes),
                ("info", tr!("reader.info"), ReaderSide::Info),
                ("sparkles", tr!("reader.ai"), ReaderSide::Ai),
            ] {
                out.push(Item::new(icon, name, move |this, _, cx| {
                    this.show_side(side, cx)
                }));
            }
            out.push(Item::new("x", tr!("reader.close_tab"), |this, _, cx| {
                if let Some(i) = this.active {
                    this.close_tab(i, cx);
                }
            }));
            out.push(Item::new("library", tr!("list.title"), |this, _, cx| {
                this.activate_tab(None, cx)
            }));
        } else {
            out.push(Item::new("search", tr!("list.search"), |this, w, cx| {
                this.focus_search(w, cx)
            }));
        }
        let ids = self.chosen();
        let view = self.active_view();
        let translated = view.is_some_and(|v| v.read(cx).shows_translation().is_some());
        if !ids.is_empty() && !translated {
            let ids = ids.clone();
            out.push(Item::new(
                "languages",
                tr!("translate.run"),
                move |this, w, cx| this.translate(ids.clone(), false, w.window_handle(), cx),
            ));
        }
        #[cfg(windows)]
        let any = !ids.is_empty();
        if !ids.is_empty() {
            out.push(Item::new("quote", tr!("cite.title"), move |this, _, cx| {
                this.open_cite(ids.clone(), cx)
            }));
        }
        #[cfg(windows)]
        for (name, action, shown) in [
            (tr!("word.insert_command"), WordAction::Cite, any),
            (tr!("word.list_command"), WordAction::List, true),
            (tr!("word.update_command"), WordAction::Update, true),
        ] {
            if shown {
                out.push(Item::new("quote", name, move |this, _, cx| {
                    this.word(action, false, cx)
                }));
            }
        }
        if let Some(d) = &self.detail {
            let paper = d.paper.clone();
            out.push(Item::new(
                "pencil",
                tr!("edit.title"),
                move |this, w, cx| this.open_editor(&paper, w, cx),
            ));
        }
        out.extend([
            Item::new("file-plus", tr!("import.files"), |this, _, cx| {
                this.choose_files(cx)
            }),
            Item::new("link", tr!("import.identifier"), |this, w, cx| {
                this.ask_identifiers(w, cx)
            }),
            Item::new("file-plus", tr!("mendeley.title"), |this, _, cx| {
                this.open_mendeley(None, cx)
            }),
            Item::new("refresh-cw", tr!("folder.check"), |this, _, cx| {
                this.sync(cx)
            }),
            Item::new("library-folder", tr!("folder.other"), |this, _, cx| {
                this.choose_folder(cx)
            }),
            Item::new("cloud", tr!("drive.connect"), |this, w, cx| {
                this.open_wizard(w, cx)
            }),
            Item::new("settings", tr!("settings.title"), |this, w, cx| {
                this.open_settings(SettingsTab::General, w, cx)
            }),
        ]);
        let mut go = |icon, name: SharedString, scope| {
            out.push(Item::new(icon, name, move |this, _, cx| {
                this.select_scope(scope, cx)
            }));
        };
        for (name, scope) in [
            (tr!("scope.all"), Scope::All),
            (tr!("scope.read_later"), Scope::ReadLater),
            (tr!("scope.recently_added"), Scope::RecentlyAdded),
            (tr!("scope.recently_read"), Scope::RecentlyRead),
            (tr!("scope.unsorted"), Scope::Unsorted),
            (tr!("scope.metadata_only"), Scope::MetadataOnly),
            (tr!("scope.retracted"), Scope::Retracted),
            (tr!("scope.duplicates"), Scope::Duplicates),
            (tr!("scope.trash"), Scope::Trash),
        ] {
            if scope == Scope::Retracted && self.counts.retracted == 0
                || scope == Scope::Duplicates && self.counts.duplicates == 0
            {
                continue;
            }
            go("folder", name, scope);
        }
        for m in self.marks.active() {
            go("bookmark", locale::mark_name(m), Scope::Mark(m.id));
        }
        self.each_label(None, 0, &mut |id| {
            if let Some(path) = self.labels.path(id) {
                go("tag", path.into(), Scope::Label(id));
            }
        });
        out
    }

    /// 左の欄と同じ順に、全てのラベルを回る。
    fn each_label(&self, parent: Option<Uuid>, depth: usize, f: &mut impl FnMut(Uuid)) {
        if depth > 20 {
            return;
        }
        for l in self.labels.children(parent) {
            f(l.id);
            self.each_label(Some(l.id), depth + 1, f);
        }
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let rows = p.items.iter().enumerate().map(|(i, item)| {
            let selected = i == p.at;
            ui::choice_row(i, selected, cx)
                .px_2()
                .gap_2()
                .child(ui::icon(item.icon, muted))
                .child(div().min_w_0().truncate().child(item.name.clone()))
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .max_w(px(180.))
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(muted)
                        .child(item.hint.clone()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_palette(i, window, cx);
                }))
        });
        let list = div()
            .id("palette-items")
            .mt(px(6.))
            .max_h(px(400.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll)
            .flex()
            .flex_col()
            .children(rows)
            .vertical_scrollbar(&p.scroll);
        let panel = ui::popup(cx)
            .w(px(600.))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_palette(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_palette(true, cx)))
            .capture_action(
                cx.listener(|this, _: &Escape, window, cx| this.close_palette(window, cx)),
            )
            .child(ime::field(&p.input, Input::new(&p.input)))
            .child(list)
            .when(p.items.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_color(muted)
                        .child(tr!("common.no_match")),
                )
            })
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_palette(window, cx)));
        let area = div()
            .absolute()
            .top(px(84.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(panel);
        Some(deferred(area).with_priority(3).into_any_element())
    }
}
