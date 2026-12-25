//! Mendeley Desktop（旧版）が端末に置いているデータの読み取り。
//!
//! 書き出したファイル（BibTeXなど）には入らない、ハイライトとコメントの位置・色・日時まで読む。
//! データベースは読むだけで、書き込まない。復号した内容もメモリーにだけ置く。
//! 考え方は `docs/decisions/0025-mendeley.md`。

use crate::{
    Error, Result,
    library::MissingFile,
    model::{AnnotationKind, Biblio, IssuedDate, Rect, Timestamp},
    references,
};
use aes::{
    Aes256,
    cipher::{BlockEncrypt, KeyInit},
};
use chrono::{DateTime, NaiveDate, Utc};
use regex::Regex;
use rusqlite::{Connection, MAIN_DB, Row, RowIndex, types::ValueRef};
use rust_i18n::t;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

const SUFFIX: &str = "@www.mendeley.com.sqlite";
const MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// Mendeleyの「マイライブラリ」の内容。ゴミ箱の中とグループの論文は含まない。
#[derive(Debug, Default)]
pub struct Contents {
    pub documents: Vec<Document>,
    /// 親が先に来る順。
    pub folders: Vec<Folder>,
}

#[derive(Debug)]
pub struct Folder {
    pub id: i64,
    pub parent: Option<i64>,
    pub name: String,
}

#[derive(Debug)]
pub struct Document {
    pub id: Uuid,
    pub biblio: Biblio,
    /// 論文全体へのコメント（General Notes）。
    pub memo: String,
    pub added_at: Option<Timestamp>,
    pub favourite: bool,
    pub unread: bool,
    pub folders: Vec<i64>,
    pub tags: Vec<String>,
    /// 実際にあるPDF。
    pub files: Vec<File>,
    /// PDFではないファイル。
    pub attachments: Vec<File>,
    /// 付いていたPDFがない注釈。
    pub waiting: Vec<Waiting>,
    /// 見つからないファイルの場所。場所が記録されていなければ空の文字。
    pub missing: Vec<String>,
}

/// Mendeleyから外されたか、場所の分からないPDFの注釈。
#[derive(Debug)]
pub struct Waiting {
    /// PDFのSHA-1。
    pub hash: String,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug)]
pub struct File {
    /// Mendeleyが記録しているSHA-1。
    pub hash: String,
    pub path: PathBuf,
    pub size: u64,
    pub notes: Vec<Note>,
    /// 最後に読んだページと日時。
    pub last_read: Option<(u32, Timestamp)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: String,
    pub page: u32,
    pub kind: AnnotationKind,
    pub color: String,
    pub text: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// 取り込む前に見せる数。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub papers: usize,
    pub pdfs: usize,
    pub bytes: u64,
    pub highlights: usize,
    /// PDFの上のコメント。ハイライトに付けたものも含む。
    pub comments: usize,
    pub memos: usize,
    pub folders: usize,
    pub unread: usize,
    pub missing_files: usize,
    pub attachments: usize,
}

impl Contents {
    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            papers: self.documents.len(),
            folders: self.folders.len(),
            ..Default::default()
        };
        for d in &self.documents {
            s.pdfs += d.files.len();
            s.memos += usize::from(!d.memo.is_empty());
            s.unread += usize::from(d.unread);
            s.missing_files += d.missing.len();
            s.attachments += d.attachments.len();
            s.bytes += d.files.iter().map(|f| f.size).sum::<u64>();
            let placed = d.files.iter().flat_map(|f| &f.notes);
            for n in placed.chain(d.waiting.iter().flat_map(|w| &w.notes)) {
                let highlight = matches!(n.kind, AnnotationKind::Highlight { .. });
                s.highlights += usize::from(highlight);
                s.comments += usize::from(!n.text.is_empty());
            }
        }
        s
    }

    /// 見つからないファイル。
    pub fn missing(&self) -> Vec<MissingFile> {
        let one = |d: &Document, path: &String| MissingFile {
            paper_id: d.id,
            title: d.biblio.title.clone(),
            path: path.clone(),
        };
        let documents = self.documents.iter();
        documents
            .flat_map(|d| d.missing.iter().map(move |p| one(d, p)))
            .collect()
    }
}

// ---- 場所 ----

/// この端末のMendeley Desktopのデータ。アカウントが複数あれば、最後に使ったもの。
pub fn find() -> Option<PathBuf> {
    let data = dirs::data_local_dir()?;
    let home = dirs::home_dir()?;
    let folders = [
        data.join("Mendeley Ltd/Mendeley Desktop"),
        data.join("Mendeley Ltd./Mendeley Desktop"),
        home.join("Library/Application Support/Mendeley Desktop"),
        home.join(".local/share/data/Mendeley Ltd./Mendeley Desktop"),
    ];
    folders.iter().find_map(|f| find_in(f))
}

/// フォルダの中のデータベースのうち、最後に使ったもの。
pub fn find_in(folder: &Path) -> Option<PathBuf> {
    let files = std::fs::read_dir(folder).ok()?.flatten();
    let files = files.filter(|e| e.file_name().to_string_lossy().ends_with(SUFFIX));
    files
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

// ---- 復号 ----

/// 鍵は、どの端末でも同じ値と、アカウントのID（ファイル名の先頭のUUID）から決まる。
fn key(account: Uuid) -> [u8; 32] {
    const BASE: [u8; 32] = [
        0x78, 0x12, 0x87, 0x98, 0x23, 0xf5, 0xda, 0x86, 0xbd, 0xf4, 0xc5, 0x1f, 0xe0, 0x96, 0x9d,
        0x22, 0xe9, 0xc1, 0x86, 0x6f, 0xa2, 0xb0, 0x8f, 0x51, 0x8b, 0xba, 0x9a, 0x00, 0x41, 0x0b,
        0xae, 0xfd,
    ];
    let mut key = BASE;
    for (i, b) in account.to_bytes_le().into_iter().enumerate() {
        key[i] ^= b;
        key[31 - i] ^= b;
    }
    key
}

/// 1ページずつ、AES-256のOFBで暗号化されている。ページの末尾12バイトは、ページごとの値で、
/// 暗号化されていない。暗号化と復号は同じ計算になる。
fn crypt(data: &mut [u8], key: &[u8; 32]) -> Option<()> {
    let size = match u16::from_be_bytes([*data.get(16)?, *data.get(17)?]) {
        1 => 65536,
        n if n >= 512 && n.is_power_of_two() => n as usize,
        _ => return None,
    };
    let cipher = Aes256::new(key.into());
    // 先頭のページの、ページの大きさなどを書いた部分も、暗号化されていない
    let clear: [u8; 8] = data.get(16..24)?.try_into().ok()?;
    if clear[4] != 12 || !data.len().is_multiple_of(size) {
        return None;
    }
    for (i, page) in data.chunks_exact_mut(size).enumerate() {
        let (body, nonce) = page.split_at_mut(size - 12);
        let mut block = [0; 16];
        block[..4].copy_from_slice(&(i as u32 + 1).to_le_bytes());
        block[4..].copy_from_slice(nonce);
        for chunk in body.chunks_mut(16) {
            cipher.encrypt_block((&mut block).into());
            for (b, k) in chunk.iter_mut().zip(block) {
                *b ^= k;
            }
        }
    }
    data[16..24].copy_from_slice(&clear);
    Some(())
}

fn connect(path: &Path) -> Result<Connection> {
    let io = |e: std::io::Error| Error::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    };
    // 起動中は、新しい変更がまだ別のファイルにあり、読むと欠ける
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    if std::fs::metadata(wal).is_ok_and(|m| m.len() > 0) {
        return Err(Error::Invalid(t!("mendeley.running").into_owned()));
    }
    let mut data = std::fs::read(path).map_err(io)?;
    let unreadable = || Error::Invalid(t!("mendeley.unreadable").into_owned());
    // 1.18までは暗号化されていない
    if !data.starts_with(MAGIC) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let account = name.get(..36).and_then(|s| Uuid::parse_str(s).ok());
        crypt(&mut data, &key(account.ok_or_else(unreadable)?)).ok_or_else(unreadable)?;
        if !data.starts_with(MAGIC) {
            return Err(unreadable());
        }
    }
    // メモリーの上では、先行書き込みログ（WAL）を使う形式のままだと開けない
    if let Some(version) = data.get_mut(18..20) {
        version.fill(1);
    }
    let mut db = Connection::open_in_memory()?;
    let size = data.len();
    db.deserialize_read_exact(MAIN_DB, Cursor::new(data), size, true)?;
    Ok(db)
}

// ---- 中身 ----

/// データベースのファイルか、それが入っているフォルダを読む。
pub fn open(path: &Path) -> Result<Contents> {
    let file = if path.is_dir() {
        find_in(path).ok_or_else(|| Error::Invalid(t!("mendeley.not_found").into_owned()))?
    } else {
        path.to_owned()
    };
    read(&connect(&file)?)
}

/// 真偽は `'true'` のような文字で入っている。
fn yes(row: &Row, name: &str) -> bool {
    match row.get_ref(name) {
        Ok(ValueRef::Text(s)) => s == b"true" || s == b"1",
        Ok(ValueRef::Integer(n)) => n != 0,
        _ => false,
    }
}

/// 列の型が決まっていないので、同じ列でも、文字、数、バイト列のどれで入っているか分からない。
fn string(row: &Row, index: impl RowIndex) -> String {
    match row.get_ref(index) {
        Ok(ValueRef::Text(s) | ValueRef::Blob(s)) => String::from_utf8_lossy(s).into_owned(),
        Ok(ValueRef::Integer(n)) => n.to_string(),
        Ok(ValueRef::Real(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn text(row: &Row, name: &str) -> Option<String> {
    references::some(string(row, name))
}

/// 論文ごとにまとめた値。
fn grouped<T>(
    db: &Connection,
    sql: &str,
    f: impl Fn(&Row) -> rusqlite::Result<T>,
) -> Result<HashMap<i64, Vec<T>>> {
    let mut s = db.prepare(sql)?;
    let rows = s.query_map([], |r| Ok((r.get::<_, i64>(0)?, f(r)?)))?;
    let mut out: HashMap<i64, Vec<T>> = HashMap::new();
    for row in rows {
        let (id, value) = row?;
        out.entry(id).or_default().push(value);
    }
    Ok(out)
}

fn millis(n: i64) -> Option<Timestamp> {
    DateTime::from_timestamp_millis(n).filter(|_| n > 0)
}

fn moment(s: &str) -> Option<Timestamp> {
    let t = DateTime::parse_from_rfc3339(s).ok()?;
    Some(t.with_timezone(&Utc))
}

fn csl_type(kind: &str) -> &'static str {
    match kind {
        "JournalArticle" => "article-journal",
        "MagazineArticle" => "article-magazine",
        "NewspaperArticle" => "article-newspaper",
        "Book" => "book",
        "BookSection" => "chapter",
        "EncyclopediaArticle" => "entry-encyclopedia",
        "ConferenceProceedings" => "paper-conference",
        "Thesis" => "thesis",
        "Report" => "report",
        "Patent" => "patent",
        "WebPage" => "webpage",
        "WorkingPaper" => "article",
        "ComputerProgram" => "software",
        "Film" => "motion_picture",
        "TelevisionBroadcast" => "broadcast",
        "Bill" => "bill",
        "Case" => "legal_case",
        "Hearing" => "hearing",
        "Statute" => "legislation",
        _ => "document",
    }
}

/// 論文全体へのコメント。改行と太字などの書式だけが、タグになっている。
fn memo(s: &str) -> String {
    static BREAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|<m:linebreak\s*/?>").unwrap());
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)</?(?:[biu]|strong|em|p|m:\w+)\s*/?>").unwrap());
    let s = BREAK.replace_all(s, "\n");
    let s = TAG.replace_all(&s, "");
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

struct Contributor {
    editor: bool,
    family: String,
    given: String,
}

fn biblio(
    row: &Row,
    people: &[Contributor],
    keywords: Vec<String>,
    urls: &[String],
) -> Result<Biblio> {
    let text = |name| text(row, name);
    let number = |name| text(name).and_then(|s| s.trim().parse::<u32>().ok());
    let person = |c: &Contributor| references::person(&c.family, &c.given);
    let issued = number("year").filter(|y| *y > 0).map(|y| {
        let year = y as i32;
        let month = number("month").filter(|m| (1..=12).contains(m));
        let real = |d: &u32| NaiveDate::from_ymd_opt(year, month.unwrap_or(1), *d).is_some();
        IssuedDate {
            year,
            month,
            day: month.and(number("day")).filter(real),
        }
    });
    let mut b = Biblio {
        csl_type: Some(csl_type(&text("type").unwrap_or_default()).into()),
        title: text("title").unwrap_or_default(),
        authors: people
            .iter()
            .filter(|c| !c.editor)
            .filter_map(person)
            .collect(),
        container_title: text("publication"),
        issued,
        volume: text("volume"),
        issue: text("issue"),
        page: text("pages"),
        publisher: text("publisher").or_else(|| text("institution")),
        doi: text("doi")
            .and_then(|s| references::doi(&s))
            .or_else(|| urls.iter().find_map(|u| references::doi_from_url(u))),
        pmid: text("pmid").and_then(|s| references::pmid(&s)),
        abstract_text: text("abstract"),
        keywords,
        ..Default::default()
    };
    references::clean(&mut b);
    // 画面に出す項目がないものも、失わないようにCSLの名前で残す
    let mut keep = |name: &str, v: Option<Value>| {
        if let Some(v) = v {
            b.extra.insert(name.into(), v);
        }
    };
    for (name, column) in [
        ("ISSN", "issn"),
        ("ISBN", "isbn"),
        ("edition", "edition"),
        ("language", "language"),
        ("genre", "genre"),
        ("collection-title", "series"),
        ("chapter-number", "chapter"),
        ("publisher-place", "city"),
        ("citation-key", "citationKey"),
        ("arxiv", "arxivId"),
    ] {
        keep(name, text(column).map(Value::String));
    }
    keep("URL", urls.first().map(|u| json!(u)));
    let editors: Vec<_> = people
        .iter()
        .filter(|c| c.editor)
        .filter_map(person)
        .collect();
    keep("editor", (!editors.is_empty()).then(|| json!(editors)));
    Ok(b)
}

/// PDFの上の注釈と、付いていたファイルのハッシュ。
struct Placed {
    hash: String,
    note: Note,
}

fn highlights(db: &Connection) -> Result<HashMap<i64, Vec<Placed>>> {
    let mut s = db.prepare(
        "SELECT h.documentId, h.id, h.uuid, h.fileHash, h.color, h.createdTime,
                r.page, r.x1, r.y1, r.x2, r.y2
         FROM FileHighlights h JOIN FileHighlightRects r ON r.highlightId = h.id
         ORDER BY h.documentId, h.id, r.page, r.id",
    )?;
    let mut rows = s.query([])?;
    let mut out: HashMap<i64, Vec<Placed>> = HashMap::new();
    let mut last = None;
    while let Some(r) = rows.next()? {
        let (document, highlight, page): (i64, i64, u32) = (r.get(0)?, r.get(1)?, r.get(6)?);
        let n = |i| r.get::<_, f64>(i).map(|n| n as f32);
        let (x1, y1, x2, y2) = (n(7)?, n(8)?, n(9)?, n(10)?);
        let rect = Rect {
            x0: x1.min(x2),
            y0: y1.min(y2),
            x1: x1.max(x2),
            y1: y1.max(y2),
        };
        let list = out.entry(document).or_default();
        if last == Some((highlight, page))
            && let Some(Placed { note, .. }) = list.last_mut()
            && let AnnotationKind::Highlight { quads, .. } = &mut note.kind
        {
            quads.push(rect);
            continue;
        }
        let mut id = annotation_id(&string(r, 2));
        // 1つのハイライトが次のページに続くことがある。PDFの注釈は、ページごとに分かれる
        if last.is_some_and(|(h, _)| h == highlight) {
            id = format!("{id}-{page}");
        }
        last = Some((highlight, page));
        let created = moment(&string(r, 5)).unwrap_or(Timestamp::UNIX_EPOCH);
        list.push(Placed {
            hash: string(r, 3),
            note: Note {
                id,
                page,
                kind: AnnotationKind::Highlight {
                    quads: vec![rect],
                    text: String::new(),
                },
                color: color(&string(r, 4)),
                text: String::new(),
                created_at: created,
                updated_at: created,
            },
        });
    }
    Ok(out)
}

fn comments(db: &Connection) -> Result<HashMap<i64, Vec<Placed>>> {
    grouped(
        db,
        "SELECT documentId, uuid, fileHash, page, x, y, note, color, createdTime, modifiedTime
         FROM FileNotes ORDER BY documentId, id",
        |r| {
            let created = moment(&string(r, 8)).unwrap_or(Timestamp::UNIX_EPOCH);
            let modified = moment(&string(r, 9)).unwrap_or(created);
            Ok(Placed {
                hash: string(r, 2),
                note: Note {
                    id: annotation_id(&string(r, 1)),
                    page: r.get(3)?,
                    kind: AnnotationKind::Pin {
                        x: r.get::<_, f64>(4)? as f32,
                        y: r.get::<_, f64>(5)? as f32,
                    },
                    color: color(&string(r, 7)),
                    text: string(r, 6).trim().to_owned(),
                    created_at: created,
                    updated_at: modified.max(created),
                },
            })
        },
    )
}

/// `{…}` の形のUUIDから、括弧を外す。
fn annotation_id(s: &str) -> String {
    s.trim_matches(['{', '}']).to_lowercase()
}

fn color(s: &str) -> String {
    let hex = s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit());
    // 色が入っていなければ、Mendeleyの初めの色
    if hex { s } else { "#FFF5AD" }.to_ascii_uppercase()
}

/// ハイライトに付けたコメントを、ハイライトと1つにする。
///
/// Mendeleyには「ハイライトのコメント」がなく、別々に記録されているが、ハイライトの右上の角に
/// ぴったり置かれるので見分けられる。
fn join(highlights: Vec<Placed>, comments: Vec<Placed>) -> Vec<Placed> {
    let mut out = highlights;
    let count = out.len();
    for c in comments {
        let AnnotationKind::Pin { x, y } = c.note.kind else {
            continue;
        };
        if c.note.text.is_empty() {
            continue;
        }
        let at_corner = |h: &&mut Placed| {
            let AnnotationKind::Highlight { quads, .. } = &h.note.kind else {
                return false;
            };
            let right = quads.iter().map(|q| q.x1).fold(f32::MIN, f32::max);
            let top = quads.iter().map(|q| q.y1).fold(f32::MIN, f32::max);
            h.hash == c.hash
                && h.note.page == c.note.page
                && h.note.text.is_empty()
                && h.note.color == c.note.color
                && (x - right).abs() < 1.0
                && (y - top).abs() < 1.0
        };
        match out[..count].iter_mut().find(at_corner) {
            Some(h) => {
                h.note.text = c.note.text;
                h.note.updated_at = h.note.updated_at.max(c.note.updated_at);
            }
            None => out.push(c),
        }
    }
    out
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn read(db: &Connection) -> Result<Contents> {
    let folder = |r: &Row| {
        Ok(Folder {
            id: r.get(0)?,
            // 一番上は -1
            parent: r.get::<_, Option<i64>>(1)?.filter(|p| *p > 0),
            name: string(r, 2),
        })
    };
    let mut s = db.prepare(
        "SELECT f.id, f.parentId, f.name FROM Folders f
         JOIN RemoteFolders r ON r.folderId = f.id
         WHERE coalesce(r.groupId, 0) = 0 AND r.status <> 'ObjectDeleted'
         ORDER BY f.name COLLATE NOCASE",
    )?;
    let mut rest = s
        .query_map([], folder)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut folders: Vec<Folder> = vec![];
    // 親から順に並べる。親が見つからないものは、一番上に置く
    while !rest.is_empty() {
        let placed = |f: &Folder| match f.parent {
            Some(p) => folders.iter().any(|x| x.id == p),
            None => true,
        };
        let (ready, wait): (Vec<_>, Vec<_>) = rest.into_iter().partition(placed);
        rest = wait;
        if ready.is_empty() {
            for f in &mut rest {
                f.parent = None;
            }
        }
        folders.extend(ready);
    }

    let mut people = grouped(
        db,
        "SELECT documentId, contribution, lastName, firstNames FROM DocumentContributors
         ORDER BY documentId, id",
        |r| {
            Ok(Contributor {
                editor: string(r, 1) == "DocumentEditor",
                family: string(r, 2),
                given: string(r, 3),
            })
        },
    )?;
    let strings = |sql: &str| grouped(db, sql, |r| Ok(string(r, 1)));
    let mut keywords =
        strings("SELECT documentId, keyword FROM DocumentKeywords ORDER BY documentId, rowid")?;
    let mut tags = strings("SELECT documentId, tag FROM DocumentTags ORDER BY documentId, tag")?;
    let mut urls =
        strings("SELECT documentId, url FROM DocumentUrls ORDER BY documentId, position")?;
    let mut inside = grouped(
        db,
        "SELECT documentId, folderId FROM DocumentFolders WHERE status <> 'ObjectDeleted'
         ORDER BY documentId, folderId",
        |r| r.get::<_, i64>(1),
    )?;
    let mut files = grouped(
        db,
        "SELECT d.documentId, d.hash, f.localUrl FROM DocumentFiles d
         LEFT JOIN Files f ON f.hash = d.hash
         WHERE d.unlinked NOT IN ('true', 1) ORDER BY d.documentId, d.rowid",
        |r| Ok((string(r, 1), string(r, 2))),
    )?;
    let mut reading = grouped(
        db,
        "SELECT documentId, hash, page, CAST(timestamp AS INTEGER) FROM LastReadStates",
        |r| {
            Ok((
                string(r, 1),
                r.get::<_, u32>(2)?,
                r.get::<_, Option<i64>>(3)?.and_then(millis),
            ))
        },
    )?;
    let mut lines = highlights(db)?;
    let mut pins = comments(db)?;

    let mut s = db.prepare(
        "SELECT * FROM Documents d WHERE d.deletionPending NOT IN ('true', 1) AND EXISTS (
            SELECT 1 FROM RemoteDocuments r WHERE r.documentId = d.id
            AND coalesce(r.groupId, 0) = 0 AND r.inTrash NOT IN ('true', 1))
         ORDER BY d.added, d.id",
    )?;
    let mut rows = s.query([])?;
    let mut documents = vec![];
    while let Some(row) = rows.next()? {
        let id: i64 = row.get("id")?;
        let take = |m: &mut HashMap<i64, Vec<String>>| m.remove(&id).unwrap_or_default();
        let mut d = Document {
            id: Uuid::parse_str(&string(row, "uuid")).unwrap_or_else(|_| Uuid::now_v7()),
            biblio: biblio(
                row,
                &people.remove(&id).unwrap_or_default(),
                take(&mut keywords),
                &take(&mut urls),
            )?,
            memo: memo(&text(row, "note").unwrap_or_default()),
            added_at: row.get::<_, Option<i64>>("added")?.and_then(millis),
            favourite: yes(row, "favourite"),
            unread: !yes(row, "read"),
            folders: inside.remove(&id).unwrap_or_default(),
            tags: take(&mut tags),
            files: vec![],
            attachments: vec![],
            waiting: vec![],
            missing: vec![],
        };
        let states = reading.remove(&id).unwrap_or_default();
        for (hash, url) in files.remove(&id).unwrap_or_default() {
            if d.files.iter().chain(&d.attachments).any(|f| f.hash == hash) {
                continue;
            }
            let shown = references::local_path(&url);
            let Some(path) = references::find_pdf(Path::new(""), &vec![url]) else {
                d.missing.push(shown);
                continue;
            };
            let state = states.iter().find(|s| s.0 == hash);
            let list = if is_pdf(&path) {
                &mut d.files
            } else {
                &mut d.attachments
            };
            list.push(File {
                size: std::fs::metadata(&path).map_or(0, |m| m.len()),
                last_read: state.and_then(|s| Some((s.1, s.2?))),
                hash,
                path,
                notes: vec![],
            });
        }
        let notes = join(
            lines.remove(&id).unwrap_or_default(),
            pins.remove(&id).unwrap_or_default(),
        );
        for Placed { hash, note } in notes {
            if let Some(f) = d.files.iter_mut().find(|f| f.hash == hash) {
                f.notes.push(note);
            } else if let Some(w) = d.waiting.iter_mut().find(|w| w.hash == hash) {
                w.notes.push(note);
            } else {
                let notes = vec![note];
                d.waiting.push(Waiting { hash, notes });
            }
        }
        documents.push(d);
    }
    Ok(Contents { documents, folders })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decrypts() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.sqlite");
        let db = Connection::open(&plain).unwrap();
        let mut reserved: std::ffi::c_int = 12;
        // 安全: 接続は開いていて、渡す値はこの呼び出しの間ずっと有効
        unsafe {
            rusqlite::ffi::sqlite3_file_control(
                db.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_RESERVE_BYTES,
                (&raw mut reserved).cast(),
            );
        }
        db.execute_batch(
            "PRAGMA journal_mode = WAL; CREATE TABLE t (s);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 900)
             INSERT INTO t SELECT 'ハイライト ' || i FROM n;",
        )
        .unwrap();
        db.close().unwrap();
        let account = "1ce9df80-41a8-327b-96f0-32a02735bfb7";
        let mut data = std::fs::read(&plain).unwrap();
        let size = 4096;
        for (i, page) in data.chunks_mut(size).enumerate() {
            page[size - 12..].fill(i as u8 + 7);
        }
        crypt(&mut data, &key(Uuid::parse_str(account).unwrap())).unwrap();
        assert!(!data.starts_with(MAGIC));
        let path = dir.path().join(format!("{account}{SUFFIX}"));
        std::fs::write(&path, &data).unwrap();

        assert_eq!(find_in(dir.path()), Some(path.clone()));
        let db = connect(&path).unwrap();
        let sql = "SELECT count(*), max(length(s)) FROM t";
        let got = db.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)));
        assert_eq!(got.unwrap(), (900, 9));
        // 元のファイルは変えない
        assert_eq!(std::fs::read(&path).unwrap(), data);

        // 別のアカウントの鍵では読めない
        let other = dir.path().join(format!("{}{SUFFIX}", Uuid::from_u128(1)));
        std::fs::copy(&path, &other).unwrap();
        assert!(matches!(connect(&other), Err(Error::Invalid(_))));
        // 起動中は、まだ書き込まれていない変更がある
        std::fs::write(dir.path().join(format!("{account}{SUFFIX}-wal")), "x").unwrap();
        assert!(matches!(connect(&path), Err(Error::Invalid(_))));
    }

    #[test]
    fn memos_keep_their_lines() {
        let s =
            "1行目<br/><br/><br/>p &lt; 0.05 の<i>差</i>&amp;<m:linebreak></m:linebreak>終わり ";
        assert_eq!(memo(s), "1行目\n\n\np < 0.05 の差&\n終わり");
    }
}
