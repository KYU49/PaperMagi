// Google Driveとの通信と、アクセストークンの管理。Rustの `web/src/drive.rs` から呼ばれる。
//
// アクセストークンはWorkerのメモリだけに置く。リフレッシュトークンは、「ログインしたままにする」
// ときだけ、暗号化して保存する（`vault.ts`）。どちらも画面側には渡さない。

import { read_tokens, refresh_form, WebLogin } from "./pkg/papermagi_web.js";
import { forgetLogin, loadLogin, loadSecret, saveLogin, saveSecret } from "./vault";

/** 1回の通信を待つ時間（ミリ秒）。大きなPDFのアップロードにも使う。 */
const TIMEOUT = 300_000;
/** 期限のこの時間（ミリ秒）前に、取り直す。 */
const MARGIN = 60_000;

/** 開発中だけ、Googleの代わりに手元の模擬サーバーへ送る。 */
const target = (url: string) => {
  const fake = import.meta.env.DEV && import.meta.env.VITE_GOOGLE;
  return fake ? url.replace(/^https:\/\/(www\.googleapis|oauth2\.googleapis|accounts\.google)\.com/, fake) : url;
};

export class Drive {
  private access?: { token: string; until: number };
  private asking?: Promise<string>;
  /** 進めているログイン。 */
  private login?: { web: WebLogin; secret: string; stay: boolean };
  /** アクセストークンを取り直すのに使うもの。 */
  private session?: { secret: string; refresh: string };

  constructor(
    readonly clientId: string,
    private signedOut: () => void,
  ) {}

  /** ログインしてあるか。前のログインを保存してあれば、それを使う。 */
  async ready(): Promise<boolean> {
    if (!this.session) {
      const [secret, refresh] = await Promise.all([
        loadSecret(this.clientId),
        loadLogin(this.clientId),
      ]);
      if (secret && refresh) this.session ??= { secret, refresh };
    }
    return this.session !== undefined;
  }

  /**
   * ログインの画面のアドレス。`stay` なら、次に開いたときもログインしたままにする。
   * `secret` がなければ、保存してあるものを使う。
   */
  async begin(redirect: string, stay: boolean, secret?: string): Promise<string> {
    const found = secret || (await loadSecret(this.clientId));
    if (!found) throw "no_secret";
    this.login?.web.free();
    this.login = { web: new WebLogin(this.clientId, redirect), secret: found, stay };
    return target(this.login.web.url());
  }

  /** ログインの画面から戻ってきたら、トークンをもらう。 */
  async finish(query: string) {
    const { login } = this;
    if (!login) throw "expired";
    this.login = undefined;
    try {
      const response = await this.post(login.web.exchange(query, login.secret));
      const t = JSON.parse(read_tokens(new Uint8Array(await response.arrayBuffer())));
      if (!t.refresh) throw "expired";
      this.session = { secret: login.secret, refresh: t.refresh };
      this.accept(t.token, t.seconds);
    } finally {
      login.web.free();
    }
    // 間違ったものを残さないように、使えると分かってから保存する
    await saveSecret(this.clientId, login.secret);
    if (login.stay) await saveLogin(this.clientId, this.session.refresh);
    else await forgetLogin(this.clientId);
  }

  private accept(token: string, seconds: number) {
    this.access = { token, until: Date.now() + seconds * 1000 };
  }

  private post(form: string) {
    return fetch(target("https://oauth2.googleapis.com/token"), {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: form,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(30_000),
    });
  }

  async token(renew: boolean): Promise<string> {
    if (renew) this.access = undefined;
    if (this.access && Date.now() < this.access.until - MARGIN) return this.access.token;
    // 同時にいくつも通信しているので、1回だけ取り直す
    this.asking ??= this.ask().finally(() => (this.asking = undefined));
    return this.asking;
  }

  private async ask(): Promise<string> {
    await this.ready();
    const { session } = this;
    if (!session) {
      this.signedOut();
      throw "expired";
    }
    const response = await this.post(refresh_form(this.clientId, session.secret, session.refresh));
    const body = await response.json().catch(() => ({ error: `HTTP ${response.status}` }));
    if (body.access_token) {
      this.accept(body.access_token, body.expires_in);
      return body.access_token;
    }
    if (response.status === 400 || response.status === 401) {
      this.session = undefined;
      // 別のタブでログインし直していれば、そちらは残す
      if ((await loadLogin(this.clientId)) === session.refresh) await forgetLogin(this.clientId);
      this.signedOut();
    }
    throw body.error ?? `HTTP ${response.status}`;
  }

  async logout() {
    this.access = this.session = undefined;
    await forgetLogin(this.clientId);
  }

  async send(
    token: string,
    method: string,
    url: string,
    contentType?: string,
    body?: Uint8Array<ArrayBuffer>,
  ): Promise<[number, string | null, Uint8Array]> {
    const headers: Record<string, string> = { Authorization: `Bearer ${token}` };
    if (contentType) headers["Content-Type"] = contentType;
    const response = await fetch(target(url), {
      method,
      headers,
      body,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(TIMEOUT),
    });
    const data = new Uint8Array(await response.arrayBuffer());
    return [response.status, response.headers.get("Location"), data];
  }

  sleep(millis: number): Promise<void> {
    return new Promise((done) => setTimeout(done, millis));
  }
}
