# papermagi-oauth-proxy

PaperMagiのWeb版が、Google Driveへのログインを保つためのCloudflare Workerです。自分のCloudflareアカウントに置いて、自分だけで使います。

Googleのログインを更新する鍵（リフレッシュトークン）を暗号化し、ブラウザの `HttpOnly` のCookieに入れます。ページのプログラムからは読めません。論文のデータは、このWorkerを通りません。

## 置き方

アプリの「Google Driveに接続」の手順3〜5に沿って進めます。手順には、登録する値のコピーボタンがあります。

コマンドで置くときは、このフォルダで次を実行します。

```sh
npm install
npx wrangler deploy
npx wrangler secret put GOOGLE_CLIENT_ID
npx wrangler secret put GOOGLE_CLIENT_SECRET
npx wrangler secret put ALLOWED_ORIGIN
npx wrangler secret put COOKIE_SECRET
```

| 名前 | 内容 |
|---|---|
| `GOOGLE_CLIENT_ID` | Google Cloudで作った「ウェブ アプリケーション」のクライアントID |
| `GOOGLE_CLIENT_SECRET` | 同じクライアントのシークレット |
| `ALLOWED_ORIGIN` | Web版を開くアドレス（`http://127.0.0.1:38417` など）。複数あるときは `,` で区切る |
| `COOKIE_SECRET` | 64文字のランダムな16進数。変えると、全員がログインし直すことになる |

Google Cloudの「承認済みのリダイレクト URI」には、`https://<WorkerのURL>/auth/callback` を登録します。

WorkerのURLをブラウザで開くと、足りない値の名前が `missing` に出ます。

## 確かめる

```sh
node --test test/proxy.test.ts
```
