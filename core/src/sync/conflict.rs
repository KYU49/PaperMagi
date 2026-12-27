//! 同期サービスが作る競合コピーの検知と統合。
//!
//! 2台で同じファイルを同時に編集すると、同期サービスは片方を別名で残す。名前の付け方は
//! サービスや表示言語で違う（`x (1).json`、`x (PC名's conflicted copy 2026-01-01).json`、
//! `x-DESKTOP-ABC.json` など）ので、付け足される文字列の形は見ない。本来の名前はUUIDか固定の
//! 名前なので、「本来の名前＋余分な文字」なら競合コピーとみなす。
//!
//! 統合結果はどの端末で計算しても同じになるようにしている。そうしないと、
//! 統合した端末どうしでまた競合する。

use super::ConflictCopy;
use crate::{
    Result,
    model::*,
    repository::{Repository, layout},
    storage::RelPath,
};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum PathKind {
    Data,
    ConflictCopy { original: RelPath },
    Other,
}

fn leading_uuid(s: &str) -> Option<(Uuid, &str)> {
    let id = s.get(..36)?;
    Some((Uuid::try_parse(id).ok()?, &s[36..]))
}

pub fn classify(path: &RelPath) -> PathKind {
    let name = path.file_name();
    let parent = path.parent();
    let dir = parent.as_str();
    match dir {
        "" => {
            let Some(stem) = name.strip_suffix(".json") else {
                return PathKind::Other;
            };
            for (prefix, original, cached) in [
                ("labels", layout::labels(), true),
                ("marks", layout::marks(), true),
                ("titles.ja", layout::titles(), true),
                // 設定はキャッシュに入れず、使うときに読む
                ("settings", layout::settings(), false),
            ] {
                match stem.strip_prefix(prefix) {
                    Some("") if cached => return PathKind::Data,
                    Some(rest) if !rest.is_empty() => return PathKind::ConflictCopy { original },
                    _ => {}
                }
            }
            PathKind::Other
        }
        layout::PAPERS | layout::ANNOTATIONS => {
            match name.strip_suffix(".json").and_then(leading_uuid) {
                Some((_, "")) => PathKind::Data,
                Some((id, _)) => PathKind::ConflictCopy {
                    original: if dir == layout::PAPERS {
                        layout::paper(id)
                    } else {
                        layout::annotations(id)
                    },
                },
                None => PathKind::Other,
            }
        }
        // テキストと閲覧状態は作り直せるか、1台しか書かないので、余分なコピーは無視する
        layout::TEXTS => {
            let valid = name
                .strip_suffix(".txt")
                .and_then(leading_uuid)
                .is_some_and(|(_, rest)| {
                    rest.is_empty()
                        || rest
                            .strip_prefix('.')
                            .and_then(leading_uuid)
                            .is_some_and(|(_, r)| r.is_empty())
                });
            if valid {
                PathKind::Data
            } else {
                PathKind::Other
            }
        }
        _ if dir.starts_with("state/") => match name.strip_suffix(".json").and_then(leading_uuid) {
            Some((_, "")) => PathKind::Data,
            _ => PathKind::Other,
        },
        _ => PathKind::Other,
    }
}

/// 新しい方。更新日時が同じなら、内容で順序を決めて端末によらず同じ結果にする。
fn newer<T: serde::Serialize>(a: T, b: T, at: impl Fn(&T) -> Timestamp) -> (T, T) {
    let key = |x: &T| (at(x), serde_json::to_string(x).unwrap_or_default());
    if key(&a) >= key(&b) { (a, b) } else { (b, a) }
}

fn union<T: serde::Serialize, K: Ord>(
    a: Vec<T>,
    b: Vec<T>,
    id: impl Fn(&T) -> K,
    at: impl Fn(&T) -> Timestamp,
) -> Vec<T> {
    let mut map: BTreeMap<K, T> = BTreeMap::new();
    for item in a.into_iter().chain(b) {
        let merged = match map.remove(&id(&item)) {
            Some(prev) => newer(prev, item, &at).0,
            None => item,
        };
        map.insert(id(&merged), merged);
    }
    map.into_values().collect()
}

/// 項目は新しい方を採用する。メモは、メモの日時で比べる。紐付きPDFは、片方で追加したものが
/// 失われないように両方残す。
pub fn merge_papers(a: Paper, b: Paper) -> Paper {
    let (mut win, lose) = newer(a, b, |p| p.updated_at);
    let at = |f: &PaperFile| f.deleted_at.unwrap_or(f.added_at);
    win.attachments = union(
        win.attachments,
        lose.attachments,
        |f| f.id,
        |f| f.deleted_at.unwrap_or(f.added_at),
    );
    for f in lose.files {
        match win.files.iter_mut().find(|w| w.id == f.id) {
            Some(w) if at(w) < at(&f) => *w = f,
            // 同じPDFなら、名前（path）も新しい方の論文に合わせる
            Some(_) => {}
            None => win.files.push(f),
        }
    }
    win.memo = match (win.memo, lose.memo) {
        (Some(a), Some(b)) => Some(newer(a, b, |m| m.updated_at).0),
        (a, b) => a.or(b),
    };
    // 訳文は、足しても `updated_at` を変えないので、片方にしかなければそれを使う
    win.title_ja = translated(win.title_ja, lose.title_ja);
    win.abstract_ja = translated(win.abstract_ja, lose.abstract_ja);
    win
}

/// `b` を使うのは、`a` がないときと、`a` がWeb版の仮の訳文のとき。
fn translated(a: Option<Translated>, b: Option<Translated>) -> Option<Translated> {
    match (a, b) {
        (Some(a), Some(b)) if b.yields_to(&a) => Some(a),
        (a, b) => b.or(a),
    }
}

/// マークごとに新しい方を採用する。
pub fn merge_marks(a: MarkSet, b: MarkSet) -> MarkSet {
    MarkSet {
        marks: union(a.marks, b.marks, |m| m.id, |m| m.updated_at),
        ..a
    }
}

/// 両方の訳文を残す。同じ論文なら、どの端末でも同じ方を選ぶ。
pub fn merge_titles(mut a: TranslatedTitles, b: TranslatedTitles) -> TranslatedTitles {
    let key = |t: &Translated| (t.source_sha256.clone(), !t.is_draft(), t.text.clone());
    for (id, title) in b.titles {
        match a.titles.get(&id) {
            Some(old) if key(old) >= key(&title) => {}
            _ => drop(a.titles.insert(id, title)),
        }
    }
    a
}

pub fn merge_settings(a: SharedSettings, b: SharedSettings) -> SharedSettings {
    newer(a, b, |s| s.updated_at).0
}

/// 注釈ごとに新しい方を採用する。
pub fn merge_annotations(a: AnnotationSet, b: AnnotationSet) -> AnnotationSet {
    AnnotationSet {
        annotations: union(
            a.annotations,
            b.annotations,
            |x| x.id.clone(),
            |x| x.updated_at,
        ),
        ..a
    }
}

/// ラベルごとに新しい方を採用する。
pub fn merge_labels(a: LabelSet, b: LabelSet) -> LabelSet {
    LabelSet {
        labels: union(a.labels, b.labels, |l| l.id, |l| l.updated_at),
        ..a
    }
}

/// 競合コピーを元のファイルに統合する。コピーは消さずに `conflicts/` へ移す。
pub async fn resolve(repo: &Repository, c: &ConflictCopy) -> Result<()> {
    match c.original.parent().as_str() {
        layout::PAPERS => merge_into(repo, c, merge_papers).await?,
        layout::ANNOTATIONS => merge_into(repo, c, merge_annotations).await?,
        _ if c.original == layout::settings() => merge_into(repo, c, merge_settings).await?,
        _ if c.original == layout::marks() => merge_into(repo, c, merge_marks).await?,
        _ if c.original == layout::titles() => merge_into(repo, c, merge_titles).await?,
        _ => merge_into(repo, c, merge_labels).await?,
    }
    let raw = repo.storage().read(&c.copy).await?;
    let backup = layout::dir(layout::CONFLICTS).join(&format!(
        "{}-{}",
        now().format("%Y%m%dT%H%M%S%3f"),
        c.copy.file_name()
    ))?;
    repo.storage().write_atomic(&backup, &raw).await?;
    repo.storage().remove(&c.copy).await
}

async fn merge_into<T>(repo: &Repository, c: &ConflictCopy, merge: fn(T, T) -> T) -> Result<()>
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let copy: T = repo.read_json(&c.copy).await?;
    let merged = match repo.read_json_opt(&c.original).await? {
        Some(original) => merge(original, copy),
        None => copy,
    };
    repo.write_json(&c.original, &merged).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01941f29-7c00-7000-8000-000000000001";

    fn kind(s: String) -> PathKind {
        classify(&RelPath::new(s).unwrap())
    }

    #[test]
    fn recognizes_conflict_copies_of_each_service() {
        let id = Uuid::parse_str(ID).unwrap();
        assert_eq!(kind(format!("papers/{ID}.json")), PathKind::Data);
        for suffix in [
            " (1)",
            " (KYU's conflicted copy 2026-12-24)",
            " (競合コピー)",
            "-DESKTOP-ABC123",
        ] {
            assert_eq!(
                kind(format!("papers/{ID}{suffix}.json")),
                PathKind::ConflictCopy {
                    original: layout::paper(id)
                }
            );
        }
        assert_eq!(
            kind("labels (1).json".into()),
            PathKind::ConflictCopy {
                original: layout::labels()
            }
        );
        assert_eq!(kind("marks.json".into()), PathKind::Data);
        assert_eq!(kind("titles.ja.json".into()), PathKind::Data);
        assert_eq!(
            kind("titles.ja (1).json".into()),
            PathKind::ConflictCopy {
                original: layout::titles()
            }
        );
        assert_eq!(kind("settings.json".into()), PathKind::Other);
        assert_eq!(kind("papers/memo.json".into()), PathKind::Other);
        assert_eq!(kind(format!("texts/{ID}.{ID}.txt")), PathKind::Data);
        assert_eq!(
            kind(format!("papers/{}.json", "あ".repeat(20))),
            PathKind::Other
        );
    }

    #[test]
    fn merge_does_not_depend_on_order() {
        let mut a = Paper::new(Biblio {
            title: "A".into(),
            ..Default::default()
        });
        let mut b = a.clone();
        b.biblio.title = "B".into();
        assert_eq!(
            merge_papers(a.clone(), b.clone()),
            merge_papers(b.clone(), a.clone())
        );
        a.updated_at = touch(a.updated_at);
        assert_eq!(merge_papers(b, a).biblio.title, "A");
    }

    #[test]
    fn a_translation_survives_a_later_change_of_the_paper() {
        let old = Paper::new(Biblio {
            title: "A".into(),
            ..Default::default()
        });
        let (mut a, mut b) = (old.clone(), old);
        a.title_ja = Some(Translated::new("A", "あ", "m"));
        b.is_read_later = true;
        b.updated_at = touch(b.updated_at);
        let merged = merge_papers(a.clone(), b.clone());
        assert_eq!(merged.translated_title(), Some("あ"));
        assert!(merged.is_read_later);
        // Web版の仮の訳文より、きちんと訳したものを残す
        b.title_ja = Some(Translated::new("A", "い", BROWSER_MODEL));
        for merged in [
            merge_papers(a.clone(), b.clone()),
            merge_papers(b.clone(), a.clone()),
        ] {
            assert_eq!(merged.translated_title(), Some("あ"));
        }
        // 題名が変わったら、前の訳文は使わない
        b.biblio.title = "B".into();
        assert_eq!(merge_papers(b, a).translated_title(), None);
    }

    #[test]
    fn a_memo_survives_a_later_change_of_the_paper() {
        let old = Paper::new(Biblio::default());
        let (mut a, mut b) = (old.clone(), old);
        a.set_memo("memo");
        b.is_read_later = true;
        b.updated_at = touch(touch(a.updated_at));
        let merged = merge_papers(b.clone(), a.clone());
        assert_eq!((merged.memo(), merged.is_read_later), ("memo", true));
        // 後から消したメモは戻らない
        b.memo = a.memo.clone();
        b.set_memo("");
        assert_eq!(merge_papers(a, b).memo(), "");
    }
}
