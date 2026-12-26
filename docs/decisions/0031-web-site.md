# 0031: Web版の公開

**状態:** 採用（2026-12-26）。`web/wrangler.jsonc`、`web/_headers`、`web/https.js`、`tools/deploy_web.py`

- **https://papermagi.ejapon.icu に、Cloudflare Workersの静的なファイルとして置く。** サーバーでデータを受け取る処理はない。論文は利用者の同期フォルダとブラウザの中だけにあり、このサイトには送られない。
- **`tools/deploy_web.py` で手元から公開する。** GitHub Actionsは使わない。公開用のファイルと同じく、ユーザー名を含むパスを取り除き、残っていれば止める。ライセンスの全文も `licenses/` に置く。
- **`http://` で開かれたら `https://` に移す（`https.js`）。** HTTPでは、ブラウザがフォルダの読み書きを許さない。Cloudflareの「常にHTTPSを使用」はドメイン全体の設定で、ほかのサイトにも影響するので使わない。
- **入口は1つにする。** ブラウザは、フォルダの許可と設定をアドレスごとに覚える。`workers.dev` のアドレスは止める。アドレスを変えると、利用者は設定をやり直すことになる。
- **ページには `no-transform` を付ける。** 付けないと、Cloudflareが自分のスクリプトを差し込む。アプリの制限（CSP）で実行はされないが、配るものを手元のビルドと同じに保つ。
