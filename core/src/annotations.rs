//! PDFの中の注釈の読み書きと、JSONの写し（`annotations/`）との突き合わせ。
//!
//! 書き込みは**追記だけ**で行う（増分更新）。元の内容は1バイトも変えないので、壊れたり、
//! 電子署名や暗号化が外れたりしない。考え方は `docs/decisions/0009-annotations.md` を参照。

use crate::{Error, Result, model::*};
use chrono::{Duration, NaiveDateTime, SubsecRound, TimeZone, Utc};
use lopdf::{
    Dictionary, Document, Object, ObjectId, Stream, decode_text_string, dictionary,
    encryption::encrypt_object, text_string, xref::XrefType,
};
use serde_json::Map;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    panic::{AssertUnwindSafe, catch_unwind},
};
use uuid::Uuid;

/// 本文の行に付ける注釈の種類。下線なども、ハイライトと同じように一覧に出す。
const MARKUP: [&[u8]; 4] = [b"Highlight", b"Underline", b"StrikeOut", b"Squiggly"];
/// ピン（`Text` 注釈）の一辺（pt）。
pub const PIN_SIZE: f32 = 18.0;
const DEFAULT_COLOR: &str = "#FFE45C";

/// PDFから読んだ注釈。
#[derive(Clone, Debug, PartialEq)]
pub struct PdfAnnotation {
    /// 識別名（`/NM`）。付けないアプリもある。
    pub name: Option<String>,
    pub page: u32,
    pub kind: AnnotationKind,
    pub color: String,
    pub note: String,
    pub modified: Option<Timestamp>,
    pub created: Option<Timestamp>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfAnnotations {
    pub items: Vec<PdfAnnotation>,
    /// このアプリが最後に書き込んだとき、PDFにあった注釈の識別名。
    ///
    /// これがあるので、「他のアプリで消された」のか「まだPDFに書いていない」のかを、
    /// 時計に頼らずに見分けられる。
    written: BTreeSet<String>,
}

/// JSONと突き合わせた結果。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reconciled {
    /// JSONの写しを変更した（他のアプリでの変更を取り込んだ）。
    pub json_changed: bool,
    /// PDFに書き込む必要がある変更のうち、いちばん新しいものの日時。なければ `None`。
    pub pending_since: Option<Timestamp>,
    /// PDFの中の注釈（突き合わせた後の識別名と、PDFでの見た目）。
    pub in_pdf: BTreeMap<String, (AnnotationKind, String)>,
}

// ---- 読み込み ----

pub fn read(data: &[u8]) -> Result<PdfAnnotations> {
    guard(|| Ok(collect(&load(data)?).0))
}

/// 一覧に出さない注釈（手書き、文字の書き込み、返信など）。種類と位置だけを返す。
pub fn unlisted(data: &[u8]) -> Result<BTreeSet<String>> {
    guard(|| {
        let doc = load(data)?;
        let mut out = BTreeSet::new();
        for (number, page) in doc.get_pages() {
            for entry in annots(&doc, page) {
                let Ok((_, Object::Dictionary(d))) = doc.dereference(&entry) else {
                    continue;
                };
                let kind = get(&doc, d, b"Subtype").and_then(|o| o.as_name().ok());
                let kind = String::from_utf8_lossy(kind.unwrap_or_default());
                // リンクと入力欄は本文の一部。小窓は、付いている注釈のほうで数える
                if parse(&doc, d, number).is_some() || ["Link", "Widget", "Popup"].contains(&&*kind)
                {
                    continue;
                }
                let rect: Vec<i64> = numbers(&doc, d, b"Rect")
                    .iter()
                    .map(|x| x.round() as i64)
                    .collect();
                let note = text(&doc, d, b"Contents").unwrap_or_default();
                out.insert(format!("{number} {kind} {rect:?} {note}"));
            }
        }
        Ok(out)
    })
}

/// 壊れたPDFで、解析の処理がpanicしても落ちないようにする。
fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::Pdf("broken".into())))
}

fn pdf_error(e: lopdf::Error) -> Error {
    Error::Pdf(e.to_string())
}

fn load(data: &[u8]) -> Result<Document> {
    let doc = Document::load_mem(data).map_err(pdf_error)?;
    if doc.is_encrypted() {
        // 空のパスワードでは開けない
        return Err(Error::Pdf("locked".into()));
    }
    Ok(doc)
}

/// PDFの中の注釈1つの場所。
struct Place {
    page_id: ObjectId,
    /// ページの `/Annots` の中での位置。
    index: usize,
    id: Option<ObjectId>,
}

fn collect(doc: &Document) -> (PdfAnnotations, Vec<Place>) {
    let mut out = PdfAnnotations {
        items: vec![],
        written: written_names(doc),
    };
    let mut places = vec![];
    let mut names = BTreeSet::new();
    for (number, page_id) in doc.get_pages() {
        for (index, entry) in annots(doc, page_id).iter().enumerate() {
            let Ok((id, Object::Dictionary(d))) = doc.dereference(entry) else {
                continue;
            };
            let Some(mut a) = parse(doc, d, number) else {
                continue;
            };
            // 複製した注釈に同じ名前が付いていることがある。2つ目からは名前がないとみなす
            a.name = a.name.filter(|n| names.insert(n.clone()));
            out.items.push(a);
            places.push(Place { page_id, index, id });
        }
    }
    (out, places)
}

fn get<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    d.get(key)
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .map(|(_, o)| o)
}

fn annots(doc: &Document, page: ObjectId) -> Vec<Object> {
    doc.get_dictionary(page)
        .ok()
        .and_then(|p| get(doc, p, b"Annots"))
        .and_then(|a| a.as_array().ok())
        .cloned()
        .unwrap_or_default()
}

fn numbers(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<f32> {
    let Some(Object::Array(a)) = get(doc, d, key) else {
        return vec![];
    };
    a.iter()
        .filter_map(|o| doc.dereference(o).ok()?.1.as_float().ok())
        .collect()
}

fn text(doc: &Document, d: &Dictionary, key: &[u8]) -> Option<String> {
    decode_text_string(get(doc, d, key)?).ok()
}

fn bounds(points: &[f32]) -> Option<Rect> {
    let (xs, ys) = (points.iter().step_by(2), points.iter().skip(1).step_by(2));
    (points.len() >= 4).then(|| Rect {
        x0: xs.clone().copied().fold(f32::MAX, f32::min),
        y0: ys.clone().copied().fold(f32::MAX, f32::min),
        x1: xs.copied().fold(f32::MIN, f32::max),
        y1: ys.copied().fold(f32::MIN, f32::max),
    })
}

fn parse(doc: &Document, d: &Dictionary, page: u32) -> Option<PdfAnnotation> {
    let subtype = get(doc, d, b"Subtype")?.as_name().ok()?;
    // 返信は、元の注釈とは別の注釈になっている。一覧には元の注釈だけを出す
    if d.has(b"IRT") {
        return None;
    }
    let rect = bounds(&numbers(doc, d, b"Rect"))?;
    let kind = if MARKUP.contains(&subtype) {
        let quads: Vec<Rect> = numbers(doc, d, b"QuadPoints")
            .as_chunks::<8>()
            .0
            .iter()
            .filter_map(|q| bounds(q))
            .collect();
        AnnotationKind::Highlight {
            quads: if quads.is_empty() { vec![rect] } else { quads },
            text: String::new(),
        }
    } else if subtype == b"Square" {
        AnnotationKind::Area { rect }
    } else if subtype == b"Text" {
        AnnotationKind::Pin {
            x: (rect.x0 + rect.x1) / 2.0,
            y: (rect.y0 + rect.y1) / 2.0,
        }
    } else {
        return None;
    };
    Some(PdfAnnotation {
        name: text(doc, d, b"NM").filter(|n| !n.is_empty()),
        page,
        kind,
        color: hex_color(&numbers(doc, d, b"C")),
        note: text(doc, d, b"Contents")
            .unwrap_or_default()
            .replace("\r\n", "\n")
            .replace('\r', "\n"),
        modified: text(doc, d, b"M").and_then(|s| parse_date(&s)),
        created: text(doc, d, b"CreationDate").and_then(|s| parse_date(&s)),
    })
}

fn hex_color(c: &[f32]) -> String {
    let rgb = match *c {
        [g] => [g, g, g],
        [r, g, b] => [r, g, b],
        [c, m, y, k] => [c, m, y].map(|v| (1.0 - v) * (1.0 - k)),
        _ => return DEFAULT_COLOR.into(),
    };
    let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn rgb(hex: &str) -> [f32; 3] {
    let value = hex
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or(0xffe45c);
    [value >> 16, value >> 8, value].map(|v| (v & 0xff) as f32 / 255.0)
}

/// `D:20261224201500+09'00'` の形の日時。
fn parse_date(s: &str) -> Option<Timestamp> {
    let s = s.strip_prefix("D:").unwrap_or(s);
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    // 時刻を省いた形もある。足りない分は最初の日時で補う
    let base = "00000101000000";
    let full = format!("{digits}{}", base.get(digits.len()..)?);
    let local = NaiveDateTime::parse_from_str(&full, "%Y%m%d%H%M%S").ok()?;
    let zone: String = s[digits.len()..].chars().filter(|c| *c != '\'').collect();
    let offset = match zone.split_at_checked(1) {
        Some((sign @ ("+" | "-"), v)) => {
            let part = |r| v.get(r).and_then(|x: &str| x.parse::<i64>().ok());
            let minutes = part(0..2)? * 60 + part(2..4).unwrap_or(0);
            Duration::minutes(if sign == "+" { minutes } else { -minutes })
        }
        _ => Duration::zero(),
    };
    Some(Utc.from_utc_datetime(&(local - offset)))
}

fn date(t: Timestamp) -> Object {
    Object::string_literal(t.format("D:%Y%m%d%H%M%SZ").to_string())
}

/// 書き込んだ注釈の一覧。アプリ独自の情報を入れるための、PDFの標準の場所（`/PieceInfo`）に置く。
fn written_names(doc: &Document) -> BTreeSet<String> {
    let find = || {
        let mut d = doc.catalog().ok()?;
        for key in [&b"PieceInfo"[..], b"PaperMagi", b"Private"] {
            d = get(doc, d, key)?.as_dict().ok()?;
        }
        get(doc, d, b"Names")?.as_array().ok()
    };
    find()
        .into_iter()
        .flatten()
        .filter_map(|o| decode_text_string(o).ok())
        .collect()
}

// ---- 突き合わせ ----

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.1
}

pub fn same_rect(a: &Rect, b: &Rect) -> bool {
    near(a.x0, b.x0) && near(a.y0, b.y0) && near(a.x1, b.x1) && near(a.y1, b.y1)
}

/// 注釈の種類と位置が同じか。
pub fn same_place(a: &AnnotationKind, b: &AnnotationKind) -> bool {
    match (a, b) {
        (
            AnnotationKind::Highlight { quads: a, .. },
            AnnotationKind::Highlight { quads: b, .. },
        ) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_rect(a, b)),
        (AnnotationKind::Area { rect: a }, AnnotationKind::Area { rect: b }) => same_rect(a, b),
        (AnnotationKind::Pin { x, y }, AnnotationKind::Pin { x: x2, y: y2 }) => {
            near(*x, *x2) && near(*y, *y2)
        }
        _ => false,
    }
}

fn same_content(a: &Annotation, p: &PdfAnnotation) -> bool {
    a.note == p.note && a.color.eq_ignore_ascii_case(&p.color) && same_place(&a.kind, &p.kind)
}

/// PDFの注釈それぞれに対応する、JSONの注釈の識別名。
fn matches(set: &AnnotationSet, file: Uuid, pdf: &PdfAnnotations) -> Vec<Option<String>> {
    let of_file = || set.annotations.iter().filter(|a| a.file_id == file);
    let mut used: BTreeSet<&str> = pdf.items.iter().filter_map(|p| p.name.as_deref()).collect();
    pdf.items
        .iter()
        .map(|p| match &p.name {
            Some(n) => Some(n.clone()).filter(|n| of_file().any(|a| a.id == *n)),
            // 名前を付けないアプリの注釈は、位置で対応づける
            None => {
                let a = of_file().find(|a| {
                    a.deleted_at.is_none()
                        && a.page == p.page
                        && !used.contains(a.id.as_str())
                        && same_place(&a.kind, &p.kind)
                })?;
                used.insert(&a.id);
                Some(a.id.clone())
            }
        })
        .collect()
}

/// PDFとJSONを突き合わせ、他のアプリでの変更をJSONに取り込む。
///
/// - PDFにだけある → 他のアプリで付けたもの。JSONに加える
/// - 両方にあって違う → 更新日時の新しい方
/// - JSONにだけある → 以前PDFに書いていれば、他のアプリで消されたもの。そうでなければ書き込み待ち
pub fn reconcile(set: &mut AnnotationSet, file: Uuid, pdf: &PdfAnnotations) -> Reconciled {
    let mut out = Reconciled::default();
    let mut pending = |t: Timestamp| {
        out.pending_since = Some(out.pending_since.map_or(t, |p: Timestamp| p.max(t)));
    };
    let found = matches(set, file, pdf);
    for (p, id) in pdf.items.iter().zip(found) {
        let Some(id) = id else {
            let id = p
                .name
                .clone()
                // 別のPDFの注釈と名前が重なることがある（PDFを複製した場合など）
                .filter(|n| !set.annotations.iter().any(|a| a.id == *n))
                .unwrap_or_else(|| Uuid::now_v7().to_string());
            let t = p.modified.or(p.created).unwrap_or_else(now);
            out.in_pdf
                .insert(id.clone(), (p.kind.clone(), p.color.clone()));
            set.annotations.push(Annotation {
                id,
                file_id: file,
                page: p.page,
                kind: p.kind.clone(),
                color: p.color.clone(),
                note: p.note.clone(),
                storage: AnnotationStorage::Pdf,
                waiting_for: None,
                created_at: p.created.unwrap_or(t),
                updated_at: t,
                deleted_at: None,
                extra: Map::new(),
            });
            out.json_changed = true;
            continue;
        };
        let Some(a) = set
            .annotations
            .iter_mut()
            .find(|a| a.id == id && a.file_id == file)
        else {
            continue;
        };
        out.in_pdf.insert(id, (p.kind.clone(), p.color.clone()));
        // PDFの日時は秒までしかない
        let ours = a.updated_at.trunc_subsecs(0);
        let pdf_is_newer = p.modified.is_some_and(|m| m > ours);
        if a.deleted_at.is_some() {
            pending(a.updated_at);
        } else if same_content(a, p) {
            // 変わっていない
        } else if pdf_is_newer || p.modified.is_none_or(|m| m == ours) {
            // 日時を更新しないアプリもあるので、日時が同じなら、違っているPDFの方を採る
            a.note.clone_from(&p.note);
            a.color.clone_from(&p.color);
            if !same_place(&a.kind, &p.kind) {
                a.kind = p.kind.clone();
            }
            a.updated_at = p.modified.unwrap_or(ours).max(a.updated_at);
            out.json_changed = true;
        } else {
            pending(a.updated_at);
        }
    }
    for a in set
        .annotations
        .iter_mut()
        .filter(|a| a.file_id == file && a.deleted_at.is_none())
    {
        if out.in_pdf.contains_key(&a.id) {
            continue;
        }
        if pdf.written.contains(&a.id) {
            a.deleted_at = Some(now());
            a.updated_at = touch(a.updated_at);
            out.json_changed = true;
        } else {
            pending(a.updated_at);
        }
    }
    out
}

// ---- 書き込み ----

/// JSONの注釈をPDFに反映する。先に [`reconcile`] で、他のアプリでの変更を取り込んでおくこと。
/// 変えるところがなければ `None`。
///
/// 書いた結果を読み直し、注釈が揃っていて、ページの内容が変わっていないことを確かめてから返す。
pub fn write(data: &[u8], file: Uuid, set: &AnnotationSet) -> Result<Option<Vec<u8>>> {
    guard(|| {
        let Some(out) = append(data, file, set)? else {
            return Ok(None);
        };
        let check = read(&out)?;
        let mut copy = set.clone();
        let result = reconcile(&mut copy, file, &check);
        if result.pending_since.is_some()
            || result.json_changed
            || crate::pdf::content_fingerprint(&out) != crate::pdf::content_fingerprint(data)
        {
            return Err(Error::Pdf("verification failed".into()));
        }
        Ok(Some(out))
    })
}

struct Update<'a> {
    doc: &'a Document,
    objects: BTreeMap<ObjectId, Object>,
    max_id: u32,
}

impl Update<'_> {
    fn add(&mut self, object: impl Into<Object>) -> ObjectId {
        self.max_id += 1;
        let id = (self.max_id, 0);
        self.objects.insert(id, object.into());
        id
    }

    /// 書き換えるために、今の内容を取り出す。
    fn dict(&self, id: ObjectId) -> Result<Dictionary> {
        match self.objects.get(&id) {
            Some(o) => o.as_dict(),
            None => self.doc.get_dictionary(id),
        }
        .cloned()
        .map_err(pdf_error)
    }

    fn set_annots(&mut self, page: ObjectId, list: Vec<Object>) -> Result<()> {
        let mut d = self.dict(page)?;
        match d.get(b"Annots") {
            Ok(Object::Reference(id)) => {
                let id = *id;
                self.objects.insert(id, list.into());
            }
            _ => {
                d.set("Annots", list);
                self.objects.insert(page, d.into());
            }
        }
        Ok(())
    }
}

fn append(data: &[u8], file: Uuid, set: &AnnotationSet) -> Result<Option<Vec<u8>>> {
    let doc = load(data)?;
    let (pdf, places) = collect(&doc);
    let found = matches(set, file, &pdf);
    let pages = doc.get_pages();
    let mut up = Update {
        doc: &doc,
        objects: BTreeMap::new(),
        max_id: doc.max_id,
    };
    let mut lists: BTreeMap<ObjectId, Vec<Object>> = BTreeMap::new();
    let mut removed: Vec<(ObjectId, usize, Option<ObjectId>)> = vec![];
    let mut names = BTreeSet::new();
    let mut changed = false;

    for ((p, place), id) in pdf.items.iter().zip(&places).zip(found) {
        let Some(a) = id.and_then(|id| {
            let mut all = set.annotations.iter();
            all.find(|a| a.id == id && a.file_id == file)
        }) else {
            continue;
        };
        if a.deleted_at.is_some() {
            removed.push((place.page_id, place.index, place.id));
            changed = true;
            continue;
        }
        names.insert(a.id.clone());
        let same = same_content(a, p);
        if same && p.name.is_some() {
            continue;
        }
        changed |= !same;
        let list = lists
            .entry(place.page_id)
            .or_insert_with(|| annots(&doc, place.page_id));
        let mut d = match place.id {
            Some(id) => up.dict(id)?,
            None => list[place.index].as_dict().map_err(pdf_error)?.clone(),
        };
        d.set("NM", text_string(&a.id));
        if !same {
            d.set("Contents", text_string(&a.note));
            // 書式付きの写しが残っていると、古いメモを表示するアプリがある
            d.remove(b"RC");
            d.set("M", date(a.updated_at));
            if !a.color.eq_ignore_ascii_case(&p.color) || !same_place(&a.kind, &p.kind) {
                d.set("C", color_array(&a.color));
                let look = d
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .map(<[u8]>::to_vec);
                // 自分で描けない種類（下線など）は、表示するアプリに描き直してもらう
                d.remove(b"AP");
                if look.is_ok_and(|s| s != b"Underline" && s != b"StrikeOut" && s != b"Squiggly") {
                    set_look(&mut up, &mut d, a, rotation(&doc, place.page_id));
                }
            }
        }
        match place.id {
            Some(id) => {
                up.objects.insert(id, d.into());
            }
            None => list[place.index] = Object::Reference(up.add(d)),
        }
    }

    let live = |a: &&Annotation| a.file_id == file && a.deleted_at.is_none();
    for a in set.annotations.iter().filter(live) {
        if names.contains(&a.id) {
            continue;
        }
        let Some(page_id) = pages.get(&a.page).copied() else {
            continue;
        };
        let mut d = dictionary! {
            "Type" => "Annot",
            "P" => page_id,
            "NM" => text_string(&a.id),
            "Contents" => text_string(&a.note),
            "C" => color_array(&a.color),
            "M" => date(a.updated_at),
            "CreationDate" => date(a.created_at),
        };
        set_look(&mut up, &mut d, a, rotation(&doc, page_id));
        let id = up.add(d);
        lists
            .entry(page_id)
            .or_insert_with(|| annots(&doc, page_id))
            .push(id.into());
        names.insert(a.id.clone());
        changed = true;
    }
    if !changed {
        return Ok(None);
    }

    for (page, _, _) in &removed {
        lists.entry(*page).or_insert_with(|| annots(&doc, *page));
    }
    for (page, list) in &mut lists {
        let gone: Vec<_> = removed.iter().filter(|(p, _, _)| p == page).collect();
        if gone.is_empty() {
            continue;
        }
        let mut index = 0;
        list.retain(|entry| {
            let i = index;
            index += 1;
            if gone.iter().any(|(_, x, _)| *x == i) {
                return false;
            }
            // 消した注釈の吹き出しと返信も一緒に消す
            let Ok((_, Object::Dictionary(d))) = doc.dereference(entry) else {
                return true;
            };
            let parent = [&b"Parent"[..], b"IRT"]
                .iter()
                .find_map(|k| d.get(k).and_then(Object::as_reference).ok());
            parent.is_none() || !gone.iter().any(|(_, _, id)| *id == parent)
        });
    }
    for (page, list) in lists {
        up.set_annots(page, list)?;
    }
    record_names(&mut up, &names)?;
    save(data, up).map(Some)
}

fn record_names(up: &mut Update, names: &BTreeSet<String>) -> Result<()> {
    let root = up
        .doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(pdf_error)?;
    let mut catalog = up.dict(root)?;
    let mut info = get(up.doc, &catalog, b"PieceInfo")
        .and_then(|o| o.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let names: Vec<Object> = names.iter().map(|n| text_string(n)).collect();
    info.set(
        "PaperMagi",
        dictionary! {
            "LastModified" => date(now()),
            "Private" => dictionary! { "Names" => names },
        },
    );
    catalog.set("PieceInfo", info);
    up.objects.insert(root, catalog.into());
    Ok(())
}

fn color_array(hex: &str) -> Vec<Object> {
    rgb(hex).into_iter().map(Object::Real).collect()
}

fn rotation(doc: &Document, page: ObjectId) -> i64 {
    let mut id = Some(page);
    for _ in 0..32 {
        let Some(d) = id.and_then(|id| doc.get_dictionary(id).ok()) else {
            break;
        };
        if let Some(r) = get(doc, d, b"Rotate").and_then(|o| o.as_i64().ok()) {
            return r.rem_euclid(360);
        }
        id = d.get(b"Parent").and_then(Object::as_reference).ok();
    }
    0
}

/// 種類、範囲、見た目を設定する。見た目も付けておくと、どのアプリでも同じように表示される。
fn set_look(up: &mut Update, d: &mut Dictionary, a: &Annotation, rotate: i64) {
    let [r, g, b] = rgb(&a.color);
    let (rect, content, blend) = match &a.kind {
        AnnotationKind::Highlight { quads, .. } => {
            let all: Vec<f32> = quads
                .iter()
                .flat_map(|q| [q.x0, q.y0, q.x1, q.y1])
                .collect();
            let rect = bounds(&all).unwrap_or(Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
            });
            let points: Vec<Object> = quads
                .iter()
                .flat_map(|q| {
                    // 文字の向きから見て、左上・右上・左下・右下の順
                    let (bl, br) = ((q.x0, q.y0), (q.x1, q.y0));
                    let (tl, tr) = ((q.x0, q.y1), (q.x1, q.y1));
                    match rotate {
                        90 => [bl, tl, br, tr],
                        180 => [br, bl, tr, tl],
                        270 => [tr, br, tl, bl],
                        _ => [tl, tr, bl, br],
                    }
                })
                .flat_map(|(x, y)| [Object::Real(x), Object::Real(y)])
                .collect();
            d.set("Subtype", "Highlight");
            d.set("QuadPoints", points);
            d.set("F", 4);
            let mut c = format!("/G gs {r:.3} {g:.3} {b:.3} rg\n");
            for q in quads {
                c += &format!(
                    "{:.2} {:.2} {:.2} {:.2} re\n",
                    q.x0,
                    q.y0,
                    q.x1 - q.x0,
                    q.y1 - q.y0
                );
            }
            (rect, c + "f", "Multiply")
        }
        AnnotationKind::Area { rect } => {
            const LINE: f32 = 1.5;
            d.set("Subtype", "Square");
            d.set("F", 4);
            d.set("BS", dictionary! { "W" => LINE, "S" => "S" });
            let c = format!(
                "/G gs {r:.3} {g:.3} {b:.3} RG {LINE} w {:.2} {:.2} {:.2} {:.2} re S",
                rect.x0 + LINE / 2.0,
                rect.y0 + LINE / 2.0,
                rect.x1 - rect.x0 - LINE,
                rect.y1 - rect.y0 - LINE
            );
            (*rect, c, "Normal")
        }
        AnnotationKind::Pin { x, y } => {
            let h = PIN_SIZE / 2.0;
            let rect = Rect {
                x0: x - h,
                y0: y - h,
                x1: x + h,
                y1: y + h,
            };
            d.set("Subtype", "Text");
            d.set("Name", "Comment");
            // 印刷する。拡大しても大きさを変えず、ページを回しても向きを変えない
            d.set("F", 28);
            let (l, b0) = (rect.x0, rect.y0);
            let c = format!(
                "/G gs {r:.3} {g:.3} {b:.3} rg 0.2 0.2 0.2 RG 1 w {:.2} {:.2} 16 16 re B\n\
                 {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l S",
                l + 1.0,
                b0 + 1.0,
                l + 5.0,
                b0 + 12.0,
                l + 13.0,
                b0 + 12.0,
                l + 5.0,
                b0 + 9.0,
                l + 13.0,
                b0 + 9.0,
                l + 5.0,
                b0 + 6.0,
                l + 10.0,
                b0 + 6.0,
            );
            (rect, c, "Normal")
        }
    };
    let rect: Vec<Object> = [rect.x0, rect.y0, rect.x1, rect.y1]
        .map(Object::Real)
        .to_vec();
    d.set("Rect", rect.clone());
    let form = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => rect,
            "Group" => dictionary! { "S" => "Transparency" },
            "Resources" => dictionary! {
                "ExtGState" => dictionary! {
                    "G" => dictionary! { "Type" => "ExtGState", "BM" => blend, "ca" => 1, "CA" => 1 },
                },
            },
        },
        content.into_bytes(),
    );
    let form = up.add(form);
    d.set("AP", dictionary! { "N" => form });
}

/// 変更した分だけを、元のファイルの後ろに付け足す。
fn save(data: &[u8], up: Update) -> Result<Vec<u8>> {
    let doc = up.doc;
    let io = |e: std::io::Error| Error::Pdf(e.to_string());
    let mut out = data.to_vec();
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    let mut offsets: Vec<(ObjectId, usize)> = vec![];
    for (id, mut object) in up.objects {
        if let Some(state) = &doc.encryption_state {
            encrypt_object(state, id, &mut object).map_err(|e| Error::Pdf(e.to_string()))?;
        }
        offsets.push((id, out.len()));
        writeln!(out, "{} {} obj", id.0, id.1).map_err(io)?;
        put(&mut out, &object).map_err(io)?;
        out.extend(b"\nendobj\n");
    }

    let mut trailer = dictionary! { "Prev" => doc.xref_start as i64 };
    for key in [&b"Root"[..], b"Info", b"ID"] {
        if let Ok(v) = doc.trailer.get(key) {
            trailer.set(key, v.clone());
        }
    }
    if doc.encryption_state.is_some() {
        let r = encrypt_reference(data).ok_or_else(|| Error::Pdf("encryption".into()))?;
        trailer.set("Encrypt", r);
    }
    let start = out.len();
    // 参照表の形式は、元のファイルに合わせる必要がある
    match doc.reference_table.cross_reference_type {
        XrefType::CrossReferenceTable => {
            trailer.set("Size", up.max_id + 1);
            out.extend(b"xref\n");
            for ((id, generation), at) in offsets {
                write!(out, "{id} 1\n{at:010} {generation:05} n \n").map_err(io)?;
            }
            out.extend(b"trailer\n");
            put(&mut out, &trailer.into()).map_err(io)?;
        }
        XrefType::CrossReferenceStream => {
            let id = up.max_id + 1;
            offsets.push(((id, 0), start));
            let (mut index, mut table) = (vec![], vec![]);
            for ((id, generation), at) in offsets {
                index.extend([Object::from(id), Object::from(1)]);
                table.push(1);
                table.extend((at as u64).to_be_bytes());
                table.extend(generation.to_be_bytes());
            }
            trailer.set("Type", "XRef");
            trailer.set("Size", id + 1);
            trailer.set("W", vec![1.into(), 8.into(), 2.into()]);
            trailer.set("Index", index);
            writeln!(out, "{id} 0 obj").map_err(io)?;
            put(&mut out, &Stream::new(trailer, table).into()).map_err(io)?;
            out.extend(b"\nendobj");
        }
    }
    write!(out, "\nstartxref\n{start}\n%%EOF\n").map_err(io)?;
    Ok(out)
}

/// オブジェクトをPDFの書き方で出力する（lopdfは、この処理を公開していない）。
fn put(out: &mut Vec<u8>, object: &Object) -> std::io::Result<()> {
    match object {
        Object::Null => write!(out, "null"),
        Object::Boolean(b) => write!(out, "{b}"),
        Object::Integer(i) => write!(out, "{i}"),
        // 指数の書き方（1e-7など）はPDFでは使えない
        Object::Real(r) => write!(out, "{}", (f64::from(*r) * 1e5).round() / 1e5),
        Object::Name(n) => put_name(out, n),
        Object::String(s, _) => {
            out.push(b'<');
            for b in s {
                write!(out, "{b:02X}")?;
            }
            out.push(b'>');
            Ok(())
        }
        Object::Array(a) => {
            out.push(b'[');
            for o in a {
                put(out, o)?;
                out.push(b' ');
            }
            out.push(b']');
            Ok(())
        }
        Object::Dictionary(d) => put_dict(out, d),
        Object::Stream(s) => {
            let mut d = s.dict.clone();
            d.set("Length", s.content.len() as i64);
            put_dict(out, &d)?;
            out.extend(b"\nstream\n");
            out.extend(&s.content);
            out.extend(b"\nendstream");
            Ok(())
        }
        Object::Reference((id, generation)) => write!(out, "{id} {generation} R"),
    }
}

fn put_dict(out: &mut Vec<u8>, d: &Dictionary) -> std::io::Result<()> {
    out.extend(b"<<");
    for (key, value) in d.iter() {
        put_name(out, key)?;
        out.push(b' ');
        put(out, value)?;
    }
    out.extend(b">>");
    Ok(())
}

fn put_name(out: &mut Vec<u8>, name: &[u8]) -> std::io::Result<()> {
    out.push(b'/');
    for b in name {
        if b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(b) {
            out.push(*b);
        } else {
            write!(out, "#{b:02X}")?;
        }
    }
    Ok(())
}

/// 暗号化の情報への参照。解析するときに失われるので、元のデータから探す。
fn encrypt_reference(data: &[u8]) -> Option<Object> {
    let pattern = regex::bytes::Regex::new(r"/Encrypt\s+(\d+)\s+(\d+)\s+R").ok()?;
    let c = pattern.captures_iter(data).last()?;
    let number = |i| std::str::from_utf8(&c[i]).ok()?.parse::<u32>().ok();
    Some(Object::Reference((number(1)?, number(2)? as u16)))
}
