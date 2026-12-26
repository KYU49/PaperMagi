//! 端末ローカルのSQLiteキャッシュ。一覧・並べ替え・検索を速くするためだけに使う。
//!
//! **ここにしかないデータを置かないこと。** すべて同期フォルダから作り直せる必要がある。
//! 同期フォルダにDBを置かないのは、同期サービス越しに複数端末から開くと壊れるため。

use crate::{
    Error, Result, cited::Citation, model::*, pdf::sha256_hex, storage::FileMeta, storage::RelPath,
    sync::KnownFiles, text_index,
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, params, params_from_iter, types::Value as Sql,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

/// テーブル定義か、書誌・メモ・ラベルなどの入れ方を変えたら上げる。使える内容は引き継ぎ、本文のほかを
/// 読み直す（[`Cache::upgrade`]）。本文の入れ方を変えたら `INDEX_VERSION` を上げ、本文も読み直す。
const CACHE_VERSION: u32 = 9;

/// 外部のAIエージェントも読むので、変更したら `agents_md` の説明も直す。
pub const SCHEMA: &str = "
CREATE TABLE synced_files (path TEXT PRIMARY KEY, revision TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE papers (
  rowid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL, authors TEXT NOT NULL, year INTEGER, container_title TEXT,
  doi TEXT, pmid TEXT, abstract TEXT, keywords TEXT NOT NULL, memo TEXT NOT NULL,
  is_read_later INTEGER NOT NULL, has_pdf INTEGER NOT NULL,
  added_at TEXT NOT NULL, updated_at TEXT NOT NULL, deleted_at TEXT, last_read_at TEXT,
  is_retracted INTEGER NOT NULL, title_key TEXT NOT NULL, title_ja TEXT
);
CREATE INDEX papers_doi ON papers(doi);
CREATE INDEX papers_pmid ON papers(pmid);
CREATE INDEX papers_title_key ON papers(title_key);
CREATE TABLE distinct_papers (paper_id TEXT NOT NULL, other_id TEXT NOT NULL, PRIMARY KEY (paper_id, other_id)) WITHOUT ROWID;
CREATE TABLE labels (id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, path TEXT NOT NULL, sort_order REAL NOT NULL);
CREATE TABLE paper_labels (paper_id TEXT NOT NULL, label_id TEXT NOT NULL, PRIMARY KEY (paper_id, label_id)) WITHOUT ROWID;
CREATE INDEX paper_labels_label ON paper_labels(label_id);
CREATE TABLE titles_ja (paper_id TEXT PRIMARY KEY, text TEXT NOT NULL, source_sha256 TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE marks (id TEXT PRIMARY KEY, name TEXT NOT NULL, sort_order REAL NOT NULL);
CREATE TABLE paper_marks (paper_id TEXT NOT NULL, mark_id TEXT NOT NULL, PRIMARY KEY (paper_id, mark_id)) WITHOUT ROWID;
CREATE INDEX paper_marks_mark ON paper_marks(mark_id);
CREATE TABLE files (
  id TEXT NOT NULL, paper_id TEXT NOT NULL, role TEXT NOT NULL, path TEXT NOT NULL,
  original_sha256 TEXT NOT NULL, content_fingerprint TEXT, PRIMARY KEY (id, paper_id)
);
CREATE INDEX files_paper ON files(paper_id);
CREATE INDEX files_hash ON files(original_sha256);
CREATE INDEX files_fingerprint ON files(content_fingerprint);
CREATE TABLE retraction_checks (doi TEXT PRIMARY KEY, checked_at TEXT NOT NULL) WITHOUT ROWID;
CREATE VIRTUAL TABLE meta_fts USING fts5(title, authors, container_title, abstract, keywords, memo, content='', contentless_delete=1);
CREATE VIRTUAL TABLE notes_fts USING fts5(notes, content='', contentless_delete=1);
CREATE VIRTUAL TABLE body_fts USING fts5(body, content='', contentless_delete=1);
";

const OTHER_VERSION: &str = "schema version";

fn version() -> u32 {
    CACHE_VERSION * 1000 + text_index::INDEX_VERSION
}

pub struct Cache {
    db: Connection,
}

/// データベースの中の定義（名前と、作るときのSQL）。
#[derive(Default)]
struct Definitions {
    tables: BTreeMap<String, String>,
    /// 検索用の表。
    searches: BTreeMap<String, String>,
    indexes: BTreeMap<String, String>,
}

impl Definitions {
    fn of(db: &Connection) -> Result<Self> {
        let mut out = Self::default();
        let mut s = db.prepare(
            "SELECT type, name, sql FROM sqlite_master
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'",
        )?;
        let rows = s.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?))
        })?;
        for row in rows {
            let (kind, name, sql) = row?;
            let list = match kind.as_str() {
                "index" => &mut out.indexes,
                _ if sql.starts_with("CREATE VIRTUAL") => &mut out.searches,
                _ => &mut out.tables,
            };
            list.insert(name, sql);
        }
        // 検索用の表の中身を入れる表は、検索用の表と一緒に作られ、一緒に消える
        let inner = |name: &str| {
            let mut all = out.searches.keys();
            all.any(|s| {
                name.strip_prefix(s.as_str())
                    .is_some_and(|r| r.starts_with('_'))
            })
        };
        out.tables.retain(|name, _| !inner(name));
        Ok(out)
    }
}

/// 「最近追加した」に入れる日数。
const RECENT_DAYS: i64 = 14;

/// 撤回されていないかを、もう一度調べるまでの日数。
const RETRACTION_DAYS: i64 = 7;

/// 左ペインで選べる範囲。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Scope {
    #[default]
    All,
    ReadLater,
    /// 直近の [`RECENT_DAYS`] 日に追加された論文。
    RecentlyAdded,
    RecentlyRead,
    Unsorted,
    MetadataOnly,
    /// 撤回された論文。
    Retracted,
    /// 同じ論文が、ほかにも登録されていそうなもの。
    Duplicates,
    Trash,
    /// 子孫のラベルが付いた論文も含む。
    Label(Uuid),
    Mark(Uuid),
}

/// 分類ごとの論文の数。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub all: usize,
    pub read_later: usize,
    pub recently_added: usize,
    pub recently_read: usize,
    pub unsorted: usize,
    pub metadata_only: usize,
    pub retracted: usize,
    pub duplicates: usize,
    pub trash: usize,
    /// 子孫のラベルが付いた論文も含む。1件もないラベルは入らない。
    pub labels: HashMap<Uuid, usize>,
    /// ラベルの並べ替えに使う日時。`labels` と同じ論文から求める。
    #[serde(skip)]
    pub label_dates: HashMap<Uuid, LabelDates>,
    pub marks: HashMap<Uuid, usize>,
}

/// ラベルが付いた論文のうち、一番新しい日時。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelDates {
    pub read: Option<String>,
    pub edited: String,
    pub added: String,
}

/// 左の欄でのラベルの並び順。日時は新しい順。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelSort {
    /// 利用者が並べた順。
    #[default]
    Manual,
    Name,
    LastRead,
    LastEdited,
    LastAdded,
}

impl Counts {
    /// `labels` を並べ替える。日時が同じか、分からなければ、元の順のままにする。
    pub fn sort_labels(&self, labels: &mut [&Label], sort: LabelSort) {
        let date = |l: &Label| {
            let d = self.label_dates.get(&l.id)?;
            match sort {
                LabelSort::LastRead => d.read.as_deref(),
                LabelSort::LastEdited => Some(d.edited.as_str()),
                _ => Some(d.added.as_str()),
            }
        };
        match sort {
            LabelSort::Manual => {}
            LabelSort::Name => labels.sort_by_cached_key(|l| l.name.to_lowercase()),
            _ => labels.sort_by(|a, b| date(b).cmp(&date(a))),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    #[default]
    AddedAt,
    Title,
    Authors,
    Year,
    ContainerTitle,
    LastReadAt,
    /// 検索語によく合う順。`ascending` は見ない。検索語がなければ追加した順。
    Relevance,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    pub scope: Scope,
    pub search: String,
    pub sort: SortKey,
    pub ascending: bool,
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PaperRow {
    pub id: Uuid,
    pub title: String,
    /// 題名の日本語訳。
    pub title_ja: Option<String>,
    pub authors: String,
    pub year: Option<i32>,
    pub container_title: Option<String>,
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub mark_ids: Vec<Uuid>,
    pub is_read_later: bool,
    pub has_pdf: bool,
    pub is_retracted: bool,
    pub added_at: String,
    pub last_read_at: Option<String>,
}

fn ts(t: Timestamp) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

impl Cache {
    /// 開く。版が違えば、使える内容を引き継ぐ。SQLiteとして開けなければ、捨てて空から作り直す。
    ///
    /// 全体の検査（`PRAGMA quick_check`）は、5,000件で約2秒かかるので起動時には行わない。
    /// 使用中に [`Error::Cache`] が出たら、ファイルを消して開き直せば復旧する。
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::Io {
                path: dir.display().to_string(),
                message: e.to_string(),
            })?;
        }
        match Self::connect(path).and_then(Self::init) {
            Ok(cache) => return Ok(cache),
            Err(Error::Cache(e)) if e == OTHER_VERSION => {
                // 引き継げないとき、他のプロセス（MCPサーバー）が開いていると、Windowsでは
                // ファイルを消せない。中身だけを消す
                let kept = Self::connect(path).and_then(Self::upgrade);
                if let Ok(c) = kept.or_else(|_| Self::connect(path).and_then(Self::reset)) {
                    return Ok(c);
                }
            }
            Err(_) => {}
        }
        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
        Self::connect(path).and_then(Self::init)
    }

    /// アプリと同時に使うために開く。版が違っても、アプリが使っているので作り直さない。
    pub fn open_shared(path: &Path) -> Result<Self> {
        if path.exists() {
            Self::connect(path).and_then(Self::init)
        } else {
            Self::open(path)
        }
    }

    /// ブラウザの保存領域に開く。`std::fs` がないので、版が違うときは中身だけを消す。
    /// 保存先（VFS）は、呼ぶ側が先に用意する。
    #[cfg(target_arch = "wasm32")]
    pub fn open_in_browser(name: &str) -> Result<Self> {
        let connect = || Self::connect(Path::new(name));
        connect()
            .and_then(Self::init)
            .or_else(|_| connect().and_then(Self::upgrade))
            .or_else(|_| connect().and_then(Self::reset))
    }

    /// 読むだけの、もう1つの接続。書き込みの途中でも待たずに読める。メモリの中のものと、
    /// ブラウザでは作れない。
    pub fn reader(&self) -> Option<Self> {
        let path = self.db.path().filter(|p| !p.is_empty())?;
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        db.busy_timeout(std::time::Duration::from_secs(5)).ok()?;
        Some(Self { db })
    }

    /// 古い版の内容を、新しいテーブルに移す。
    ///
    /// すべて捨てると、読み直すまで一覧が空になる。本文は大きいので、読み直すのにも時間がかかる。
    /// 移した内容は古いか足りないかもしれないので、ファイルを「変わった」ことにして、次の同期で読み直す。
    fn upgrade(db: Connection) -> Result<Self> {
        let model = Connection::open_in_memory()?;
        model.execute_batch(SCHEMA)?;
        let (old, new) = (Definitions::of(&db)?, Definitions::of(&model)?);
        let found: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let same_index = found % 1000 == text_index::INDEX_VERSION;
        let mut cache = Self { db };
        cache.transaction(|c| {
            for name in old.indexes.keys() {
                c.db.execute_batch(&format!("DROP INDEX {name}"))?;
            }
            for (name, sql) in &new.tables {
                match old.tables.get(name) {
                    Some(o) if o == sql => {}
                    Some(_) => c.move_table(name, sql)?,
                    None => c.db.execute_batch(sql)?,
                }
            }
            if !old.tables.contains_key("marks") {
                c.set_marks(&MarkSet::default())?;
            }
            for name in old.tables.keys().filter(|n| !new.tables.contains_key(*n)) {
                c.db.execute_batch(&format!("DROP TABLE {name}"))?;
            }
            let mut keep_bodies = false;
            for (name, sql) in &new.searches {
                let kept = same_index && old.searches.get(name) == Some(sql);
                if !kept {
                    c.db.execute_batch(&format!("DROP TABLE IF EXISTS {name}; {sql}"))?;
                }
                keep_bodies |= kept && name == "body_fts";
            }
            for sql in new.indexes.values() {
                c.db.execute_batch(sql)?;
            }
            // 行は残す。消すと、なくなったファイルに気づけない
            c.db.execute(
                "UPDATE synced_files SET revision = '' WHERE NOT (?1 AND path LIKE 'texts/%')",
                [keep_bodies],
            )?;
            c.db.pragma_update(None, "user_version", version())?;
            Ok(())
        })?;
        Ok(cache)
    }

    /// テーブルを作り直し、前と同じ名前の列の内容を移す。
    fn move_table(&self, name: &str, sql: &str) -> Result<()> {
        self.db.execute_batch(&format!(
            "DROP TABLE IF EXISTS old_table; ALTER TABLE {name} RENAME TO old_table; {sql};"
        ))?;
        let columns = |table: &str| -> Result<Vec<(String, String, bool)>> {
            let mut s = self
                .db
                .prepare("SELECT name, type, \"notnull\" FROM pragma_table_info(?1)")?;
            let rows = s.query_map([table], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let old = columns("old_table")?;
        let (mut names, mut values) = (vec![], vec![]);
        for (column, kind, required) in columns(name)? {
            let empty = if kind == "TEXT" { "''" } else { "0" };
            let value = match old.iter().any(|(o, ..)| *o == column) {
                true if required => format!("coalesce({column}, {empty})"),
                true => column.clone(),
                false if required => empty.to_owned(),
                false => continue,
            };
            names.push(column);
            values.push(value);
        }
        self.db.execute_batch(&format!(
            "INSERT OR IGNORE INTO {name} ({}) SELECT {} FROM old_table; DROP TABLE old_table;",
            names.join(", "),
            values.join(", ")
        ))?;
        Ok(())
    }

    fn reset(db: Connection) -> Result<Self> {
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_RESET_DATABASE as RESET;
        db.set_db_config(RESET, true)?;
        let result = db.execute_batch("VACUUM");
        db.set_db_config(RESET, false)?;
        result?;
        Self::init(db)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn connect(path: &Path) -> Result<Connection> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // 壊れても作り直せるので、耐久性より速さを優先する
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(db)
    }

    fn init(db: Connection) -> Result<Self> {
        let version = version();
        let found: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found == 0 {
            db.execute_batch(&format!(
                "BEGIN; {SCHEMA} PRAGMA user_version = {version}; COMMIT;"
            ))?;
            // `marks.json` は変更するまで作られないので、最初のマークはここで入れる
            let cache = Self { db };
            cache.set_marks(&MarkSet::default())?;
            return Ok(cache);
        } else if found != version {
            return Err(Error::Cache(OTHER_VERSION.into()));
        }
        Ok(Self { db })
    }

    /// 複数の更新を1つのトランザクションにまとめる。
    pub fn transaction<T>(&mut self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let result = f(self);
        self.db
            .execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
        result
    }

    pub fn known_files(&self) -> Result<KnownFiles> {
        let mut s = self.db.prepare("SELECT path, revision FROM synced_files")?;
        let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        let mut out = KnownFiles::new();
        for row in rows {
            let (path, revision) = row?;
            out.insert(RelPath::new(path)?, revision);
        }
        Ok(out)
    }

    pub fn revision(&self, path: &RelPath) -> Result<Option<String>> {
        let sql = "SELECT revision FROM synced_files WHERE path = ?1";
        let mut s = self.db.prepare_cached(sql)?;
        Ok(s.query_row([path.as_str()], |r| r.get(0)).optional()?)
    }

    pub fn mark_synced(&self, file: &FileMeta) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO synced_files VALUES (?1, ?2)",
            params![file.path.as_str(), file.revision],
        )?;
        Ok(())
    }

    pub fn forget_file(&self, path: &RelPath) -> Result<()> {
        self.db
            .execute("DELETE FROM synced_files WHERE path = ?1", [path.as_str()])?;
        Ok(())
    }

    /// 論文に関係するファイルを、すべて「未取り込み」に戻す。
    pub fn forget_paper_files(&self, id: Uuid) -> Result<()> {
        self.db.execute(
            "DELETE FROM synced_files WHERE instr(path, ?1) > 0",
            [id.to_string()],
        )?;
        Ok(())
    }

    fn rowid(&self, id: Uuid) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT rowid FROM papers WHERE id = ?1")?
            .query_row([id.to_string()], |r| r.get(0))
            .optional()?)
    }

    pub fn upsert_paper(&self, p: &Paper) -> Result<()> {
        let id = p.id.to_string();
        let b = &p.biblio;
        let authors = b
            .authors
            .iter()
            .map(Author::display)
            .collect::<Vec<_>>()
            .join(", ");
        let keywords = b.keywords.join("; ");
        let title_ja = self.translated_title(p)?;
        self.db
            .prepare_cached(
                "INSERT INTO papers (id, title, authors, year, container_title, doi, pmid, abstract,
                   is_read_later, has_pdf, added_at, updated_at, deleted_at, keywords, memo, is_retracted, title_key, title_ja)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
                 ON CONFLICT(id) DO UPDATE SET title=?2, authors=?3, year=?4, container_title=?5, doi=?6,
                   pmid=?7, abstract=?8, is_read_later=?9, has_pdf=?10, added_at=?11,
                   updated_at=?12, deleted_at=?13, keywords=?14, memo=?15,
                   is_retracted=?16, title_key=?17, title_ja=?18",
            )?
            .execute(params![
                id,
                b.title,
                authors,
                b.issued.map(|d| d.year),
                b.container_title,
                b.doi,
                b.pmid,
                b.abstract_text,
                p.is_read_later,
                p.active_files().next().is_some(),
                ts(p.added_at),
                ts(p.updated_at),
                p.deleted_at.map(ts),
                keywords,
                p.memo(),
                b.retraction.is_some(),
                title_key(&b.title),
                title_ja,
            ])?;
        for (table, ids) in [
            ("paper_labels", &p.label_ids),
            ("paper_marks", &p.mark_ids),
            ("distinct_papers", &p.distinct_from),
        ] {
            self.db
                .execute(&format!("DELETE FROM {table} WHERE paper_id = ?1"), [&id])?;
            for x in ids {
                self.db.execute(
                    &format!("INSERT OR IGNORE INTO {table} VALUES (?1, ?2)"),
                    params![id, x.to_string()],
                )?;
            }
        }
        self.db
            .execute("DELETE FROM files WHERE paper_id = ?1", [&id])?;
        for f in p.active_files() {
            let role = match f.role {
                FileRole::Main => "main",
                FileRole::Supporting => "supporting",
            };
            self.db.execute(
                "INSERT OR REPLACE INTO files VALUES (?1,?2,?3,?4,?5,?6)",
                params![
                    f.id.to_string(),
                    id,
                    role,
                    f.path,
                    f.original_sha256,
                    f.content_fingerprint
                ],
            )?;
        }
        let row = self.rowid(p.id)?;
        // 略誌名でも検索できるようにする
        let journal = [&b.container_title, &b.container_title_short]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        // 訳文の言葉でも検索できるようにする
        let with = |text: &str, ja: Option<&str>| {
            text_index::index_text(&[text, ja.unwrap_or_default()].join("\n"))
        };
        self.db
            .execute("DELETE FROM meta_fts WHERE rowid = ?1", [row])?;
        self.db
            .prepare_cached(
                "INSERT INTO meta_fts (rowid, title, authors, container_title, abstract, keywords, memo)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?
            .execute(params![
                row,
                with(&b.title, title_ja.as_deref()),
                text_index::index_text(&authors),
                text_index::index_text(&journal),
                with(
                    b.abstract_text.as_deref().unwrap_or_default(),
                    p.translated_abstract()
                ),
                text_index::index_text(&keywords),
                text_index::index_text(p.memo()),
            ])?;
        Ok(())
    }

    /// 論文がまだ取り込まれていなければ `false`。呼び出し側は、次の同期で取り込み直す。
    pub fn set_body(&self, id: Uuid, body: &str) -> Result<bool> {
        self.set_fts("body_fts", "body", id, body)
    }

    pub fn set_notes(&self, id: Uuid, notes: &str) -> Result<bool> {
        self.set_fts("notes_fts", "notes", id, notes)
    }

    fn set_fts(&self, table: &str, column: &str, id: Uuid, text: &str) -> Result<bool> {
        let Some(row) = self.rowid(id)? else {
            return Ok(false);
        };
        // 他のプロセスも同じ行を更新することがあるので、1つの文で置き換える
        self.db.execute(
            &format!("INSERT OR REPLACE INTO {table} (rowid, {column}) VALUES (?1, ?2)"),
            params![row, text_index::index_text(text)],
        )?;
        Ok(true)
    }

    pub fn set_last_read(&self, id: Uuid, at: Option<Timestamp>) -> Result<bool> {
        let n = self.db.execute(
            "UPDATE papers SET last_read_at = ?2 WHERE id = ?1",
            params![id.to_string(), at.map(ts)],
        )?;
        Ok(n > 0)
    }

    pub fn remove_paper(&self, id: Uuid) -> Result<()> {
        if let Some(row) = self.rowid(id)? {
            for t in ["meta_fts", "notes_fts", "body_fts"] {
                self.db
                    .execute(&format!("DELETE FROM {t} WHERE rowid = ?1"), [row])?;
            }
        }
        let id = id.to_string();
        for t in ["paper_labels", "paper_marks", "files"] {
            self.db
                .execute(&format!("DELETE FROM {t} WHERE paper_id = ?1"), [&id])?;
        }
        self.db.execute("DELETE FROM papers WHERE id = ?1", [&id])?;
        Ok(())
    }

    /// 題名の訳文。原文が変わっていれば `None`。
    pub fn translated_title(&self, p: &Paper) -> Result<Option<String>> {
        let saved: Option<(String, String)> = self
            .db
            .prepare_cached("SELECT text, source_sha256 FROM titles_ja WHERE paper_id = ?1")?
            .query_row([p.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        Ok(saved
            .filter(|(_, source)| *source == sha256_hex(p.biblio.title.as_bytes()))
            .map(|(text, _)| text)
            .or_else(|| p.translated_title().map(str::to_owned)))
    }

    /// 題名の訳文を入れ替え、変わった論文を返す。論文の行には、[`Self::upsert_paper`] で反映する。
    pub fn set_titles(&self, set: &TranslatedTitles) -> Result<BTreeSet<Uuid>> {
        let mut old: HashMap<String, (String, String)> = HashMap::new();
        let mut s = self.db.prepare("SELECT * FROM titles_ja")?;
        for row in s.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
            let (id, title) = row?;
            old.insert(id, title);
        }
        let mut changed = BTreeSet::new();
        for (id, t) in &set.titles {
            let key = id.to_string();
            if old
                .remove(&key)
                .is_some_and(|o| o.0 == t.text && o.1 == t.source_sha256)
            {
                continue;
            }
            self.db.execute(
                "INSERT OR REPLACE INTO titles_ja VALUES (?1,?2,?3)",
                [&key, &t.text, &t.source_sha256],
            )?;
            changed.insert(*id);
        }
        for key in old.keys() {
            self.db
                .execute("DELETE FROM titles_ja WHERE paper_id = ?1", [key])?;
            changed.extend(Uuid::try_parse(key).ok());
        }
        Ok(changed)
    }

    pub fn set_labels(&self, set: &LabelSet) -> Result<()> {
        self.db.execute("DELETE FROM labels", [])?;
        for l in set.labels.iter().filter(|l| l.deleted_at.is_none()) {
            self.db.execute(
                "INSERT OR REPLACE INTO labels VALUES (?1,?2,?3,?4,?5)",
                params![
                    l.id.to_string(),
                    l.name,
                    l.parent_id.map(|p| p.to_string()),
                    set.path(l.id),
                    l.order
                ],
            )?;
        }
        Ok(())
    }

    pub fn set_marks(&self, set: &MarkSet) -> Result<()> {
        self.db.execute("DELETE FROM marks", [])?;
        for m in set.active() {
            let name = m.name.as_deref().or(m.builtin()).unwrap_or_default();
            self.db.execute(
                "INSERT OR REPLACE INTO marks VALUES (?1,?2,?3)",
                params![m.id.to_string(), name, m.order],
            )?;
        }
        Ok(())
    }

    /// DOI / PMID / 取り込み時のハッシュ / 注釈を除いた内容、のどれかが一致する論文。ゴミ箱の中も含む。
    pub fn find_duplicates(
        &self,
        biblio: &Biblio,
        sha256: Option<&str>,
        fingerprint: Option<&str>,
    ) -> Result<Vec<(Uuid, DuplicateReason)>> {
        let mut out: Vec<(Uuid, DuplicateReason)> = vec![];
        for (sql, key, reason) in [
            (
                "SELECT id FROM papers WHERE doi = ?1",
                biblio.doi.as_deref(),
                DuplicateReason::Doi,
            ),
            (
                "SELECT id FROM papers WHERE pmid = ?1",
                biblio.pmid.as_deref(),
                DuplicateReason::Pmid,
            ),
            (
                "SELECT paper_id FROM files WHERE original_sha256 = ?1",
                sha256,
                DuplicateReason::SameFile,
            ),
            (
                "SELECT paper_id FROM files WHERE content_fingerprint = ?1",
                fingerprint,
                DuplicateReason::SameContent,
            ),
        ] {
            let Some(key) = key else { continue };
            let mut s = self.db.prepare_cached(sql)?;
            for id in s.query_map([key], |r| r.get::<_, String>(0))? {
                let id = parse_id(&id?)?;
                if !out.contains(&(id, reason)) {
                    out.push((id, reason));
                }
            }
        }
        Ok(out)
    }

    /// 引用文献が指しているかもしれない論文。ゴミ箱の中は含まない。
    pub(crate) fn cited_candidates(&self, citation: &Citation) -> Result<Vec<Uuid>> {
        let mut s = self.db.prepare_cached(
            "SELECT id, title, year, doi, authors FROM papers WHERE deleted_at IS NULL",
        )?;
        let mut rows = s.query([])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let title: String = r.get(1)?;
            let doi: Option<String> = r.get(3)?;
            if citation.maybe(&title, &r.get::<_, String>(4)?, r.get(2)?, doi.as_deref()) {
                out.push(parse_id(&r.get::<_, String>(0)?)?);
            }
        }
        Ok(out)
    }

    /// 撤回されていないかを、しばらく調べていないDOI。
    pub fn unchecked_dois(&self, limit: usize) -> Result<Vec<String>> {
        let since = ts(now() - chrono::Duration::days(RETRACTION_DAYS));
        let mut s = self.db.prepare_cached(
            "SELECT DISTINCT doi FROM papers WHERE doi IS NOT NULL AND deleted_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM retraction_checks c
                 WHERE c.doi = papers.doi AND c.checked_at >= ?1)
             LIMIT ?2",
        )?;
        let rows = s.query_map(params![since, limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_checked(&self, dois: &[String]) -> Result<()> {
        let time = ts(now());
        let mut s = self
            .db
            .prepare_cached("INSERT OR REPLACE INTO retraction_checks VALUES (?1, ?2)")?;
        for doi in dois {
            s.execute(params![doi, time])?;
        }
        Ok(())
    }

    /// このDOIの論文と、撤回されたことになっているか。
    pub fn papers_with_doi(&self, doi: &str) -> Result<Vec<(Uuid, bool)>> {
        let mut s = self
            .db
            .prepare_cached("SELECT id, is_retracted FROM papers WHERE doi = ?1")?;
        let rows = s.query_map([doi], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        rows.map(|row| {
            let (id, retracted) = row?;
            Ok((parse_id(&id)?, retracted))
        })
        .collect()
    }

    /// 登録されているPDFの（ファイルID、論文ID、パス）。統合した論文どうしは同じPDFを共有する。
    pub fn pdf_paths(&self) -> Result<Vec<(Uuid, Uuid, String)>> {
        let mut s = self
            .db
            .prepare_cached("SELECT id, paper_id, path FROM files")?;
        let rows = s.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?;
        rows.map(|row| {
            let (file, paper, path) = row?;
            Ok((parse_id(&file)?, parse_id(&paper)?, path))
        })
        .collect()
    }

    /// 分類の論文を選ぶ条件（SQLと引数）。すべて満たすものが対象になる。
    fn scope_conditions(&self, scope: Scope) -> Result<(Vec<String>, Vec<Sql>)> {
        let mut conditions: Vec<String> = vec![];
        let mut args: Vec<Sql> = vec![];
        if scope != Scope::Trash {
            conditions.push("p.deleted_at IS NULL".into());
        }
        match scope {
            Scope::All => {}
            Scope::ReadLater => conditions.push("p.is_read_later".into()),
            Scope::RecentlyAdded => {
                conditions.push("p.added_at >= ?".into());
                args.push(ts(now() - chrono::Duration::days(RECENT_DAYS)).into());
            }
            Scope::RecentlyRead => conditions.push("p.last_read_at IS NOT NULL".into()),
            // 削除済みのラベルしか付いていない論文も「未整理」に入れる
            Scope::Unsorted => conditions.push(
                "NOT EXISTS (SELECT 1 FROM paper_labels x JOIN labels l ON l.id = x.label_id WHERE x.paper_id = p.id)"
                    .into(),
            ),
            Scope::MetadataOnly => conditions.push("NOT p.has_pdf".into()),
            Scope::Retracted => conditions.push("p.is_retracted".into()),
            Scope::Duplicates => {
                let groups = self.duplicate_groups()?;
                let ids = groups.iter().flat_map(|g| &g.ids);
                let ids: Vec<_> = ids.map(|id| format!("'{id}'")).collect();
                conditions.push(format!("p.id IN ({})", ids.join(",")));
            }
            Scope::Trash => conditions.push("p.deleted_at IS NOT NULL".into()),
            Scope::Label(id) => {
                conditions.push(
                    "p.id IN (WITH RECURSIVE t(id) AS (SELECT ? UNION SELECT l.id FROM labels l JOIN t ON l.parent_id = t.id)
                     SELECT paper_id FROM paper_labels WHERE label_id IN (SELECT id FROM t))"
                        .into(),
                );
                args.push(id.to_string().into());
            }
            Scope::Mark(id) => {
                conditions
                    .push("p.id IN (SELECT paper_id FROM paper_marks WHERE mark_id = ?)".into());
                args.push(id.to_string().into());
            }
        }
        Ok((conditions, args))
    }

    pub fn counts(&self) -> Result<Counts> {
        let count = |scope| -> Result<usize> {
            let (conditions, args) = self.scope_conditions(scope)?;
            let filter = if conditions.is_empty() {
                "1".to_owned()
            } else {
                conditions.join(" AND ")
            };
            let sql = format!("SELECT count(*) FROM papers p WHERE {filter}");
            let n: i64 = self
                .db
                .query_row(&sql, params_from_iter(args), |r| r.get(0))?;
            Ok(n as usize)
        };
        // UNIONは同じ組を2度たどらないので、ラベルの親子が循環していても止まる
        let mut s = self.db.prepare_cached(
            "WITH RECURSIVE t(top, id) AS (
               SELECT id, id FROM labels
               UNION SELECT t.top, l.id FROM labels l JOIN t ON l.parent_id = t.id)
             SELECT t.top, count(DISTINCT x.paper_id),
               max(p.last_read_at), max(p.updated_at), max(p.added_at) FROM t
             JOIN paper_labels x ON x.label_id = t.id JOIN papers p ON p.id = x.paper_id
             WHERE p.deleted_at IS NULL GROUP BY t.top",
        )?;
        let (mut labels, mut label_dates) = (HashMap::new(), HashMap::new());
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let id = parse_id(&r.get::<_, String>(0)?)?;
            labels.insert(id, r.get::<_, i64>(1)? as usize);
            let (read, edited, added) = (r.get(2)?, r.get(3)?, r.get(4)?);
            label_dates.insert(
                id,
                LabelDates {
                    read,
                    edited,
                    added,
                },
            );
        }
        let grouped = |sql: &str| -> Result<HashMap<Uuid, usize>> {
            let mut s = self.db.prepare_cached(sql)?;
            let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            rows.map(|row| {
                let (id, n) = row?;
                Ok((parse_id(&id)?, n as usize))
            })
            .collect()
        };
        Ok(Counts {
            all: count(Scope::All)?,
            read_later: count(Scope::ReadLater)?,
            recently_added: count(Scope::RecentlyAdded)?,
            recently_read: count(Scope::RecentlyRead)?,
            unsorted: count(Scope::Unsorted)?,
            metadata_only: count(Scope::MetadataOnly)?,
            retracted: count(Scope::Retracted)?,
            duplicates: self.duplicate_groups()?.iter().map(|g| g.ids.len()).sum(),
            trash: count(Scope::Trash)?,
            labels,
            label_dates,
            marks: grouped(
                "SELECT x.mark_id, count(*) FROM paper_marks x JOIN papers p ON p.id = x.paper_id
                 WHERE p.deleted_at IS NULL GROUP BY x.mark_id",
            )?,
        })
    }

    pub fn list(&self, q: &ListQuery) -> Result<Vec<PaperRow>> {
        let (mut conditions, mut args) = self.scope_conditions(q.scope)?;
        // 語ごとに調べるので、題名と本文に分かれて出てくる組み合わせでも見つかる
        let terms = text_index::match_expressions(&q.search);
        if terms.is_empty() && !q.search.trim().is_empty() {
            return Ok(vec![]);
        }
        let (mut scores, mut joins) = (vec![], String::new());
        let mut sort = q.sort;
        if sort == SortKey::Relevance {
            if terms.is_empty() {
                sort = SortKey::AddedAt;
            } else {
                let any = terms.join(" OR ");
                for t in ["meta", "notes", "body"] {
                    // 先に全部求めておく。結合の中に書くと、論文1件ごとに検索し直されて遅い
                    scores.push(format!(
                        "{t}(id, score) AS MATERIALIZED (SELECT rowid, rank FROM {t}_fts
                           WHERE {t}_fts MATCH ?)"
                    ));
                    joins.push_str(&format!(" LEFT JOIN {t} ON {t}.id = p.rowid"));
                }
                // 条件より前に書くので、値も前に入れる
                args.splice(0..0, std::iter::repeat_n(Sql::from(any), 3));
            }
        }
        // どの列で並べるときも、題名に検索語があるものを先にする。語が続けて出てくるもの、
        // 含む語が多いものの順。本文だけに出てくるものは多いので、混ぜると目当ての論文が埋もれる
        let (mut titles, mut wanted) = (String::new(), vec![]);
        if !terms.is_empty() {
            let has = "(p.rowid IN (SELECT rowid FROM meta_fts WHERE meta_fts MATCH ?))";
            let count = vec![has; terms.len()].join(" + ");
            titles = format!("{has} DESC, {count} DESC, ");
            let phrase = text_index::phrase_expression(&q.search);
            let all = phrase.iter().chain(&terms);
            wanted.extend(all.map(|t| Sql::from(format!("title : {t}"))));
        }
        for term in terms {
            conditions.push(
                "p.rowid IN (SELECT rowid FROM meta_fts WHERE meta_fts MATCH ?
                 UNION SELECT rowid FROM notes_fts WHERE notes_fts MATCH ?
                 UNION SELECT rowid FROM body_fts WHERE body_fts MATCH ?)"
                    .into(),
            );
            args.extend([Sql::from(term.clone()), term.clone().into(), term.into()]);
        }
        args.extend(wanted);
        let column = match (q.scope, sort) {
            (Scope::RecentlyRead, SortKey::AddedAt) => "p.last_read_at",
            (_, SortKey::AddedAt) => "p.added_at",
            (_, SortKey::Title) => "p.title COLLATE NOCASE",
            (_, SortKey::Authors) => "p.authors COLLATE NOCASE",
            (_, SortKey::Year) => "p.year",
            (_, SortKey::ContainerTitle) => "p.container_title COLLATE NOCASE",
            (_, SortKey::LastReadAt) => "p.last_read_at",
            // 点数は、合うほど小さい。題名や抄録に出てくるものを優先する
            (_, SortKey::Relevance) => {
                "5 * coalesce(meta.score, 0) + 2 * coalesce(notes.score, 0) + coalesce(body.score, 0)"
            }
        };
        let filter = if conditions.is_empty() {
            "1".to_owned()
        } else {
            conditions.join(" AND ")
        };
        let with = if scores.is_empty() {
            String::new()
        } else {
            format!("WITH {} ", scores.join(", "))
        };
        let sql = format!(
            "{with}SELECT p.id, title, authors, year, container_title, doi, pmid,
               (SELECT group_concat(mark_id) FROM paper_marks x WHERE x.paper_id = p.id),
               is_read_later, has_pdf, added_at, last_read_at, is_retracted, title_ja
             FROM papers p{joins} WHERE {filter} ORDER BY {titles}{column} {} NULLS LAST, p.id DESC LIMIT {}",
            if q.ascending || sort == SortKey::Relevance { "ASC" } else { "DESC" },
            q.limit.map_or(-1, i64::from),
        );
        let mut s = self.db.prepare(&sql)?;
        let rows = s.query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                PaperRow {
                    id: Uuid::nil(),
                    title: r.get(1)?,
                    authors: r.get(2)?,
                    year: r.get(3)?,
                    container_title: r.get(4)?,
                    doi: r.get(5)?,
                    pmid: r.get(6)?,
                    mark_ids: r
                        .get::<_, Option<String>>(7)?
                        .unwrap_or_default()
                        .split(',')
                        .filter_map(|s| Uuid::parse_str(s).ok())
                        .collect(),
                    is_read_later: r.get(8)?,
                    has_pdf: r.get(9)?,
                    added_at: r.get(10)?,
                    last_read_at: r.get(11)?,
                    is_retracted: r.get(12)?,
                    title_ja: r.get(13)?,
                },
            ))
        })?;
        let mut out = rows
            .map(|row| {
                let (id, row) = row?;
                Ok(PaperRow {
                    id: parse_id(&id)?,
                    ..row
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if q.scope == Scope::Duplicates {
            // 同じ論文どうしを隣に並べる。組は、先に出てくる論文の順
            let mut group = HashMap::new();
            for (i, g) in self.duplicate_groups()?.into_iter().enumerate() {
                group.extend(g.ids.into_iter().map(|id| (id, i)));
            }
            let mut first = HashMap::new();
            for (i, r) in out.iter().enumerate() {
                first.entry(group.get(&r.id)).or_insert(i);
            }
            out.sort_by_key(|r| first[&group.get(&r.id)]);
        }
        Ok(out)
    }
}

fn parse_id(s: &str) -> Result<Uuid> {
    Uuid::parse_str(s).map_err(|e| Error::Cache(e.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateReason {
    Doi,
    Pmid,
    /// 取り込んだ時点のファイルと完全に同じ。
    SameFile,
    /// 注釈などは違うが、ページの内容が同じ。
    SameContent,
    /// 題名が同じで、著者と年も食い違わない。
    Title,
}

/// 同じ論文と思われるものの組。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DuplicateGroup {
    /// 先に追加した順。
    pub ids: Vec<Uuid>,
    pub reasons: Vec<DuplicateReason>,
    /// DOIなどが同じで題名も合っていて、確かめなくても同じ論文だと言えるか。
    pub certain: bool,
}

/// 記号、空白、大文字と小文字の違いを無視して題名を比べる。
pub(crate) fn title_key(title: &str) -> String {
    let letters = title.nfkc().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// 題名だけで同じ論文とみなすのに必要な長さ。`Editorial` などの短い題名は、別の論文にもよくある。
const LONG_TITLE: usize = 20;

struct Candidate {
    id: Uuid,
    title: String,
    first_author: String,
    year: Option<i32>,
    doi: Option<String>,
    pmid: Option<String>,
}

impl Candidate {
    fn conflicts(&self, o: &Self) -> bool {
        let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
        differ(&self.doi, &o.doi) || differ(&self.pmid, &o.pmid)
    }

    fn same_title(&self, o: &Self) -> bool {
        self.title.is_empty()
            || o.title.is_empty()
            || self.title.contains(&o.title)
            || o.title.contains(&self.title)
    }

    /// 題名が同じ論文について、ほかの項目も合うか。
    fn same_paper(&self, o: &Self) -> bool {
        let words = |s: &str| -> Vec<String> {
            let words = s.split(|c: char| !c.is_alphanumeric());
            let words = words.filter(|w| w.chars().count() > 1);
            words.map(str::to_lowercase).collect()
        };
        let (a, b) = (words(&self.first_author), words(&o.first_author));
        // 姓が先に来る。下の名前だけが同じ人は多い
        let author = a.first().zip(b.first());
        let author = author.map(|(x, y)| b.contains(x) || a.contains(y));
        // オンライン版と冊子で、年が1つずれることがある
        let year = self.year.zip(o.year).map(|(a, b)| a.abs_diff(b) <= 1);
        !self.conflicts(o)
            && author != Some(false)
            && year != Some(false)
            && (self.title.chars().count() >= LONG_TITLE
                || (author, year) == (Some(true), Some(true)))
    }
}

/// つながったものを1つの組にする。
struct Groups(Vec<usize>);

impl Groups {
    fn root(&self, mut i: usize) -> usize {
        while self.0[i] != i {
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
    }
}

impl Cache {
    /// ゴミ箱以外の論文から、同じ論文と思われる組を探す。新しく追加したものを含む組から順に並べる。
    pub fn duplicate_groups(&self) -> Result<Vec<DuplicateGroup>> {
        let column = |c: &str| {
            format!(
                "SELECT {c}, id FROM papers WHERE deleted_at IS NULL AND {c} IN
                   (SELECT {c} FROM papers WHERE deleted_at IS NULL AND {c} IS NOT NULL AND {c} != ''
                    GROUP BY {c} HAVING count(*) > 1) ORDER BY {c}"
            )
        };
        let file = |c: &str| {
            format!(
                "WITH f AS (SELECT DISTINCT {c} AS k, paper_id FROM files JOIN papers p ON p.id = paper_id
                   WHERE role = 'main' AND p.deleted_at IS NULL AND {c} IS NOT NULL)
                 SELECT k, paper_id FROM f
                 WHERE k IN (SELECT k FROM f GROUP BY k HAVING count(*) > 1) ORDER BY k"
            )
        };
        let mut buckets: Vec<(DuplicateReason, Vec<String>)> = vec![];
        for (reason, sql) in [
            (DuplicateReason::Doi, column("doi")),
            (DuplicateReason::Pmid, column("pmid")),
            (DuplicateReason::SameFile, file("original_sha256")),
            (DuplicateReason::SameContent, file("content_fingerprint")),
            (DuplicateReason::Title, column("title_key")),
        ] {
            let mut s = self.db.prepare_cached(&sql)?;
            let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut last = None;
            for row in rows {
                let (key, id) = row?;
                if last.as_ref() != Some(&key) {
                    buckets.push((reason, vec![]));
                    last = Some(key);
                }
                buckets.last_mut().expect("直前に足した").1.push(id);
            }
        }
        if buckets.is_empty() {
            return Ok(vec![]);
        }

        let mut index: HashMap<String, usize> = HashMap::new();
        let mut papers: Vec<Candidate> = vec![];
        let mut read = self.db.prepare_cached(
            "SELECT title_key, authors, year, doi, pmid FROM papers WHERE id = ?1",
        )?;
        for id in buckets.iter().flat_map(|b| &b.1) {
            if index.contains_key(id) {
                continue;
            }
            let uuid = parse_id(id)?;
            let c = read.query_row([id], |r| {
                let authors: String = r.get(1)?;
                Ok(Candidate {
                    id: uuid,
                    title: r.get(0)?,
                    first_author: authors.split(", ").next().unwrap_or_default().to_owned(),
                    year: r.get(2)?,
                    doi: r.get(3)?,
                    pmid: r.get(4)?,
                })
            })?;
            index.insert(id.clone(), papers.len());
            papers.push(c);
        }
        let mut distinct = HashSet::new();
        let mut s = self
            .db
            .prepare_cached("SELECT paper_id, other_id FROM distinct_papers")?;
        for row in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (a, b) = row?;
            if let (Some(a), Some(b)) = (index.get(&a), index.get(&b)) {
                distinct.insert((*a.min(b), *a.max(b)));
            }
        }

        let mut all = Groups((0..papers.len()).collect());
        let mut certain = Groups((0..papers.len()).collect());
        let mut links = vec![];
        for (reason, ids) in &buckets {
            let ids: Vec<usize> = ids.iter().map(|id| index[id]).collect();
            for (n, a) in ids.iter().enumerate() {
                for b in &ids[n + 1..] {
                    let (x, y) = (&papers[*a], &papers[*b]);
                    if distinct.contains(&(*a.min(b), *a.max(b)))
                        || (*reason == DuplicateReason::Title && !x.same_paper(y))
                    {
                        continue;
                    }
                    all.join(*a, *b);
                    links.push((*a, *reason));
                    if *reason != DuplicateReason::Title && !x.conflicts(y) && x.same_title(y) {
                        certain.join(*a, *b);
                    }
                }
            }
        }
        let mut groups: BTreeMap<usize, DuplicateGroup> = BTreeMap::new();
        for (i, p) in papers.iter().enumerate() {
            let g = groups.entry(all.root(i)).or_insert(DuplicateGroup {
                ids: vec![],
                reasons: vec![],
                certain: true,
            });
            g.certain &= certain.root(i) == certain.root(all.root(i));
            g.ids.push(p.id);
        }
        for (i, reason) in links {
            if let Some(g) = groups.get_mut(&all.root(i))
                && !g.reasons.contains(&reason)
            {
                g.reasons.push(reason);
            }
        }
        let mut out: Vec<_> = groups.into_values().filter(|g| g.ids.len() > 1).collect();
        for g in &mut out {
            // UUIDは作った順に並ぶ
            g.ids.sort();
            g.reasons.sort();
            // ファイルが同じなら、内容も同じ
            if g.reasons.contains(&DuplicateReason::SameFile) {
                g.reasons.retain(|r| *r != DuplicateReason::SameContent);
            }
        }
        out.sort_by(|a, b| b.ids.last().cmp(&a.ids.last()));
        Ok(out)
    }
}
