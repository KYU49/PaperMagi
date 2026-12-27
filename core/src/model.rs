//! 同期フォルダに保存するデータの型。
//!
//! どの型も知らない項目を `extra` に残して書き戻す。新しい版が追加した項目を、
//! 古い版の端末が保存時に消してしまうのを防ぐため。

use crate::pdf::sha256_hex;
use chrono::{DateTime, Duration, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

/// 同期フォルダ内のJSONの形式。互換性のない変更をしたときだけ上げる。
pub const SCHEMA_VERSION: u32 = 1;

pub type Timestamp = DateTime<Utc>;

pub fn now() -> Timestamp {
    Utc::now().trunc_subsecs(3)
}

/// 更新日時を進める。端末の時計が遅れていても、必ず前の値より新しくする。
pub fn touch(previous: Timestamp) -> Timestamp {
    now().max(previous + Duration::milliseconds(1))
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paper {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub id: Uuid,
    #[serde(default)]
    pub biblio: Biblio,
    #[serde(default)]
    pub label_ids: Vec<Uuid>,
    /// 付けたマーク（[`MarkSet`] の `id`）。順番に意味はない。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mark_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_read_later: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memo: Option<Memo>,
    #[serde(default)]
    pub files: Vec<PaperFile>,
    /// PDF以外のファイル。古い版が読めなくならないように、`files` とは分けている。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// 題名の日本語訳。今は [`TranslatedTitles`] に書く。ここにあるものは、前の版が書いたもの。
    /// 読むときは `Library::paper` で読み、[`Paper::translated_title`] を使う。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_ja: Option<Translated>,
    /// 抄録の日本語訳。読むときは [`Paper::translated_abstract`] を使う。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstract_ja: Option<Translated>,
    pub added_at: Timestamp,
    pub updated_at: Timestamp,
    /// ゴミ箱に入れた日時。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    /// 重複として統合されたとき、統合先の論文。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_into: Option<Uuid>,
    /// 似ているが重複ではないと、利用者が決めた論文。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distinct_from: Vec<Uuid>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Paper {
    pub fn new(biblio: Biblio) -> Self {
        let t = now();
        Self {
            schema_version: SCHEMA_VERSION,
            id: Uuid::now_v7(),
            biblio,
            label_ids: vec![],
            mark_ids: vec![],
            is_read_later: false,
            memo: None,
            files: vec![],
            attachments: vec![],
            title_ja: None,
            abstract_ja: None,
            added_at: t,
            updated_at: t,
            deleted_at: None,
            merged_into: None,
            distinct_from: vec![],
            extra: Map::new(),
        }
    }

    /// 論文のメモ。なければ空。
    pub fn memo(&self) -> &str {
        self.memo.as_ref().map_or("", |m| &m.text)
    }

    pub fn set_memo(&mut self, text: &str) {
        let text = text.trim();
        if text != self.memo() {
            // 消したときも、消した時刻を残す。他の端末の古いメモが戻ってこないようにするため
            let memo = self.memo.get_or_insert_with(|| Memo {
                text: String::new(),
                updated_at: now(),
                extra: Map::new(),
            });
            memo.text = text.to_owned();
            memo.updated_at = touch(memo.updated_at);
        }
    }

    /// 題名の日本語訳。訳した後に題名が変わっていれば `None`。
    pub fn translated_title(&self) -> Option<&str> {
        self.title_ja.as_ref()?.of(&self.biblio.title)
    }

    /// 抄録の日本語訳。訳した後に抄録が変わっていれば `None`。
    pub fn translated_abstract(&self) -> Option<&str> {
        self.abstract_ja
            .as_ref()?
            .of(self.biblio.abstract_text.as_deref()?)
    }

    /// 削除されていない紐付きファイル。
    pub fn active_files(&self) -> impl Iterator<Item = &PaperFile> {
        self.files.iter().filter(|f| f.deleted_at.is_none())
    }

    pub fn active_attachments(&self) -> impl Iterator<Item = &Attachment> {
        self.attachments.iter().filter(|f| f.deleted_at.is_none())
    }
}

/// ブラウザに内蔵された翻訳で訳したことを示す、訳文の `model`。
///
/// Web版で訳した仮の訳文で、デスクトップ版で開いたときに訳し直す。
pub const BROWSER_MODEL: &str = "browser";

/// 題名や抄録の訳文。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Translated {
    pub text: String,
    /// 訳した原文のSHA-256。原文が変わったら、この訳文は使わない。
    pub source_sha256: String,
    /// 翻訳に使ったモデル。
    #[serde(default)]
    pub model: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Translated {
    pub fn new(source: &str, text: &str, model: &str) -> Self {
        Self {
            text: text.to_owned(),
            source_sha256: sha256_hex(source.as_bytes()),
            model: model.to_owned(),
            extra: Map::new(),
        }
    }

    /// Web版で訳した、仮の訳文か。
    pub fn is_draft(&self) -> bool {
        self.model == BROWSER_MODEL
    }

    /// `new` に置き換えてよいか。同じ原文のきちんとした訳文を、仮の訳文では置き換えない。
    pub fn yields_to(&self, new: &Self) -> bool {
        self.is_draft() || !new.is_draft() || self.source_sha256 != new.source_sha256
    }

    /// `source` の訳文。原文が変わっていれば `None`。
    pub fn of(&self, source: &str) -> Option<&str> {
        (self.source_sha256 == sha256_hex(source.as_bytes())).then_some(&self.text)
    }
}

/// `titles.ja.json`。論文の題名の日本語訳。
///
/// 論文リストの題名はまとめて訳すので、論文ごとのJSONに入れると、訳すたびに何百ものファイルを
/// 書き直すことになる。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TranslatedTitles {
    #[serde(default)]
    pub schema_version: u32,
    /// 論文のIDごと。
    #[serde(default)]
    pub titles: BTreeMap<Uuid, Translated>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 論文全体のメモ。手で書いた文章を失わないように、論文のほかの項目とは別に日時を持ち、
/// 端末の間で別々に比べる。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Memo {
    #[serde(default)]
    pub text: String,
    pub updated_at: Timestamp,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 書誌情報。CSL-JSONに変換しやすい項目名と粒度にしている。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Biblio {
    /// CSLの種別（`article-journal` など）。
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub csl_type: Option<String>,
    pub title: String,
    pub authors: Vec<Author>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_title: Option<String>,
    /// 略誌名（`Chem. Commun.` など）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_title_short: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issued: Option<IssuedDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    /// 小文字にそろえたDOI（`10.` から始まる形）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmid: Option<String>,
    #[serde(rename = "abstract", skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// 撤回されていれば、その知らせ。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retraction: Option<Retraction>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 論文の撤回の知らせ。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Retraction {
    /// 撤回を知らせる記事のDOI。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<IssuedDate>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Biblio {
    pub fn author_names(&self) -> String {
        let names: Vec<_> = self.authors.iter().map(Author::display).collect();
        names.join(", ")
    }

    /// 「雑誌 巻(号), ページ」。
    pub fn journal_line(&self) -> String {
        let mut out = self.container_title.clone().unwrap_or_default();
        for (value, before, after) in [
            (&self.volume, " ", ""),
            (&self.issue, "(", ")"),
            (&self.page, ", ", ""),
        ] {
            if let Some(v) = value {
                out.push_str(&format!("{before}{v}{after}"));
            }
        }
        out
    }

    /// 空の項目だけを `other` で埋める。
    pub fn fill_from(&mut self, other: &Biblio) {
        fn fill<T: Clone>(a: &mut Option<T>, b: &Option<T>) {
            if a.is_none() {
                a.clone_from(b);
            }
        }
        if self.title.is_empty() {
            self.title.clone_from(&other.title);
        }
        if self.authors.is_empty() {
            self.authors.clone_from(&other.authors);
        }
        fill(&mut self.csl_type, &other.csl_type);
        fill(&mut self.container_title, &other.container_title);
        fill(
            &mut self.container_title_short,
            &other.container_title_short,
        );
        fill(&mut self.issued, &other.issued);
        fill(&mut self.volume, &other.volume);
        fill(&mut self.issue, &other.issue);
        fill(&mut self.page, &other.page);
        fill(&mut self.publisher, &other.publisher);
        fill(&mut self.doi, &other.doi);
        fill(&mut self.pmid, &other.pmid);
        fill(&mut self.abstract_text, &other.abstract_text);
        fill(&mut self.retraction, &other.retraction);
        if self.keywords.is_empty() {
            self.keywords.clone_from(&other.keywords);
        }
        for (k, v) in &other.extra {
            self.extra.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Author {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub given: Option<String>,
    /// 団体名など、姓名に分けられない名前。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal: Option<String>,
}

impl Author {
    pub fn display(&self) -> String {
        if let Some(l) = &self.literal {
            return l.clone();
        }
        [self.family.as_deref(), self.given.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IssuedDate {
    pub year: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Main,
    Supporting,
}

/// 論文に紐付くPDF。
///
/// PDFには注釈を書き込むので、内容のハッシュは変わっていく。参照には変わらない `id` を使い、
/// ハッシュは重複検知と、名前が変わったPDFを探すことにだけ使う（`docs/decisions/0003-pdf-identity.md`）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaperFile {
    pub id: Uuid,
    pub role: FileRole,
    /// 同期フォルダ内のパス。名前は書誌情報から作るので、変わることがある。
    /// 名前の変更だけが先に同期されることもあるので、読むときは `Library::locate_pdf` を通す。
    pub path: String,
    pub original_name: String,
    /// **取り込んだ時点**のSHA-256。注釈を書き込んでも更新しない。
    pub original_sha256: String,
    /// 注釈を除いたページ内容のハッシュ。注釈の書き込みでは変わらない。開けないPDFでは `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u32>,
    pub protection: Protection,
    pub added_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 論文に付けた、PDF以外のファイル（表計算など）。
///
/// 他のアプリで開いて編集できる。内容の変化は追わない。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Uuid,
    /// 同期フォルダ内のパス。追加した後は変わらない。
    pub path: String,
    pub original_name: String,
    /// 追加した時点のSHA-256。同じファイルを二重に追加しないために使う。
    pub original_sha256: String,
    pub added_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 取り込んだ時点でのPDFの保護状態。注釈の保存先を決めるのに使う。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    None,
    /// 暗号化されているが空パスワードで開ける。PDFに注釈を書ける。
    EmptyPassword,
    /// 開けない。注釈は `annotations/` のJSONにだけ保存する。
    Locked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LabelSet {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for LabelSet {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            labels: vec![],
            extra: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    /// 同じ階層での並び順。
    #[serde(default)]
    pub order: f64,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl LabelSet {
    pub fn get(&self, id: Uuid) -> Option<&Label> {
        self.labels
            .iter()
            .find(|l| l.id == id && l.deleted_at.is_none())
    }

    /// `RNA/siRNA/GalNAc` の形のパス。別々の端末での編集が統合されて循環しても止まる。
    pub fn path(&self, id: Uuid) -> Option<String> {
        let mut names = vec![];
        let mut cur = Some(id);
        while let Some(label) = cur.and_then(|id| self.get(id)) {
            names.push(label.name.as_str());
            if names.len() > self.labels.len() {
                break;
            }
            cur = label.parent_id;
        }
        names.reverse();
        (!names.is_empty()).then(|| names.join("/"))
    }

    /// パスに対応するラベルを返す。途中も含めて、なければ作る。
    pub fn ensure_path(&mut self, path: &str) -> Option<Uuid> {
        self.ensure_path_in(None, path)
    }

    /// `parent` の下で、パスに対応するラベルを返す。途中も含めて、なければ作る。
    pub fn ensure_path_in(&mut self, mut parent: Option<Uuid>, path: &str) -> Option<Uuid> {
        if path.split('/').all(|s| s.trim().is_empty()) {
            return None;
        }
        for name in path.split('/').map(str::trim).filter(|s| !s.is_empty()) {
            let found = self
                .labels
                .iter()
                .find(|l| l.deleted_at.is_none() && l.parent_id == parent && l.name == name)
                .map(|l| l.id);
            parent = Some(found.unwrap_or_else(|| {
                let order = self
                    .labels
                    .iter()
                    .filter(|l| l.parent_id == parent)
                    .map(|l| l.order + 1.0)
                    .fold(0.0, f64::max);
                let id = Uuid::now_v7();
                self.labels.push(Label {
                    id,
                    name: name.to_owned(),
                    parent_id: parent,
                    order,
                    updated_at: now(),
                    deleted_at: None,
                    extra: Map::new(),
                });
                id
            }));
        }
        parent
    }

    /// `parent` のすぐ下のラベル。並び順にする。
    pub fn children(&self, parent: Option<Uuid>) -> Vec<&Label> {
        let live = self.labels.iter().filter(|l| l.deleted_at.is_none());
        let mut out: Vec<_> = live.filter(|l| l.parent_id == parent).collect();
        out.sort_by(|a, b| {
            let order = a.order.total_cmp(&b.order);
            order.then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    /// ラベルを `parent` の下の、`before` の前に移す。`before` が `None` なら最後。
    ///
    /// 自分の下には移せない。移したら `true`。
    pub fn move_to(&mut self, id: Uuid, parent: Option<Uuid>, before: Option<Uuid>) -> bool {
        let inside = |p| p == id || self.descendants(id).contains(&p);
        if self.get(id).is_none()
            || before == Some(id)
            || parent.is_some_and(|p| self.get(p).is_none() || inside(p))
        {
            return false;
        }
        let siblings = self.children(parent).into_iter().filter(|l| l.id != id);
        let mut places: Vec<_> = siblings.map(|l| (l.id, l.order)).collect();
        let at = places.iter().position(|(l, _)| Some(*l) == before);
        let at = at.unwrap_or(places.len());
        let prev = at.checked_sub(1).map(|i| places[i].1);
        let next = places.get(at).map(|p| p.1);
        let order = match (prev, next) {
            (None, None) => 0.0,
            (Some(p), None) => p + 1.0,
            (None, Some(n)) => n - 1.0,
            (Some(p), Some(n)) => (p + n) / 2.0,
        };
        places.insert(at, (id, order));
        // ふつうは1件だけ変える。別々の端末での編集で順番が同じになっていて間に入れられない
        // ときだけ、番号を振り直す
        if prev.is_some_and(|p| p >= order) || next.is_some_and(|n| n <= order) {
            for (i, place) in places.iter_mut().enumerate() {
                place.1 = i as f64;
            }
        }
        for l in &mut self.labels {
            let Some((_, order)) = places.iter().find(|p| p.0 == l.id) else {
                continue;
            };
            if l.parent_id != parent || l.order != *order {
                (l.parent_id, l.order) = (parent, *order);
                l.updated_at = touch(l.updated_at);
            }
        }
        true
    }

    /// どこからもたどれないラベルを、一番上に出す。
    ///
    /// 1台で移している間に、もう1台で親を削除したり逆向きに移したりすると、統合した後に
    /// 親がないラベルや循環ができる。どの端末でも同じ結果になるように決める。
    pub fn repair(&mut self) {
        let mut ids: Vec<_> = self
            .labels
            .iter()
            .filter(|l| l.deleted_at.is_none())
            .collect();
        ids.sort_by_key(|l| l.id);
        let ids: Vec<_> = ids.into_iter().map(|l| l.id).collect();
        for id in ids {
            let mut cur = self.get(id).and_then(|l| l.parent_id);
            let lost = cur.is_some_and(|p| self.get(p).is_none());
            let mut steps = 0;
            while cur.is_some_and(|c| c != id) && steps <= self.labels.len() {
                cur = cur.and_then(|c| self.get(c)).and_then(|l| l.parent_id);
                steps += 1;
            }
            if (lost || cur == Some(id))
                && let Some(l) = self.labels.iter_mut().find(|l| l.id == id)
            {
                l.parent_id = None;
            }
        }
    }

    /// 子孫のラベル。別々の端末での編集が統合されて循環しても止まる。
    pub fn descendants(&self, id: Uuid) -> Vec<Uuid> {
        let mut found = vec![id];
        let mut next = 0;
        while let Some(parent) = found.get(next).copied() {
            for l in &self.labels {
                if l.deleted_at.is_none() && l.parent_id == Some(parent) && !found.contains(&l.id) {
                    found.push(l.id);
                }
            }
            next += 1;
        }
        found.split_off(1)
    }

    /// 子孫も含めて削除する。
    pub fn delete(&mut self, id: Uuid) {
        let mut ids = self.descendants(id);
        ids.push(id);
        for l in &mut self.labels {
            if l.deleted_at.is_none() && ids.contains(&l.id) {
                l.deleted_at = Some(now());
                l.updated_at = touch(l.updated_at);
            }
        }
    }
}

/// 論文に付けるマーク（星、旗など）の一覧（`marks.json`）。1つの論文にいくつでも付けられる。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarkSet {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub marks: Vec<Mark>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub id: Uuid,
    /// 利用者が付けた名前。最初から入っているマークの名前を変えていなければ `None` で、
    /// 画面の言語に合わせて [`Mark::builtin`] から表示名を決める。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 形の名前（`star` など）。知らない形は丸で表示する。
    pub shape: String,
    /// `#RRGGBB`
    pub color: String,
    #[serde(default)]
    pub order: f64,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 最初から入っているマーク（キー、形、色）。並び順がIDになるので、**順番を変えたり途中に
/// 足したりしないこと。** IDを全端末で同じにして、別々に作られたマークが重複するのを防ぐ。
const BUILTIN_MARKS: [(&str, &str, &str); 4] = [
    ("important", "star", "#C28500"),
    ("cite", "flag", "#CF3F2E"),
    ("method", "circle", "#2468CC"),
    ("check", "diamond", "#1D7F55"),
];

const fn builtin_mark_id(index: usize) -> Uuid {
    Uuid::from_u128(0x7061_7065_726d_8a67_8000_0000_0000_0001 + index as u128)
}

impl Mark {
    /// 最初から入っているマークなら、そのキー（`important` など）。
    pub fn builtin(&self) -> Option<&'static str> {
        (0..BUILTIN_MARKS.len())
            .find(|i| builtin_mark_id(*i) == self.id)
            .map(|i| BUILTIN_MARKS[i].0)
    }
}

impl Default for MarkSet {
    fn default() -> Self {
        let marks = BUILTIN_MARKS.iter().enumerate();
        Self {
            schema_version: SCHEMA_VERSION,
            marks: marks
                .map(|(i, (_, shape, color))| Mark {
                    id: builtin_mark_id(i),
                    name: None,
                    shape: (*shape).into(),
                    color: (*color).into(),
                    order: i as f64,
                    // どの端末で変更しても、必ず最初の状態より新しくなる
                    updated_at: Timestamp::UNIX_EPOCH,
                    deleted_at: None,
                    extra: Map::new(),
                })
                .collect(),
            extra: Map::new(),
        }
    }
}

impl MarkSet {
    /// 削除されていないマーク。表示順。
    pub fn active(&self) -> Vec<&Mark> {
        let mut out: Vec<_> = self
            .marks
            .iter()
            .filter(|m| m.deleted_at.is_none())
            .collect();
        out.sort_by(|a, b| a.order.total_cmp(&b.order).then(a.id.cmp(&b.id)));
        out
    }

    pub fn add(&mut self, name: &str, shape: &str, color: &str) -> Uuid {
        let order = self.marks.iter().map(|m| m.order + 1.0).fold(0.0, f64::max);
        let id = Uuid::now_v7();
        self.marks.push(Mark {
            id,
            name: Some(name.into()),
            shape: shape.into(),
            color: color.into(),
            order,
            updated_at: now(),
            deleted_at: None,
            extra: Map::new(),
        });
        id
    }

    /// 内容を変え、変わったときだけ更新日時を進める。
    pub fn edit(&mut self, id: Uuid, f: impl FnOnce(&mut Mark)) {
        if let Some(m) = self.marks.iter_mut().find(|m| m.id == id) {
            let before = m.clone();
            f(m);
            if *m != before {
                m.updated_at = touch(before.updated_at);
            }
        }
    }
}

/// 1論文分の注釈。
///
/// 書き込めるPDFでは、注釈はPDF自体にも標準アノテーションとして保存し、`Annotation::id` を
/// PDF側の `/NM`（注釈の識別名）に入れて対応づける。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotationSet {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub paper_id: Uuid,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl AnnotationSet {
    pub fn new(paper_id: Uuid) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            paper_id,
            annotations: vec![],
            extra: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    /// PDFの `/NM` と同じ値。他のアプリが作った注釈はUUIDとは限らないので文字列にしている。
    pub id: String,
    pub file_id: Uuid,
    /// 1から始まるページ番号。
    pub page: u32,
    pub kind: AnnotationKind,
    /// `#RRGGBB`
    pub color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub storage: AnnotationStorage,
    /// 付いていたPDFがないまま取り込んだ注釈の、そのPDFのSHA-1。PDFが追加されたら、`file_id` を
    /// そのPDFに変えて `None` にする。それまでの `file_id` は、同じPDFの注釈をまとめるためだけの値。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Annotation {
    /// 付ける先のPDFがまだない。
    pub fn is_waiting(&self) -> bool {
        self.waiting_for.is_some() && self.deleted_at.is_none()
    }
}

/// 座標はすべてPDFの座標系（単位はpt、左下が原点）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnnotationKind {
    Highlight { quads: Vec<Rect>, text: String },
    Area { rect: Rect },
    Pin { x: f32, y: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStorage {
    /// PDF自体に書き込み済み。JSONは検索と一覧のための写し。
    Pdf,
    /// PDFに書き込めないので、JSONにだけある。
    Overlay,
}

/// 端末ごとの閲覧状態（`state/<device_id>/<paper_id>.json`）。
///
/// 読むだけで書誌のJSONが書き換わって同期の競合が増えるのを避けるため、分けている。
/// 各端末は自分のフォルダにだけ書くので、競合しない。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadingState {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub paper_id: Uuid,
    pub last_read_at: Timestamp,
    #[serde(default)]
    pub positions: Vec<ReadingPosition>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub file_id: Uuid,
    pub page: u32,
    pub y: f32,
    pub zoom: f32,
    pub updated_at: Timestamp,
}

/// 全端末で共有する設定（`settings.json`）。
///
/// PDFの名前の書式を端末ごとに変えられると、端末どうしで名前を付け替え合うので、同期する。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedSettings {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub pdf_filename_template: String,
    pub updated_at: Timestamp,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 同期フォルダそのものの情報（`library.json`）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryInfo {
    pub schema_version: u32,
    pub library_id: Uuid,
    pub created_at: Timestamp,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
