# PaperMagi 開発メモ

ユーザー自身の同期フォルダにデータを置く論文管理ソフト。Rustの `core` を、Desktop（GPUI）・Web（wasm）・Android（UniFFIとJetpack Compose）で共有する。画面からの操作など、画面に近い共通の処理は `app` に置く。

- 仕様: `docs/spec.md` / 決定の理由: `docs/decisions/` / 進み具合と残作業: `docs/roadmap.md`
- 確認: `cargo test` と `cargo clippy --all-targets -- -D warnings`

- 最初に `python tools/fetch_pdfium.py` を実行する（`papermagi-pdf` のテストに必要）
- デスクトップ版: `cargo run -p papermagi-desktop -- <試験用フォルダ>`。Rust 1.100以降が必要。`cargo test` の対象には入らないので、変更したら `cargo clippy -p papermagi-desktop -- -D warnings` も実行し、画面で確かめる
- Web版: `python tools/build_web.py --dev` でRustの部分を作り、`cd web/app && npm run dev` で開く（http://127.0.0.1:5180/ 。`?opfs` を付けると、フォルダの代わりにブラウザの中の `test-library` を使う）。wasm32に対応したclangが必要（Android NDKのものを自動で探す）
- Android版: `python tools/build_android.py --dev --install` で作り、つないだ端末に入れる（`docs/decisions/0022-android.md`）。Android SDKとNDK、Android Studioが必要。`cargo test` の対象には入らないので、変更したら `cargo clippy -p papermagi-android -- -D warnings` も実行する
- Google Driveの確認: `node tools/fake_google.ts` で、模擬のGoogleを手元で動かす（使い方はファイルの先頭）
- Web版の公開: `python tools/deploy_web.py` で https://papermagi.ejapon.icu に出す（設定は `web/wrangler.jsonc`、`docs/decisions/0031-web-site.md`）
- Artifact版: `python tools/build_web.py --artifact` で `web/app/dist-artifact` に作る（`docs/decisions/0019-artifact.md`）
- Web版向けの確認: `cargo check -p papermagi-core --no-default-features --target wasm32-unknown-unknown`、`cd web/app && npm run check`。`core`、`pdf`、`web` を変えたら `build_web.py` も通す
- **GitHub Actionsを使わない。** 使用量を節約するため、テストは手元で実行する。`.github/workflows` を追加しない。
- 書誌取得の確認には、DOI `10.1038/nature12373` を使う。

## 守ること

1. **`StorageBackend` と `SyncCoordinator` を削除・統合しない。** 実装が1つでも、Web版とAndroid版のために意図的に分けている。同期フォルダに `std::fs` を使ってよいのは `core/src/storage/local_fs.rs` だけ。Traitを同期関数に変えない。
2. **同期フォルダにSQLiteを置かない。** `cache.sqlite` は端末ローカルに置き、消しても同期フォルダから作り直せる状態を保つ。
3. **PDFの識別には `PaperFile::id` を使う。** ハッシュは注釈の書き込みで、ファイル名は書誌情報や書式の変更で変わる。PDFを開くときは `Library::locate_pdf` か `read_pdf` を通し、`path` を直接開かない。`original_sha256` と `content_fingerprint` は取り込み後に更新しない。
4. **注釈の書き込みは追記だけにする。** PDF全体を書き直さない。書いた後の確認（`annotations::write`）を省かない。変えたら `tools/check_annotations.py` で他のソフトでも確かめる。
5. **同期フォルダのJSONは互換性を保つ。** 項目の追加は `#[serde(default)]` で行い、知らない項目（`extra`）は消さない。互換性のない変更では `SCHEMA_VERSION` を上げる。
6. **読めないJSONを空とみなして上書きしない。** 同期の途中かもしれない。
7. `cache::SCHEMA` か索引の方式を変えたら、版（`CACHE_VERSION` / `INDEX_VERSION`）を上げ、`agents_template.md` も直す。本文の入れ方を変えたときは `INDEX_VERSION` を上げる（`docs/decisions/0029-startup.md`）。
8. `AGENTS.md` の内容を端末ごとに変えない。起動のたびに書き換え合いになる。
9. 外部との通信は `core/src/net.rs` の `builder` か `SharedClient` を使う。`reqwest` を直接使うと、プロキシの設定が効かない（`docs/decisions/0020-proxy.md`）。

## 書き方

- コメントとドキュメントは日本語。
- 「正本」という語は使わない（多義的なため）。「元データ」などと書く。
- 仕様に関わる決定をしたら `docs/decisions/` に追加する。
- UIのスレッドで時間のかかる処理をしない。`Workspace::run` か `Session::spawn` で別のスレッドに渡す。
- **同じ機能のUI部品は共通化する。** 新しい部品を作る前に `desktop/src/ui.rs` を確認し、同じ役割のもの（ボタン、一覧の行、タブ、入力欄、ダイアログなど）があれば使うか広げる。色は `desktop/src/theme.rs`、寸法は `ui.rs` で定義し、画面ごとに書かない。Web版は `web/app/src/ui.tsx` と `styles.css`、Android版は `Ui.kt`。画面を変えるときは、全部を合わせる。
- **画面とエラーの文言をコードに直接書かない。** `locales/ja.toml` と `en.toml` の両方に足し、画面では `tr!`（Web版とAndroid版は `tr`）、それ以外では `t!` を使う（揃っていなければ `cargo test` が失敗する）。CLIとログは日本語のままでよい。ほかの言語は `tools/translate_locales.py` で訳す（`docs/decisions/0008-languages.md`）。
