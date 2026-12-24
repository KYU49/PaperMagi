// `node --test` で動かす。Googleへの通信は、固定の応答に差し替える。

import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import worker from "../src/index.ts";

const APP = "http://127.0.0.1:38417";
const HOST = "https://proxy.example.workers.dev";
const SCOPE = "https://www.googleapis.com/auth/drive";
const env = {
  GOOGLE_CLIENT_ID: "id.apps.googleusercontent.com",
  GOOGLE_CLIENT_SECRET: "client-secret",
  ALLOWED_ORIGIN: `${APP}/, https://papers.example/app/`,
  COOKIE_SECRET: "00".repeat(32),
};

let sent: URLSearchParams[] = [];
let answer: Record<string, unknown> = {};

beforeEach(() => {
  sent = [];
  answer = { access_token: "access", expires_in: 3599, refresh_token: "refresh-1", scope: SCOPE };
  globalThis.fetch = async (_url, init) => {
    sent.push(init!.body as URLSearchParams);
    return Response.json(answer, { status: answer.error ? 400 : 200 });
  };
});

type Headers_ = Record<string, string>;
const call = (path: string, method = "GET", headers: Headers_ = {}, e: object = env) =>
  worker.fetch(new Request(HOST + path, { method, headers }), e);

/** 応答で付いたCookieを、次に送る形にする。 */
const cookies = (r: Response) => r.headers.getSetCookie().map((c) => c.split(";")[0]).join("; ");

async function signIn(back = "") {
  const start = await call(`/auth/login${back}`);
  const google = new URL(start.headers.get("Location")!);
  const state = google.searchParams.get("state");
  const end = await call(`/auth/callback?code=c&state=${state}`, "GET", { Cookie: cookies(start) });
  return { start, google, end };
}

test("ログインしてアクセストークンを受け取る", async () => {
  const { start, google, end } = await signIn();
  assert.equal(google.origin, "https://accounts.google.com");
  assert.equal(google.searchParams.get("redirect_uri"), `${HOST}/auth/callback`);
  assert.equal(google.searchParams.get("access_type"), "offline");
  assert.equal(google.searchParams.get("prompt"), "consent");
  assert.match(start.headers.get("Set-Cookie")!, /HttpOnly; Secure; SameSite=Lax/);

  // PKCEの2つの値が対応している
  const hash = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(sent[0].get("code_verifier")!),
  );
  assert.equal(Buffer.from(hash).toString("base64url"), google.searchParams.get("code_challenge"));

  assert.equal(end.headers.get("Location"), `${APP}/#drive=ok`);
  const token = end.headers.getSetCookie().find((c) => c.includes("-token="))!;
  assert.match(token, /HttpOnly; Secure; SameSite=None/);
  assert.ok(!token.includes("refresh-1"));

  const r = await call("/auth/refresh", "POST", { Origin: APP, Cookie: cookies(end) });
  assert.equal(r.headers.get("Access-Control-Allow-Origin"), APP);
  assert.equal(r.headers.get("Access-Control-Allow-Credentials"), "true");
  // refresh_token は、本文に入れない
  assert.deepEqual(await r.json(), { access_token: "access", expires_in: 3599 });
  assert.equal(sent[1].get("refresh_token"), "refresh-1");
});

test("許可したサイトだけに戻る", async () => {
  const other = await signIn(`?return=${encodeURIComponent("https://papers.example/app/?x=1#y")}`);
  assert.equal(other.end.headers.get("Location"), "https://papers.example/app/?x=1#drive=ok");
  for (const bad of ["https://evil.example/", "javascript:alert(1)", "https://papers.example.evil/"]) {
    const { end } = await signIn(`?return=${encodeURIComponent(bad)}`);
    assert.equal(end.headers.get("Location"), `${APP}/#drive=ok`);
  }
});

test("ほかのサイトからはトークンを取れない", async () => {
  const { end } = await signIn();
  for (const Origin of ["https://evil.example", "null", ""]) {
    const headers: Headers_ = { Cookie: cookies(end) };
    if (Origin) headers.Origin = Origin;
    const r = await call("/auth/refresh", "POST", headers);
    assert.equal(r.status, 403);
    assert.equal(r.headers.get("Access-Control-Allow-Origin"), null);
  }
  assert.equal(sent.length, 1);
});

test("始めていないログインや、書き換えたCookieは受け付けない", async () => {
  const start = await call("/auth/login");
  const wrong = await call("/auth/callback?code=c&state=x", "GET", { Cookie: cookies(start) });
  assert.equal(wrong.status, 400);
  assert.equal((await call("/auth/callback?code=c&state=x")).status, 400);
  const { end } = await signIn();
  const good = cookies(end);
  // ログイン用のCookieを、トークン用として使う
  const swapped = cookies(start).replace("-login=", "-token=");
  for (const Cookie of ["", good.slice(0, -4) + "AAAA", swapped]) {
    const r = await call("/auth/refresh", "POST", { Origin: APP, Cookie });
    assert.equal(r.status, 401);
    assert.deepEqual(await r.json(), { error: "no_cookie" });
  }
});

test("失敗の理由を知らせる", async () => {
  const start = await call("/auth/login");
  const state = new URL(start.headers.get("Location")!).searchParams.get("state");
  const denied = await call(`/auth/callback?error=access_denied&state=${state}`, "GET", {
    Cookie: cookies(start),
  });
  assert.equal(denied.headers.get("Location"), `${APP}/#drive_error=access_denied`);
  answer.scope = "openid";
  assert.equal((await signIn()).end.headers.get("Location"), `${APP}/#drive_error=scope`);

  answer.scope = SCOPE;
  const { end } = await signIn();
  answer = { error: "invalid_grant" };
  const r = await call("/auth/refresh", "POST", { Origin: APP, Cookie: cookies(end) });
  assert.equal(r.status, 401);
  assert.match(r.headers.get("Set-Cookie")!, /Max-Age=0/);
  answer = { error: "invalid_client" };
  const wrong = await call("/auth/refresh", "POST", { Origin: APP, Cookie: cookies(end) });
  assert.deepEqual([wrong.status, await wrong.json()], [502, { error: "invalid_client" }]);
});

test("ログアウトと、足りない設定の確認", async () => {
  const out = await call("/auth/logout", "POST", { Origin: APP });
  assert.match(out.headers.get("Set-Cookie")!, /-token=;.*Max-Age=0/);
  assert.equal((await call("/auth/logout", "GET", { Origin: APP })).status, 404);

  const check = async (e: object, Origin = APP) => (await call("/", "GET", { Origin }, e)).json();
  assert.deepEqual(await check(env), { service: "papermagi-oauth-proxy", missing: [], origin: true });
  const part = { ...env, COOKIE_SECRET: " " };
  assert.deepEqual((await check(part)).missing, ["COOKIE_SECRET"]);
  assert.equal((await check(env, "https://evil.example")).origin, false);
  assert.equal((await call("/auth/login", "GET", {}, {})).status, 500);
});
