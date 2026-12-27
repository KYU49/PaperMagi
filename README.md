# PaperMagi

自分のクラウド同期フォルダ（Google Drive / OneDrive / Dropboxなど）にデータを置く、論文管理ソフトです。開発者のサーバーにはデータを保存しません。

画面での整理、PDFの表示と検索、ハイライトとメモができます。論文の内容について、手元のAI（llama-server、LM Studio、Ollamaなど）に質問できます。本文を日本語に翻訳して、PDF上で原文と切り替えられます。論文リストの題名と、抄録も翻訳できます。引用のコピー、Wordへの引用と文献一覧の挿入（Windows）、BibTeX・RIS・CSL-JSONの取り込みと書き出し、Mendeley Desktopからのハイライトとコメントごとの引っ越しもできます。Excelなど、PDF以外のファイルも論文に付けられます。ハイライトとメモはPDF自体に書き込むので、他のアプリでも見られます。進み具合は [docs/roadmap.md](docs/roadmap.md)、仕様は [docs/spec.md](docs/spec.md) にあります。

## ダウンロード

[Releases](https://github.com/KYU49/PaperMagi/releases/latest) から `PaperMagi-<版>.zip` をダウンロードし、好きな場所に展開して `PaperMagi.exe` を開きます（Windows 10・11の64ビット版）。名前に `needs-vcredist` が付いたものは、VC++のランタイムを含まない版です。[Microsoft Visual C++ 再頒布可能パッケージ](https://aka.ms/vs/17/release/vc_redist.x64.exe)が入っているPCで動きます。署名のないアプリなので、初めて開くときにWindowsの警告が出たら「詳細情報」→「実行」を押します。

ほかのOSで使うときや、自分で作るときは、次の手順でビルドします。

## デスクトップ版を動かす

Rust 1.100以降（`rustup update stable`）とPythonが必要です。**最初は、同期フォルダではなく試験用の空のフォルダで試してください。**

```sh
python tools/fetch_pdfium.py    # 最初の1回だけ。PDFの表示に使う部品を取得する
cargo run --release -p papermagi-desktop
```

Linuxでは、`libxkbcommon-dev` `libxkbcommon-x11-dev` `libwayland-dev` `libfontconfig-dev` とVulkanのドライバーも必要です。

### 本文の翻訳

[llama.cpp](https://github.com/ggml-org/llama.cpp/releases/tag/b13368)（b13368で確認）をダウンロードして展開し、設定の「翻訳」で `llama-server` の場所を選びます。翻訳モデル（PLaMo 3 Translate、または商用利用に制限のないHy-MT3）は同じ画面からダウンロードできます。自分で用意したGGUFファイルを使うときは、入っているフォルダを「モデルの保存先」に指定します。

## Web版を動かす

https://papermagi.ejapon.icu を、PC版のChromeかEdgeで開くと使えます。論文のデータは、このサイトには送られません。自分で動かすときは、次のようにします。

デスクトップ版と同じ同期フォルダを、PC版のChromeかEdgeで開けます。フォルダを開けないブラウザでは、Google Driveに直接つなぎます。AIチャットはできません。

本文・題名・抄録の翻訳には、Chromeに内蔵された翻訳を使います（PC版のChrome 138以降）。最初の翻訳のときに、Chromeが翻訳のデータをダウンロードします。デスクトップ版に翻訳モデルを用意してあれば、その論文を開いたときに訳し直して上書きします。

ビルドには、Rust、Python、Node.jsと、wasm32に対応したclang（LLVMかAndroid NDK）が必要です。

```sh
rustup target add wasm32-unknown-unknown
python tools/build_web.py --out papermagi-web
python papermagi-web/serve_web.py    # 自分のPCの中だけで配り、ブラウザで開く
```

`papermagi-web/files` は静的なファイルだけなので、HTTPSのWebサイトに置いても動きます。論文のデータがそのサイトに送られることはありません。

## Android版を動かす

Android 11以降（64ビット）のスマホとタブレットで、論文の整理、検索、PDFの表示、注釈、引用、取り込み、訳文の表示ができます。ほかのアプリの「共有」から、PDFやDOIを追加できます。AIチャットと翻訳の実行はできません。

ビルドには、Rust、Python、Android Studio（SDKとNDK）が必要です。

```sh
rustup target add aarch64-linux-android
python tools/build_android.py --out papermagi-android
```

できた `PaperMagi.apk` をスマホに送って開くと、インストールできます。Google Driveにつなぐときは、先にデスクトップ版で設定を済ませ、「接続の設定を書き出す」で作ったファイルを読み込みます。

## Google Driveに直接つなぐ

同期アプリを入れていないPCでも、Google Driveの中のライブラリを直接読み書きできます。開始画面か設定の「Google Driveに接続」を押し、画面の手順に沿って設定します。自分のGoogle Cloudにログイン用の設定を作るので、開発者のサーバーは通りません。Googleアカウントだけで、無料の範囲で使えます。

一度ログインすれば、次からは自動でつながります。共用のPCでWeb版を使うときは、ログインの画面で「ログインしたままにする」を外してください。

手元で試すときは、模擬のGoogleを使えます（`tools/fake_google.ts` の説明を参照）。

## プロキシを使うネットワーク

デスクトップ版は、OSのプロキシ設定をそのまま使います。使わないときや、手動で指定するときは、設定の「ネットワーク」で変えられます。自動構成スクリプトには対応していません。Web版は、ブラウザの設定を使います。

## コマンドで試す

Rust 1.94以降で動きます。

```sh
cargo build --release
mkdir test-library

papermagi="target/release/papermagi --library test-library"   # PowerShellでは毎回書く
$papermagi import-mendeley --apply      # Mendeley Desktopから取り込む
$papermagi import paper.pdf             # PDFを取り込む
$papermagi add 10.1038/nature12373      # DOIかPMIDで登録する
$papermagi add-file library.bib        # BibTeX / RIS / CSL-JSONから登録する
$papermagi find-pdf <論文のID>          # 無料で公開されているPDFを探して追加する
$papermagi list "siRNA 送達"            # 一覧と全文検索
$papermagi label <論文のID> RNA/siRNA   # ラベルを付ける
$papermagi filename                     # PDFの名前の書式とプリセットを見る
$papermagi filename title-year-journal  # 書式を変える
$papermagi rename-pdfs                  # 既存のPDFの変更予定を見る（--apply で実行）
```

## AIエージェントから使う

論文の検索と本文の読み取りができる、MCPサーバー（読み取り専用）があります。アプリで最後に開いたフォルダを使います。`--library` で指定もできます。

```sh
cargo build --release -p papermagi-mcp
claude mcp add papermagi "<このフォルダ>/target/release/papermagi-mcp" -s user   # Claude Codeの場合
```

`papermagi-mcp` をアプリと同じフォルダに置くと、設定の「AI」から登録用のコマンドをコピーできます。

## 開発

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

公開用のファイルは `python tools/release.py` で作ります。

## ライセンス

[AGPL-3.0](LICENSE)。使っているものには、それぞれのライセンスがあります。

- 引用の書式（`core/assets/csl/`）: [Citation Style Language](https://citationstyles.org/) プロジェクトによるもので、CC BY-SA 3.0
- PDFium（PDFの表示）: BSD-3-ClauseとApache-2.0
- Lucide（アイコン）: ISC
- そのほかの部品: MIT、Apache-2.0、MPL-2.0など。配布用のzipの `licenses/` に全文を入れています

翻訳とAIチャットのモデルは含まれていません。アプリからダウンロードするときに、それぞれの利用条件に従ってください。
