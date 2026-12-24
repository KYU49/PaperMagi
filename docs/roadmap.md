# 進み具合

## Phase 1: Core & Storage

- [x] `StorageBackend` / `SyncCoordinator`
- [x] JSONの読み書きと、SQLiteキャッシュ（FTS5）
- [x] 競合コピーの統合
- [x] PDFの取り込み、DOI / PMIDの検出、重複検知、統合
- [x] 書誌情報の取得（Crossref / PubMed / Semantic Scholar）
- [x] PDFの名前の書式（プリセットと自作の書式）
- [x] `AGENTS.md` の自動生成
- [x] 動作確認用CLI
- [ ] **実際のAPIとの通信確認**（`10.1038/nature12373` を使う。保存した応答でのテストは `core/tests/crossref_real.rs`）
- [x] wasm32でのビルド確認（2026-12-24時点で成功。以後は手元で確認する）
- [ ] macOSでのテスト（WindowsとLinuxは成功）
- [ ] 実際の論文と同期フォルダでの確認

## Phase 2に引き継ぐこと

- **テキスト抽出をpdfiumに置き換える。** `pdf-extract` は、文字コードの対応表をPDFに埋め込まず、`UniJIS-UCS2-H` などの定義済みCMapを名前で指定しているPDFを読めない。LibreOfficeなどが作る、対応表を埋め込んだ日本語PDFは読める（`core/tests/fixtures/japanese.pdf` で再現する）。置き換えたら、テキストのない論文を抽出し直す。
- PDFの名前の書式を選ぶ設定画面。`rename_all_pdfs(true)` で変更前の予定を見せる。
- PDFへの注釈の書き込みと読み取り（注意点は `decisions/0003-pdf-identity.md`）。
- フォルダの変更監視。今は `Library::sync` を呼んだときに調べる。
