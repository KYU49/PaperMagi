// PaperMagiのWeb版のために、Googleのログインを保つCloudflare Worker。
//
// ブラウザだけでは、長く使えるトークン（refresh_token）を安全に持てない。このWorkerが暗号化して
// Cookieに入れ、1時間だけ使えるアクセストークンと引き換える。論文のデータはここを通らない。
//
// 1つのファイルだけで動くようにしている。Cloudflareの画面に貼り付けてデプロイすることもできる。

interface Env {
  GOOGLE_CLIENT_ID?: string;
  GOOGLE_CLIENT_SECRET?: string;
  /** Web版のアドレス。複数あれば `,` で区切る。 */
  ALLOWED_ORIGIN?: string;
  COOKIE_SECRET?: string;
}

const SCOPE = "https://www.googleapis.com/auth/drive";
const AUTHORIZE = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN = "https://oauth2.googleapis.com/token";
const NAMES = ["GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET", "ALLOWED_ORIGIN", "COOKIE_SECRET"] as const;

// `__Host-` を付けると、HTTPSのこのホストだけのCookieになる
const LOGIN_COOKIE = "__Host-papermagi-login";
const TOKEN_COOKIE = "__Host-papermagi-token";
/** ログインの画面を進めるのに待つ時間（秒）。 */
const LOGIN_AGE = 600;
/** ブラウザが許すいちばん長い期間（400日）。使うたびに延びる。 */
const TOKEN_AGE = 34_560_000;

interface Login {
  state: string;
  verifier: string;
  back: string;
  at: number;
}

const encoder = new TextEncoder();

function base64url(bytes: Uint8Array): string {
  const text = btoa(String.fromCharCode(...bytes));
  return text.replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function fromBase64url(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text.replaceAll("-", "+").replaceAll("_", "/"));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

const random = () => base64url(crypto.getRandomValues(new Uint8Array(32)));

async function key(env: Env): Promise<CryptoKey> {
  const hash = await crypto.subtle.digest("SHA-256", encoder.encode(env.COOKIE_SECRET));
  return crypto.subtle.importKey("raw", hash, "AES-GCM", false, ["encrypt", "decrypt"]);
}

/** 暗号化する。`purpose` が違うと復号できないので、別の用途のCookieを流用できない。 */
async function seal(env: Env, purpose: string, text: string): Promise<string> {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const algorithm = { name: "AES-GCM", iv, additionalData: encoder.encode(purpose) };
  const data = await crypto.subtle.encrypt(algorithm, await key(env), encoder.encode(text));
  return `${base64url(iv)}.${base64url(new Uint8Array(data))}`;
}

/** 書き換えられているか、`COOKIE_SECRET` が変わっていれば `null`。 */
async function unseal(env: Env, purpose: string, sealed?: string): Promise<string | null> {
  const [iv, data] = sealed?.split(".") ?? [];
  if (!iv || !data) return null;
  try {
    const additionalData = encoder.encode(purpose);
    const algorithm = { name: "AES-GCM", iv: fromBase64url(iv), additionalData };
    const text = await crypto.subtle.decrypt(algorithm, await key(env), fromBase64url(data));
    return new TextDecoder().decode(text);
  } catch {
    return null;
  }
}

function cookie(request: Request, name: string): string | undefined {
  const all = (request.headers.get("Cookie") ?? "").split(/;\s*/);
  return all.find((c) => c.startsWith(`${name}=`))?.slice(name.length + 1);
}

const setCookie = (name: string, value: string, site: "Lax" | "None", age: number) =>
  `${name}=${value}; Path=/; HttpOnly; Secure; SameSite=${site}; Max-Age=${age}`;

const clearLogin = setCookie(LOGIN_COOKIE, "", "Lax", 0);
const clearToken = setCookie(TOKEN_COOKIE, "", "None", 0);

/** `ALLOWED_ORIGIN` のアドレス。パスまで書いてあってもよい。 */
function allowed(env: Env): URL[] {
  const list = (env.ALLOWED_ORIGIN ?? "").split(",").map((s) => s.trim());
  return list.filter((s) => URL.canParse(s)).map((s) => new URL(s));
}

const isAllowed = (env: Env, origin: string | null) =>
  origin !== null && allowed(env).some((u) => u.origin === origin);

const missing = (env: Env) => NAMES.filter((n) => !env[n]?.trim());

function reply(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store", ...headers },
  });
}

function redirect(to: string, cookies: string[]): Response {
  const headers = new Headers({
    Location: to,
    "Cache-Control": "no-store",
    "Referrer-Policy": "no-referrer",
  });
  for (const c of cookies) headers.append("Set-Cookie", c);
  return new Response(null, { status: 302, headers });
}

/** 結果を付けて、Web版に戻る。`#` より後ろは、サーバーに送られない。 */
const goBack = (back: string, result: Record<string, string>, cookies: string[]) =>
  redirect(`${back.split("#")[0]}#${new URLSearchParams(result)}`, cookies);

interface Tokens {
  access_token?: string;
  expires_in?: number;
  refresh_token?: string;
  scope?: string;
  error?: string;
}

async function askGoogle(env: Env, fields: Record<string, string>): Promise<Tokens> {
  try {
    const response = await fetch(TOKEN, {
      method: "POST",
      body: new URLSearchParams({
        client_id: env.GOOGLE_CLIENT_ID!.trim(),
        client_secret: env.GOOGLE_CLIENT_SECRET!.trim(),
        ...fields,
      }),
    });
    return (await response.json()) as Tokens;
  } catch {
    return { error: "unreachable" };
  }
}

async function login(url: URL, env: Env): Promise<Response> {
  if (missing(env).length > 0) return reply(500, { error: "not_configured", missing: missing(env) });
  const asked = url.searchParams.get("return");
  // 知らないサイトには戻さない
  const known = asked && URL.canParse(asked) && isAllowed(env, new URL(asked).origin);
  const back = known ? asked : allowed(env)[0]?.href;
  if (!back) return reply(500, { error: "not_configured", missing: ["ALLOWED_ORIGIN"] });
  const saved: Login = { state: random(), verifier: random(), back, at: Date.now() };
  const hash = await crypto.subtle.digest("SHA-256", encoder.encode(saved.verifier));
  const query = new URLSearchParams({
    client_id: env.GOOGLE_CLIENT_ID!.trim(),
    redirect_uri: `${url.origin}/auth/callback`,
    response_type: "code",
    scope: SCOPE,
    access_type: "offline",
    prompt: "consent",
    state: saved.state,
    code_challenge: base64url(new Uint8Array(hash)),
    code_challenge_method: "S256",
  });
  const sealed = await seal(env, "login", JSON.stringify(saved));
  return redirect(`${AUTHORIZE}?${query}`, [setCookie(LOGIN_COOKIE, sealed, "Lax", LOGIN_AGE)]);
}

async function callback(request: Request, url: URL, env: Env): Promise<Response> {
  if (missing(env).length > 0) return reply(500, { error: "not_configured", missing: missing(env) });
  const text = await unseal(env, "login", cookie(request, LOGIN_COOKIE));
  const saved: Login | null = text && JSON.parse(text);
  const get = (name: string) => url.searchParams.get(name);
  const old = !saved || Date.now() - saved.at > LOGIN_AGE * 1000;
  if (old || get("state") !== saved.state) {
    return reply(400, { error: "invalid_state" }, { "Set-Cookie": clearLogin });
  }
  const fail = (error: string) => goBack(saved.back, { drive_error: error }, [clearLogin]);
  const code = get("code");
  if (!code) return fail(get("error") ?? "no_code");
  const t = await askGoogle(env, {
    grant_type: "authorization_code",
    code,
    code_verifier: saved.verifier,
    redirect_uri: `${url.origin}/auth/callback`,
  });
  if (t.error) return fail(t.error);
  // ログインの画面では、Driveの許可だけを外して進める
  if (!t.scope?.split(" ").includes(SCOPE)) return fail("scope");
  if (!t.refresh_token) return fail("no_refresh_token");
  const sealed = await seal(env, "token", t.refresh_token);
  const cookies = [clearLogin, setCookie(TOKEN_COOKIE, sealed, "None", TOKEN_AGE)];
  return goBack(saved.back, { drive: "ok" }, cookies);
}

/** 許可したサイトからだけ使えるようにする。 */
function guarded(request: Request, env: Env): Record<string, string> | null {
  const origin = request.headers.get("Origin");
  if (!isAllowed(env, origin)) return null;
  return {
    "Access-Control-Allow-Origin": origin!,
    "Access-Control-Allow-Credentials": "true",
    Vary: "Origin",
  };
}

async function refresh(request: Request, env: Env, cors: Record<string, string>): Promise<Response> {
  if (missing(env).length > 0) {
    return reply(500, { error: "not_configured", missing: missing(env) }, cors);
  }
  const token = await unseal(env, "token", cookie(request, TOKEN_COOKIE));
  if (!token) return reply(401, { error: "no_cookie" }, cors);
  const t = await askGoogle(env, { grant_type: "refresh_token", refresh_token: token });
  if (t.error === "invalid_grant") {
    return reply(401, { error: t.error }, { ...cors, "Set-Cookie": clearToken });
  }
  if (!t.access_token) return reply(502, { error: t.error ?? "unreachable" }, cors);
  const sealed = await seal(env, "token", t.refresh_token ?? token);
  return reply(
    200,
    { access_token: t.access_token, expires_in: t.expires_in },
    { ...cors, "Set-Cookie": setCookie(TOKEN_COOKIE, sealed, "None", TOKEN_AGE) },
  );
}

/** 設定の画面で、足りないものを知らせるために使う。値は返さない。 */
function state(request: Request, env: Env): Response {
  const origin = isAllowed(env, request.headers.get("Origin"));
  const body = { service: "papermagi-oauth-proxy", missing: missing(env), origin };
  return reply(200, body, { "Access-Control-Allow-Origin": "*" });
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const route = `${request.method} ${url.pathname}`;
    if (route === "GET /") return state(request, env);
    if (route === "GET /auth/login") return login(url, env);
    if (route === "GET /auth/callback") return callback(request, url, env);
    if (url.pathname === "/auth/refresh" || url.pathname === "/auth/logout") {
      const cors = guarded(request, env);
      if (!cors) return reply(403, { error: "origin" });
      if (request.method === "OPTIONS") {
        const headers = { ...cors, "Access-Control-Allow-Methods": "POST" };
        return new Response(null, { status: 204, headers });
      }
      if (route === "POST /auth/refresh") return refresh(request, env, cors);
      if (route === "POST /auth/logout") {
        return reply(200, {}, { ...cors, "Set-Cookie": clearToken });
      }
    }
    return reply(404, { error: "not_found" });
  },
};
