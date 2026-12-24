// Google Driveとの通信と、アクセストークンの管理。Rustの `web/src/drive.rs` から呼ばれる。
//
// トークンはメモリだけに置く。ブラウザの保存領域には書かない。

import type { DriveSettings } from "../config";

/** 1回の通信を待つ時間（ミリ秒）。大きなPDFのアップロードにも使う。 */
const TIMEOUT = 300_000;
/** 期限のこの時間（ミリ秒）前に、取り直す。 */
const MARGIN = 60_000;

/** 開発中だけ、Googleの代わりに手元の模擬サーバーへ送る。 */
const target = (url: string) => {
  const fake = import.meta.env.DEV && import.meta.env.VITE_GOOGLE;
  return fake ? url.replace("https://www.googleapis.com", fake) : url;
};

export interface WorkerState {
  /** まだ登録していないシークレットの名前。 */
  missing: string[];
  /** このページのアドレスが `ALLOWED_ORIGIN` に入っているか。 */
  origin: boolean;
}

export class Drive {
  private access?: { token: string; until: number };
  private asking?: Promise<string>;
  /** ログインした直後。ここでCookieが届かなければ、ブラウザが止めている。 */
  fresh = false;

  constructor(
    readonly settings: DriveSettings,
    private signedOut: () => void,
  ) {}

  /** Workerを使わないとき、画面側で受け取ったトークンを入れる。 */
  accept(token: string, seconds: number) {
    this.access = { token, until: Date.now() + seconds * 1000 };
  }

  async token(renew: boolean): Promise<string> {
    if (renew) this.access = undefined;
    if (this.access && Date.now() < this.access.until - MARGIN) return this.access.token;
    // 同時にいくつも通信しているので、1回だけ取り直す
    this.asking ??= this.ask().finally(() => (this.asking = undefined));
    return this.asking;
  }

  private async ask(): Promise<string> {
    const fail = (code: string): never => {
      this.signedOut();
      throw code;
    };
    const { worker_url } = this.settings;
    if (!worker_url) return fail("expired");
    const response = await fetch(`${worker_url}/auth/refresh`, {
      method: "POST",
      credentials: "include",
      signal: AbortSignal.timeout(30_000),
    });
    const body = await response.json().catch(() => ({ error: `HTTP ${response.status}` }));
    if (body.access_token) {
      this.fresh = false;
      this.accept(body.access_token, body.expires_in);
      return body.access_token;
    }
    if (body.error === "no_cookie") return fail(this.fresh ? "cookie" : "expired");
    if (response.status === 401) return fail(body.error);
    throw body.error ?? `HTTP ${response.status}`;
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

  async logout() {
    this.access = undefined;
    const { worker_url } = this.settings;
    if (!worker_url) return;
    await fetch(`${worker_url}/auth/logout`, { method: "POST", credentials: "include" });
  }
}

/** WorkerのURLを開いて、足りない設定を調べる。PaperMagi用のWorkerでなければ `null`。 */
export async function askWorker(url: string): Promise<WorkerState | null> {
  try {
    const response = await fetch(url, { signal: AbortSignal.timeout(15_000) });
    const body = await response.json();
    return body.service === "papermagi-oauth-proxy" ? body : null;
  } catch {
    return null;
  }
}
