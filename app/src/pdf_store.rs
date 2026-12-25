//! Google Driveから取得したPDFを、端末に残しておく場所。いつ消えても、取得し直せる。

use papermagi_core::{pdf::sha256_hex, storage::drive::BlobStore};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct DiskStore {
    dir: PathBuf,
    /// 残しておく合計の大きさ（バイト）。超えたら、長く使っていないものから消す。
    limit: u64,
}

impl DiskStore {
    pub fn new(dir: impl Into<PathBuf>, limit: u64) -> Self {
        Self {
            dir: dir.into(),
            limit,
        }
    }

    fn path(&self, revision: &str) -> PathBuf {
        // 版の名前には、ファイル名に使えない文字が入ることがある
        self.dir.join(sha256_hex(revision.as_bytes()))
    }

    /// `new` は今入れたもの。上限より大きくても残す。
    fn trim(&self, new: &Path) -> std::io::Result<()> {
        let mut files = vec![];
        for f in fs::read_dir(&self.dir)? {
            let f = f?;
            let m = f.metadata()?;
            files.push((m.modified()?, m.len(), f.path()));
        }
        files.sort();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        for (_, size, path) in files {
            if total <= self.limit {
                break;
            }
            // 更新日時は環境によって粗いので、順番では見分けない
            if path == new {
                continue;
            }
            fs::remove_file(path)?;
            total -= size;
        }
        Ok(())
    }

    fn write(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        // 途中で終わったファイルを、後で読まないようにする
        let part = path.with_extension("part");
        fs::write(&part, data)?;
        fs::rename(part, path)?;
        self.trim(path)
    }
}

impl BlobStore for DiskStore {
    fn get(&self, revision: &str) -> Option<Vec<u8>> {
        let path = self.path(revision);
        let data = fs::read(&path).ok()?;
        // 使ったものを、消す順番の後ろに回す
        if let Ok(f) = fs::File::options().append(true).open(path) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(data)
    }

    fn put(&self, revision: &str, data: &[u8]) {
        let path = self.path(revision);
        if !path.exists() {
            // 残せなくても、読むことはできる
            let _ = self.write(&path, data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_oldest() {
        let dir = std::env::temp_dir().join(format!("papermagi-store-{}", uuid::Uuid::now_v7()));
        let s = DiskStore::new(&dir, 25);
        s.put("a", &[1; 10]);
        s.put("b/:", &[2; 10]);
        for (name, age) in [("a", 100), ("b/:", 50)] {
            let f = fs::File::options().append(true).open(s.path(name)).unwrap();
            let at = SystemTime::now() - std::time::Duration::from_secs(age);
            f.set_modified(at).unwrap();
        }
        // 読んだものは、新しいものとして扱う
        assert_eq!(s.get("a").unwrap(), [1; 10]);
        s.put("c", &[3; 10]);
        assert!(s.get("b/:").is_none());
        assert!(s.get("a").is_some() && s.get("c").is_some());
        // 上限より大きくても、今開いているものは残す
        s.put("d", &[4; 100]);
        assert!(s.get("d").is_some() && s.get("a").is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
