# 0022: Android版

**状態:** 採用（2026-12-25）。`android/`、`app/`、`tools/build_android.py`

- **画面はKotlin（Jetpack Compose）、中身はRust。** `android/core` が、UniFFIで `core` と `pdf` をKotlinにつなぐ。画面からの操作は、Web版と同じJSONの命令（`app/src/ops.rs` の `Op`）を使う。操作を足すときに、画面ごとに作り直さずに済む。
- **`app` クレートに、Web版・デスクトップ版・Android版で共通の処理をまとめる。** 画面からの操作（`ops`）、Google Driveへのログイン（`drive`）、取得したPDFの保管（`pdf_store`）。
- **端末の中のフォルダは、普通のパスで開く**（「すべてのファイルへのアクセス」の許可を使う）。Androidの標準の方法（SAF）は、1つのファイルを調べるたびに別のアプリに問い合わせるので、論文が増えると遅い。名前の変更を途中で切れないようにする方法もない。この許可はGoogle Playの審査が厳しいので、ストアで配るときは見直す。`StorageBackend` を別に作れば、SAFにも替えられる。
- **普段はGoogle Driveへの直接の接続を勧める。** AndroidのGoogle Driveアプリは、PCと違ってフォルダを端末に同期しない。取得したPDFは端末に残し、上限を超えたら古いものから消す。
- **Google Cloudの設定（手順1〜3）は、デスクトップ版で済ませてもらう。** クライアントIDは「接続の設定を書き出す」のファイルで読み込める。クライアントシークレットは、これまでと同じく書き出さないので、手で入れる。
- **ログインの控えは、Androidの鍵の保管庫（Keystore）で暗号化して保存する。**
- **ログインの間だけ、通知のある処理（`LoginService`）を動かす。** ブラウザを開くとアプリが裏に回り、Androidに止められると、ログインの結果を受け取れない。
- **Rustに渡す環境変数は `set_environment` で設定する。** arm64のライブラリを変換して動かす端末では、Kotlinの `Os.setenv` が届かない。
- **pdfiumは1つのプロセスで1回だけ始める。** 保存先を切り替えても、同じものを使う。
- 64ビットのArm（`arm64-v8a`）と、Android 11以降だけに対応する。
- 配布用のAPKも、今は開発用の鍵で署名する。ストアで配るときに、鍵を用意する。別のPCで作ったAPKで上書きするには、先にアプリを消す必要がある（論文は同期フォルダにあるので消えない）。
- **できないこと:** AIチャット、翻訳の実行（デスクトップ版で作った訳文は表示できる）、Wordとの連携、オフラインでのGoogle Driveの閲覧。
- 確認: `python tools/build_android.py --dev --install`。模擬のGoogleにつなぐときは、`adb reverse tcp:8790 tcp:8790` と `adb shell setprop debug.papermagi.google http://127.0.0.1:8790`（開発用のビルドだけ）。
