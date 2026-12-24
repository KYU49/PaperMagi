# 進み具合

## Phase 1: Core & Storage

- [x] `StorageBackend` / `SyncCoordinator`
- [x] JSONの読み書きと、SQLiteキャッシュ（FTS5）
- [x] 競合コピーの統合
- [x] PDFの取り込み、DOI / PMIDの検出、重複検知、統合
- [x] 書誌情報の取得（Crossref / PubMed / Semantic Scholar）
- [x] `AGENTS.md` の自動生成
- [x] 動作確認用CLI
- [ ] **実際のAPIとの通信確認**（これまでは固定の応答でテストしただけ）
- [ ] **wasm32でのビルド確認**（CIで確認する設定だけ入れてある）
- [ ] 実際の論文と同期フォルダでの確認

## Phase 2に引き継ぐこと

- **テキスト抽出をpdfiumに置き換える。** `pdf-extract` は日本語PDFの一部を読めない（`core/tests/fixtures/japanese.pdf` で再現する）。置き換えたら、テキストのない論文を抽出し直す。
- PDFへの注釈の書き込みと読み取り（注意点は `decisions/0003-pdf-identity.md`）。
- フォルダの変更監視。今は `Library::sync` を呼んだときに調べる。
