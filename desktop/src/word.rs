//! 開いているWordの文書に、引用と文献一覧を入れる（Windows）。
//!
//! 引用はWordの「フィールド」として入れる。中に文献の情報を持たせるので、この論文がない
//! ライブラリでも番号を付け直せる。方式の理由は `docs/decisions/0021-word.md`。

use papermagi_core::{
    citation::{self, Run},
    model::Paper,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{HWND, RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER},
        System::{
            Com::{
                CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
                DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT,
                DISPPARAMS, EXCEPINFO, IDispatch,
            },
            Ole::{DISPID_PROPERTYPUT, GetActiveObject},
            Variant::VARIANT,
        },
        UI::{
            Accessibility::AccessibleObjectFromWindow,
            WindowsAndMessaging::{
                ASFW_ANY, AllowSetForegroundWindow, FindWindowExW, IsWindowVisible, OBJID_NATIVEOM,
            },
        },
    },
    core::{BSTR, GUID, HSTRING, Interface, PCWSTR, w},
};

const CITE: &str = "ADDIN PAPERMAGI_CITE";
const LIST: &str = "ADDIN PAPERMAGI_LIST";
/// 文書に書式の名前を残しておく欄。
const SETTINGS: &str = "PaperMagi";

// Wordの定数
const MAIN_TEXT: i32 = 1;
const FIELD_ADDIN: i32 = 81;
const FIELD_EMPTY: i32 = -1;
const COLLAPSE_END: i32 = 0;

type Result<T> = std::result::Result<T, String>;

/// 文書ごとの設定。ほかの端末で開いても、同じ書式で付け直せる。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub style: String,
    /// 連番を `1–3` のようにまとめる。
    pub ranges: bool,
}

pub enum Action {
    /// カーソルの位置に引用を入れる。引用の上にカーソルがあれば、そこに足す。
    Cite(Vec<Paper>),
    /// カーソルの位置に文献一覧を入れる。
    List,
    /// 番号と一覧を付け直すだけ。
    Update,
}

/// 論文と書式の取り出し方。
pub trait Source {
    /// 今の書誌情報。統合した論文は、統合先のものになる。ライブラリにない論文は含めない。
    fn papers(&self, ids: &[Uuid]) -> Vec<(Uuid, Paper)>;
    fn style(&self, id: &str) -> Result<Vec<u8>>;
}

// ---- COM ----

struct Com;

impl Com {
    fn start() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| e.message())?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct Obj(IDispatch);

impl Obj {
    fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, mut args: Vec<VARIANT>) -> Result<VARIANT> {
        // 引数は後ろから並べる決まり
        args.reverse();
        let wide = HSTRING::from(name);
        let mut id = 0;
        let mut put = DISPID_PROPERTYPUT;
        let mut params = DISPPARAMS {
            rgvarg: args.as_mut_ptr(),
            cArgs: args.len() as u32,
            ..Default::default()
        };
        if flags == DISPATCH_PROPERTYPUT {
            params.rgdispidNamedArgs = &mut put;
            params.cNamedArgs = 1;
        }
        let mut out = VARIANT::default();
        let mut info = EXCEPINFO::default();
        let result = unsafe {
            self.0
                .GetIDsOfNames(&GUID::zeroed(), &PCWSTR(wide.as_ptr()), 1, 0, &mut id)
                .and_then(|()| {
                    self.0.Invoke(
                        id,
                        &GUID::zeroed(),
                        0,
                        flags,
                        &params,
                        Some(&mut out),
                        Some(&mut info),
                        None,
                    )
                })
        };
        let detail = std::mem::take(&mut *info.bstrDescription).to_string();
        drop((
            std::mem::take(&mut *info.bstrSource),
            std::mem::take(&mut *info.bstrHelpFile),
        ));
        result.map(|()| out).map_err(|e| {
            if [RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER].contains(&e.code()) {
                tr!("word.busy").to_string()
            } else if detail.is_empty() {
                format!("{} ({name})", e.message())
            } else {
                detail
            }
        })
    }

    fn get(&self, name: &str) -> Result<VARIANT> {
        self.invoke(name, DISPATCH_PROPERTYGET, vec![])
    }

    fn int(&self, name: &str) -> Result<i32> {
        i32::try_from(&self.get(name)?).map_err(|e| e.message())
    }

    fn text(&self, name: &str) -> Result<String> {
        BSTR::try_from(&self.get(name)?)
            .map(|s| s.to_string())
            .map_err(|e| e.message())
    }

    fn obj(&self, name: &str) -> Result<Obj> {
        self.item(name, vec![])
    }

    fn item(&self, name: &str, args: Vec<VARIANT>) -> Result<Obj> {
        let v = self.invoke(name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)?;
        IDispatch::try_from(&v).map(Obj).map_err(|e| e.message())
    }

    fn set(&self, name: &str, value: impl Into<VARIANT>) -> Result<()> {
        self.invoke(name, DISPATCH_PROPERTYPUT, vec![value.into()])
            .map(|_| ())
    }

    fn call(&self, name: &str, args: Vec<VARIANT>) -> Result<()> {
        self.invoke(name, DISPATCH_METHOD, args).map(|_| ())
    }
}

/// 一番手前にあるWordの文書の窓から、Wordをたどる。
fn front() -> Option<Obj> {
    unsafe {
        let mut top = HWND::default();
        loop {
            top = FindWindowExW(None, Some(top), w!("OpusApp"), None).ok()?;
            // Wordは、使っていない控えの窓も持っている
            if !IsWindowVisible(top).as_bool() {
                continue;
            }
            // 窓の中の、本文が表示される部分
            let mut at = Some(top);
            for class in [w!("_WwF"), w!("_WwB"), w!("_WwG")] {
                at = at.and_then(|h| FindWindowExW(Some(h), None, class, None).ok());
            }
            let mut found = std::ptr::null_mut();
            if let Some(body) = at
                && AccessibleObjectFromWindow(
                    body,
                    OBJID_NATIVEOM.0 as u32,
                    &IDispatch::IID,
                    &mut found,
                )
                .is_ok()
                && !found.is_null()
                && let Ok(app) = Obj(IDispatch::from_raw(found)).obj("Application")
            {
                return Some(app);
            }
        }
    }
}

/// OSに登録されているWord。窓からたどれないときに使う。
fn registered() -> windows::core::Result<Obj> {
    unsafe {
        CLSIDFromProgID(w!("Word.Application")).and_then(|id| {
            let mut app = None;
            GetActiveObject(&id, None, &mut app)?;
            app.ok_or_else(windows::core::Error::empty)?
                .cast::<IDispatch>()
                .map(Obj)
        })
    }
}

/// 起動しているWord。
fn running() -> Result<Obj> {
    let app = match front() {
        Some(app) => app,
        None => registered().map_err(|_| tr!("word.no_document").to_string())?,
    };
    if app.obj("Documents")?.int("Count")? == 0 {
        return Err(tr!("word.no_document").into());
    }
    Ok(app)
}

/// 開いている文書に残っている設定。Wordがないときや、まだ引用していない文書では `None`。
pub fn settings() -> Option<Settings> {
    let _com = Com::start().ok()?;
    read_settings(&running().ok()?.obj("ActiveDocument").ok()?)
}

/// 開いている文書に対して行い、Wordを手前に出す。
pub fn run(
    action: Action,
    chosen: Option<Settings>,
    default: Settings,
    source: &dyn Source,
) -> Result<()> {
    let _com = Com::start()?;
    let app = running()?;
    apply(&app, action, chosen, default, source)?;
    // 手前に出せなくても、引用は済んでいる
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let _ = app.call("Activate", vec![]);
    Ok(())
}

// ---- 文書 ----

fn read_settings(doc: &Obj) -> Option<Settings> {
    let v = doc.item("Variables", vec![SETTINGS.into()]).ok()?;
    serde_json::from_str(&v.text("Value").ok()?).ok()
}

/// 終わったら、途中で失敗しても元に戻す。
struct Quiet<'a> {
    app: &'a Obj,
    doc: &'a Obj,
    tracking: bool,
}

impl<'a> Quiet<'a> {
    fn new(app: &'a Obj, doc: &'a Obj) -> Self {
        let tracking = doc.get("TrackRevisions").ok();
        let tracking = tracking.is_some_and(|v| bool::try_from(&v).unwrap_or(false));
        if tracking {
            // 番号を付け直すたびに、変更の記録が増えないようにする
            let _ = doc.set("TrackRevisions", false);
        }
        let _ = app.set("ScreenUpdating", false);
        // 1回の「元に戻す」で、全部戻るようにする
        if let Ok(u) = app.obj("UndoRecord") {
            let _ = u.call("StartCustomRecord", vec!["PaperMagi".into()]);
        }
        Self { app, doc, tracking }
    }
}

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        if let Ok(u) = self.app.obj("UndoRecord") {
            let _ = u.call("EndCustomRecord", vec![]);
        }
        let _ = self.app.set("ScreenUpdating", true);
        if self.tracking {
            let _ = self.doc.set("TrackRevisions", true);
        }
    }
}

struct Place {
    field: Obj,
    items: Vec<Value>,
}

/// 文書にある引用と文献一覧。出てくる順。
fn find(doc: &Obj) -> Result<(Vec<Place>, Vec<Obj>)> {
    let fields = doc.obj("Fields")?;
    let (mut places, mut lists) = (vec![], vec![]);
    for i in 1..=fields.int("Count")? {
        let field = fields.item("Item", vec![i.into()])?;
        if field.int("Type")? != FIELD_ADDIN {
            continue;
        }
        let code = field.obj("Code")?.text("Text")?;
        let code = code.trim();
        if let Some(data) = code.strip_prefix(CITE) {
            // 読めない引用は、消さずにそのまま残す
            if let Ok(Value::Array(items)) = serde_json::from_str(data.trim()) {
                places.push(Place { field, items });
            }
        } else if code.starts_with(LIST) {
            lists.push(field);
        }
    }
    Ok((places, lists))
}

/// フィールドの前後の位置。
fn span(field: &Obj) -> Result<(i32, i32)> {
    let start = field.obj("Code")?.int("Start")? - 1;
    Ok((start, field.obj("Result")?.int("End")? + 1))
}

fn cite_code(items: &[Value]) -> String {
    format!(" {CITE} {} ", Value::from(items.to_vec()))
}

fn add_field(doc: &Obj, selection: &Obj, code: &str) -> Result<Obj> {
    let range = selection.obj("Range")?;
    // 選んでいる文字を消さない
    range.call("Collapse", vec![COLLAPSE_END.into()])?;
    // ADDINのまま追加すると、結果を入れる場所ができない。結果のあるものを作ってから中身を替える
    let args = vec![
        VARIANT::from(range.0),
        FIELD_EMPTY.into(),
        "QUOTE \"-\"".into(),
        false.into(),
    ];
    let field = doc.obj("Fields")?.item("Add", args)?;
    field.obj("Code")?.set("Text", code)?;
    Ok(field)
}

fn id_of(item: &Value) -> &str {
    item["id"].as_str().unwrap_or_default()
}

/// フィールドの中身を、書式付きの文字にする。
fn write(field: &Obj, lines: &[Vec<Run>]) -> Result<()> {
    let text: Vec<String> = lines.iter().map(|l| citation::plain(l)).collect();
    field.obj("Result")?.set("Text", text.join("\r").as_str())?;
    let result = field.obj("Result")?;
    let font = result.obj("Font")?;
    for name in [
        "Superscript",
        "Subscript",
        "Italic",
        "Bold",
        "SmallCaps",
        "Underline",
    ] {
        font.set(name, 0)?;
    }
    // Wordの位置はUTF-16で数える
    let mut at = result.int("Start")?;
    for line in lines {
        for run in line {
            let end = at + run.text.encode_utf16().count() as i32;
            let looks = [
                ("Superscript", run.sup),
                ("Subscript", run.sub),
                ("Italic", run.italic),
                ("Bold", run.bold),
                ("SmallCaps", run.small_caps),
                ("Underline", run.underline),
            ];
            if looks.iter().any(|l| l.1) {
                let part = field.obj("Result")?;
                part.call("SetRange", vec![at.into(), end.into()])?;
                let font = part.obj("Font")?;
                for (name, _) in looks.iter().filter(|l| l.1) {
                    font.set(name, 1)?;
                }
            }
            at = end;
        }
        at += 1;
    }
    Ok(())
}

fn apply(
    app: &Obj,
    action: Action,
    chosen: Option<Settings>,
    default: Settings,
    source: &dyn Source,
) -> Result<()> {
    let doc = app.obj("ActiveDocument")?;
    let selection = app.obj("Selection")?;
    if !matches!(action, Action::Update) && selection.int("StoryType")? != MAIN_TEXT {
        // 脚注や図の枠の中は、番号の順番を決められない
        return Err(tr!("word.main_text").into());
    }
    let _quiet = Quiet::new(app, &doc);
    let mut cursor = None;
    match action {
        Action::Cite(papers) => {
            let new = citation::csl_json(&papers.iter().collect::<Vec<_>>());
            let new = new.as_array().cloned().unwrap_or_default();
            let (start, end) = (selection.int("Start")?, selection.int("End")?);
            let mut here = None;
            let (places, lists) = find(&doc)?;
            for p in places {
                let (a, b) = span(&p.field)?;
                if a <= start && end <= b {
                    here = Some(p);
                    break;
                }
            }
            for l in &lists {
                let (a, b) = span(l)?;
                if a < start && end < b {
                    return Err(tr!("word.main_text").into());
                }
            }
            cursor = Some(match here {
                Some(mut p) => {
                    for item in new {
                        if p.items.iter().all(|i| id_of(i) != id_of(&item)) {
                            p.items.push(item);
                        }
                    }
                    p.field
                        .obj("Code")?
                        .set("Text", cite_code(&p.items).as_str())?;
                    p.field
                }
                None => add_field(&doc, &selection, &cite_code(&new))?,
            });
        }
        Action::List => {
            if find(&doc)?.1.is_empty() {
                cursor = Some(add_field(&doc, &selection, &format!(" {LIST} "))?);
            }
        }
        Action::Update => {}
    }
    refresh(&doc, chosen, default, source)?;
    if let Some(field) = cursor {
        let end = span(&field)?.1;
        selection.call("SetRange", vec![end.into(), end.into()])?;
    }
    Ok(())
}

/// 番号と一覧を付け直す。
fn refresh(
    doc: &Obj,
    chosen: Option<Settings>,
    default: Settings,
    source: &dyn Source,
) -> Result<()> {
    let (mut places, lists) = find(doc)?;
    let before = read_settings(doc);
    let settings = chosen.or_else(|| before.clone()).unwrap_or(default);

    // 書誌情報を直してあれば、新しいほうを使う。ライブラリにないものは、文書に残した情報を使う
    let mut items: BTreeMap<String, Value> = BTreeMap::new();
    for item in places.iter().flat_map(|p| &p.items) {
        items.insert(id_of(item).to_owned(), item.clone());
    }
    let ids: Vec<Uuid> = items.keys().filter_map(|id| id.parse().ok()).collect();
    for (id, paper) in source.papers(&ids) {
        if let Some(item) = citation::csl_json(&[&paper]).get(0) {
            items.insert(id.to_string(), item.clone());
        }
    }
    let mut cited_items: BTreeMap<String, Value> = BTreeMap::new();
    for p in &mut places {
        let mut new: Vec<Value> = vec![];
        for item in p.items.iter().map(|i| &items[id_of(i)]) {
            // 統合して同じ論文になったものは、1つにする
            if !new.iter().any(|n| id_of(n) == id_of(item)) {
                new.push(item.clone());
                cited_items.insert(id_of(item).to_owned(), item.clone());
            }
        }
        if new != p.items {
            p.field.obj("Code")?.set("Text", cite_code(&new).as_str())?;
            p.items = new;
        }
    }

    let csl = citation::with_ranges(&source.style(&settings.style)?, settings.ranges);
    let cited: Vec<Vec<String>> = places
        .iter()
        .map(|p| p.items.iter().map(|i| id_of(i).to_owned()).collect())
        .collect();
    let all = json!(cited_items.into_values().collect::<Vec<_>>());
    let formatted = citation::format_document(&all, &cited, &csl).map_err(|e| e.to_string())?;

    // 変わったところだけ書く。書式を変えたときは、文字が同じでも上付きなどが違うので全部書く
    let restyled = before.as_ref() != Some(&settings);
    let put = |field: &Obj, lines: &[Vec<Run>]| {
        let text: Vec<String> = lines.iter().map(|l| citation::plain(l)).collect();
        if restyled || field.obj("Result")?.text("Text")? != text.join("\r") {
            write(field, lines)?;
        }
        Ok::<_, String>(())
    };
    for (p, runs) in places.iter().zip(&formatted.citations) {
        put(&p.field, std::slice::from_ref(runs))?;
    }
    let mut entries = formatted.entries;
    if entries.is_empty() {
        // 空にすると、一覧の場所が分からなくなる
        entries.push(vec![Run {
            text: " ".into(),
            ..Default::default()
        }]);
    }
    for l in &lists {
        put(l, &entries)?;
    }
    if restyled {
        let text = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
        doc.item("Variables", vec![SETTINGS.into()])?
            .set("Value", text.as_str())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use papermagi_core::model::{Author, Biblio};
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};

    struct Fixed(Vec<Paper>);

    impl Source for Fixed {
        fn papers(&self, ids: &[Uuid]) -> Vec<(Uuid, Paper)> {
            let own = self.0.iter().filter(|p| ids.contains(&p.id));
            own.map(|p| (p.id, p.clone())).collect()
        }
        fn style(&self, id: &str) -> Result<Vec<u8>> {
            Ok(citation::builtin_style(id).unwrap().to_vec())
        }
    }

    /// 重複を統合した後のライブラリ。
    struct Merged(Vec<(Uuid, Paper)>);

    impl Source for Merged {
        fn papers(&self, _: &[Uuid]) -> Vec<(Uuid, Paper)> {
            self.0.clone()
        }
        fn style(&self, id: &str) -> Result<Vec<u8>> {
            Fixed(vec![]).style(id)
        }
    }

    fn paper(n: u128) -> Paper {
        let mut p = Paper::new(Biblio {
            title: format!("題名 \"{n}\" \\ α𝛼"),
            authors: vec![Author {
                family: Some(format!("Author{n}")),
                given: Some("Ken".into()),
                literal: None,
            }],
            container_title: Some("Journal of Examples".into()),
            container_title_short: Some("J. Ex.".into()),
            volume: Some("5".into()),
            page: Some("10-12".into()),
            ..Default::default()
        });
        p.id = Uuid::from_u128(n);
        p
    }

    /// 試験の間だけ動かす、見えないWord。
    struct Own(Obj);

    impl Drop for Own {
        fn drop(&mut self) {
            let _ = self.0.call("Quit", vec![0.into()]);
        }
    }

    /// 本物のWordで試す。Wordが必要: `cargo test -p papermagi-desktop word -- --ignored`
    #[test]
    #[ignore = "Wordが必要"]
    fn numbers_a_real_document() {
        let _com = Com::start().unwrap();
        let app: IDispatch = unsafe {
            let id = CLSIDFromProgID(w!("Word.Application")).unwrap();
            CoCreateInstance(&id, None, CLSCTX_LOCAL_SERVER).unwrap()
        };
        let own = Own(Obj(app));
        let app = &own.0;
        app.set("DisplayAlerts", 0).unwrap();
        app.obj("Documents").unwrap().item("Add", vec![]).unwrap();
        let doc = app.obj("ActiveDocument").unwrap();
        let sel = app.obj("Selection").unwrap();
        let typed = |s: &str| sel.call("TypeText", vec![s.into()]).unwrap();
        let all: Vec<Paper> = (1..=5).map(paper).collect();
        let source = Fixed(all.clone());
        let nature = Settings {
            style: "nature".into(),
            ranges: true,
        };
        let go = |action, chosen: Option<Settings>| {
            apply(app, action, chosen, nature.clone(), &source).unwrap()
        };
        let cite = |n: &[usize]| Action::Cite(n.iter().map(|i| all[*i].clone()).collect());
        let shown = || -> Vec<String> {
            let places = find(&doc).unwrap().0;
            let text = |p: &Place| p.field.obj("Result").unwrap().text("Text").unwrap();
            places.iter().map(text).collect()
        };
        let list = || {
            let lists = find(&doc).unwrap().1;
            lists[0].obj("Result").unwrap().text("Text").unwrap()
        };

        typed("始め");
        go(cite(&[0]), None);
        typed("。次");
        go(cite(&[1, 2, 3]), None);
        typed("。\r");
        go(Action::List, None);
        assert_eq!(shown(), ["1", "2–4"]);
        assert_eq!(list().split('\r').count(), 4);
        assert!(list().starts_with("1. Author1, K. 題名"), "{}", list());

        // 上付きになり、続けて打つ文字は普通の大きさのまま
        let first = &find(&doc).unwrap().0[0].field;
        let font = first.obj("Result").unwrap().obj("Font").unwrap();
        assert_eq!(font.int("Superscript").unwrap(), -1);
        let next = first.obj("Result").unwrap();
        let end = span(first).unwrap().1;
        next.call("SetRange", vec![end.into(), (end + 2).into()])
            .unwrap();
        assert_eq!(next.text("Text").unwrap(), "。次");
        assert_eq!(next.obj("Font").unwrap().int("Superscript").unwrap(), 0);

        // 先頭に足すと、後ろの番号が全部ずれる
        sel.call("SetRange", vec![0.into(), 0.into()]).unwrap();
        go(cite(&[4]), None);
        assert_eq!(shown(), ["1", "2", "3–5"]);
        assert!(list().starts_with("1. Author5"));
        // 引用のすぐ後ろでは、同じ場所に足す
        go(cite(&[0, 4]), None);
        assert_eq!(shown(), ["1,2", "2", "3–5"]);

        // まとめない設定と、別の書式
        let apart = Settings {
            ranges: false,
            ..nature.clone()
        };
        go(Action::Update, Some(apart.clone()));
        assert_eq!(shown(), ["1,2", "2", "3,4,5"]);
        assert_eq!(read_settings(&doc), Some(apart));
        let ieee = Settings {
            style: "ieee".into(),
            ranges: true,
        };
        go(Action::Update, Some(ieee.clone()));
        assert_eq!(shown()[2], "[3]–[5]");
        let font = find(&doc).unwrap().0[2].field.obj("Result").unwrap();
        let font = font.obj("Font").unwrap();
        assert_eq!(font.int("Superscript").unwrap(), 0);

        // 変更の記録が有効でも、付け直しは記録しない。消したら詰める
        doc.set("TrackRevisions", false).unwrap();
        find(&doc).unwrap().0[0]
            .field
            .call("Delete", vec![])
            .unwrap();
        doc.set("TrackRevisions", true).unwrap();
        go(Action::Update, None);
        assert_eq!(shown(), ["[1]", "[2]–[4]"]);
        assert_eq!(list().split('\r').count(), 4);
        assert_eq!(doc.obj("Revisions").unwrap().int("Count").unwrap(), 0);
        assert!(bool::try_from(&doc.get("TrackRevisions").unwrap()).unwrap());

        // 1回の「元に戻す」で、番号も一覧も戻る
        doc.set("TrackRevisions", false).unwrap();
        sel.call("SetRange", vec![0.into(), 0.into()]).unwrap();
        go(cite(&[4]), None);
        assert_eq!(shown().len(), 3);
        doc.call("Undo", vec![1.into()]).unwrap();
        assert_eq!(shown(), ["[1]", "[2]–[4]"]);
        assert_eq!(list().split('\r').count(), 4);

        // 保存して開き直しても続きができる。ライブラリにない論文は、文書の情報で書く
        let dir = std::env::temp_dir().join(format!("papermagi-word-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("試験.docx");
        let name = path.to_string_lossy().into_owned();
        doc.call("SaveAs2", vec![name.as_str().into()]).unwrap();
        doc.call("Close", vec![0.into()]).unwrap();
        let documents = app.obj("Documents").unwrap();
        let doc = documents.item("Open", vec![name.as_str().into()]).unwrap();
        assert_eq!(read_settings(&doc), Some(ieee));
        apply(
            app,
            Action::Update,
            Some(nature.clone()),
            nature.clone(),
            &Fixed(vec![]),
        )
        .unwrap();
        let (places, lists) = find(&doc).unwrap();
        assert_eq!(places.len(), 2);
        let text = lists[0].obj("Result").unwrap().text("Text").unwrap();
        assert!(text.contains("α𝛼"), "{text}");

        // 1つ目と3つ目を2つ目に統合すると、同じ番号になり、1か所に2度は出ない
        let merged = Merged(vec![
            (all[0].id, all[1].clone()),
            (all[2].id, all[1].clone()),
        ]);
        apply(app, Action::Update, None, nature, &merged).unwrap();
        let (places, lists) = find(&doc).unwrap();
        let text = |f: &Obj| f.obj("Result").unwrap().text("Text").unwrap();
        let shown: Vec<_> = places.iter().map(|p| text(&p.field)).collect();
        assert_eq!(shown, ["1", "1,2"]);
        assert_eq!(text(&lists[0]).split('\r').count(), 2);
        doc.call("Close", vec![0.into()]).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
