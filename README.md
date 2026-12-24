# PaperMagi

自分のクラウド同期フォルダ（Google Drive / OneDrive / Dropboxなど）にデータを置く、論文管理ソフトです。開発者のサーバーにはデータを保存しません。

現在はPhase 1（コア機能と動作確認用CLI）まで実装しています。画面はまだありません。進み具合は [docs/roadmap.md](docs/roadmap.md)、仕様は [docs/spec.md](docs/spec.md) にあります。

## 試す

Rust 1.89以降が必要です。**最初は、同期フォルダではなく試験用の空のフォルダで試してください。**

```sh
cargo build --release
mkdir test-library

papermagi="target/release/papermagi --library test-library"   # PowerShellでは毎回書く
$papermagi import paper.pdf             # PDFを取り込む
$papermagi add 10.1038/nature12373      # DOIかPMIDで登録する
$papermagi list "siRNA 送達"            # 一覧と全文検索
$papermagi label <論文のID> RNA/siRNA   # ラベルを付ける
$papermagi filename                     # PDFの名前の書式とプリセットを見る
$papermagi filename title-year-journal  # 書式を変える
$papermagi rename-pdfs                  # 既存のPDFの変更予定を見る（--apply で実行）
```

## 開発

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```
