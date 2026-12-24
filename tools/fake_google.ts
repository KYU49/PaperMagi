// Google Driveへの接続を手元で試すための、模擬のGoogleと、`workers/oauth-proxy` の実行。
//
//     node tools/fake_google.ts [最初に入れておくフォルダ]
//
// 模擬のGoogleは http://127.0.0.1:8790 、Workerは http://localhost:8787 で動く。Web版は、
// 環境変数 VITE_GOOGLE=http://127.0.0.1:8790 を付けた開発用サーバーで、デスクトップ版は、
// PAPERMAGI_GOOGLE に同じ値を入れた開発用のビルドで試す。中身はメモリだけにあり、終わると消える。

import { createHash, randomUUID } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { basename, join } from "node:path";
import worker from "../workers/oauth-proxy/src/index.ts";

const GOOGLE = "http://127.0.0.1:8790";
const PROXY = "http://localhost:8787";
const SCOPE = "https://www.googleapis.com/auth/drive";
const FOLDER = "application/vnd.google-apps.folder";
/** アクセストークンが使える時間（秒）。短くすると、取り直しを試せる。 */
const EXPIRES = Number(process.env.EXPIRES ?? 3600);

interface Item {
  id: string;
  name: string;
  mimeType: string;
  parents: string[];
  trashed: boolean;
  modifiedTime: string;
  data?: Buffer;
}

const items = new Map<string, Item>();
const changes: string[] = [];
const sessions = new Map<string, { id?: string; meta: Partial<Item> }>();
const tokens = new Map<string, number>();
/** `POST /fake` で変える、わざと起こす失敗。 */
const state = { deny: "", api: "", revoked: false, requests: 0 };

function touch(i: Item) {
  i.modifiedTime = new Date().toISOString();
  changes.push(i.id);
}

function add(meta: Partial<Item>, data?: Buffer): Item {
  const item: Item = {
    id: randomUUID().replaceAll("-", ""),
    name: meta.name ?? "Untitled",
    mimeType: meta.mimeType ?? "application/octet-stream",
    parents: (meta.parents ?? ["root"]).map((p) => (p === "root" ? "my-drive" : p)),
    trashed: false,
    modifiedTime: "",
    data,
  };
  items.set(item.id, item);
  touch(item);
  return item;
}

function load(dir: string, parent: string) {
  const folder = add({ name: basename(dir), mimeType: FOLDER, parents: [parent] });
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) load(path, folder.id);
    else add({ name, parents: [folder.id] }, readFileSync(path));
  }
}

function show(i: Item) {
  const { data, ...rest } = i;
  if (!data) return rest;
  return { ...rest, md5Checksum: createHash("md5").update(data).digest("hex"), size: `${data.length}` };
}

function matches(i: Item, q: string): boolean {
  return q.split(" and ").every((c) => {
    const value = c.match(/'(.*)'/)?.[1] ?? "";
    if (c === "trashed = false") return !i.trashed;
    if (c === "'me' in owners") return true;
    if (c.endsWith("in parents")) return i.parents.includes(value === "root" ? "my-drive" : value);
    if (c.startsWith("name = ")) return i.name === value;
    if (c.startsWith("mimeType = ")) return i.mimeType === value;
    throw new Error(`知らない条件: ${c}`);
  });
}

type Reply = [status: number, body?: unknown, headers?: Record<string, string>];

const failure = (status: number, reason: string): Reply => [
  status,
  { error: { code: status, message: reason, errors: [{ reason }] } },
];

function tokenReply(form: URLSearchParams): Reply {
  if (state.revoked) return [400, { error: "invalid_grant", error_description: "revoked" }];
  if (form.get("client_secret") !== "secret") return [401, { error: "invalid_client" }];
  const token = randomUUID();
  tokens.set(token, Date.now() + EXPIRES * 1000);
  const refresh = form.get("grant_type") === "authorization_code" ? { refresh_token: "refresh" } : {};
  return [200, { access_token: token, expires_in: EXPIRES, scope: SCOPE, ...refresh }];
}

/** ログインの画面の代わり。すぐに許可して戻す。 */
function authorize(q: URLSearchParams): Reply {
  const back = q.get("redirect_uri")!;
  const values: Record<string, string> = { state: q.get("state") ?? "" };
  if (state.deny) values.error = state.deny;
  else if (q.get("response_type") === "token") {
    const [, body] = tokenReply(new URLSearchParams({ client_secret: "secret" }));
    Object.assign(values, { ...(body as object), token_type: "Bearer" });
  } else values.code = "code";
  const mark = q.get("response_type") === "token" ? "#" : "?";
  return [302, undefined, { Location: `${back}${mark}${new URLSearchParams(values)}` }];
}

function drive(method: string, url: URL, request: IncomingMessage, body: Buffer): Reply {
  state.requests++;
  const token = request.headers.authorization?.replace("Bearer ", "") ?? "";
  if ((tokens.get(token) ?? 0) < Date.now()) return failure(401, "authError");
  if (state.api) return failure(403, state.api);
  const q = url.searchParams;
  const path = url.pathname;
  const json = () => JSON.parse(body.toString() || "{}") as Partial<Item>;
  if (path === "/drive/v3/changes/startPageToken") return [200, { startPageToken: `${changes.length}` }];
  if (path === "/drive/v3/changes") {
    const ids = new Set(changes.slice(Number(q.get("pageToken"))));
    const list = [...ids].map((id) => {
      const i = items.get(id);
      return i ? { fileId: id, removed: false, file: show(i) } : { fileId: id, removed: true };
    });
    return [200, { changes: list, newStartPageToken: `${changes.length}` }];
  }
  const save = (id: string | undefined, meta: Partial<Item>, data?: Buffer): Reply => {
    if (!id) return [200, show(add(meta, data ?? (meta.mimeType === FOLDER ? undefined : Buffer.of())))];
    const item = items.get(id)!;
    if (meta.name !== undefined) item.name = meta.name;
    if (meta.trashed !== undefined) item.trashed = meta.trashed;
    if (q.get("addParents")) item.parents = [q.get("addParents")!];
    if (data) item.data = data;
    touch(item);
    return [200, show(item)];
  };
  if (path.startsWith("/session/")) {
    const s = sessions.get(path.slice(9))!;
    return save(s.id, s.meta, body);
  }
  const id = path.match(/files\/([^/]+)$/)?.[1];
  if (id && !items.has(id)) return failure(404, "notFound");
  const how = q.get("uploadType");
  if (how === "resumable") {
    const key = randomUUID();
    sessions.set(key, { id, meta: json() });
    return [200, undefined, { Location: `${GOOGLE}/session/${key}` }];
  }
  if (how === "media") return save(id, {}, body);
  if (how === "multipart") {
    const boundary = request.headers["content-type"]!.split("boundary=")[1];
    const metaAt = body.indexOf("\r\n\r\n") + 4;
    const metaEnd = body.indexOf(`\r\n--${boundary}`, metaAt);
    const dataAt = body.indexOf("\r\n\r\n", metaEnd) + 4;
    const meta = JSON.parse(body.subarray(metaAt, metaEnd).toString());
    return save(undefined, meta, body.subarray(dataAt, body.lastIndexOf(`\r\n--${boundary}--`)));
  }
  if (method !== "GET") return save(id, json());
  if (id && q.get("alt") === "media") return [200, items.get(id)!.data];
  if (id) return [200, show(items.get(id)!)];
  const found = [...items.values()].filter((i) => matches(i, q.get("q")!));
  const from = Number(q.get("pageToken") ?? 0);
  const size = Number(q.get("pageSize") ?? 100);
  const next = from + size < found.length ? { nextPageToken: `${from + size}` } : {};
  return [200, { files: found.slice(from, from + size).map(show), ...next }];
}

const read = async (request: IncomingMessage) => {
  const parts: Buffer[] = [];
  for await (const p of request) parts.push(p as Buffer);
  return Buffer.concat(parts);
};

function google(request: IncomingMessage, url: URL, body: Buffer): Reply {
  if (request.method === "OPTIONS") return [204];
  if (url.pathname === "/o/oauth2/v2/auth") return authorize(url.searchParams);
  if (url.pathname === "/token") return tokenReply(new URLSearchParams(body.toString()));
  if (url.pathname === "/fake") {
    if (request.method === "POST") Object.assign(state, JSON.parse(body.toString()));
    if (state.revoked) tokens.clear();
    const files = [...items.values()].map((i) => ({ ...show(i), text: undefined }));
    return [200, { ...state, files }];
  }
  return drive(request.method!, url, request, body);
}

function listen(port: number, f: (q: IncomingMessage, s: ServerResponse, body: Buffer) => unknown) {
  createServer(async (request, response) => {
    try {
      await f(request, response, await read(request));
    } catch (e) {
      console.error(request.method, request.url, e);
      response.writeHead(500).end();
    }
  }).listen(port, port === 8787 ? "localhost" : "127.0.0.1");
}

if (process.argv[2]) load(process.argv[2], "root");

listen(8790, (request, response, body) => {
  const [status, content, headers] = google(request, new URL(request.url!, GOOGLE), body);
  const raw = Buffer.isBuffer(content);
  response.writeHead(status, {
    "Content-Type": raw ? "application/octet-stream" : "application/json",
    "Access-Control-Allow-Origin": "*",
    "Access-Control-Allow-Headers": "authorization, content-type",
    "Access-Control-Allow-Methods": "GET, POST, PATCH, PUT, DELETE",
    "Access-Control-Expose-Headers": "Location",
    "Access-Control-Max-Age": "600",
    ...headers,
  });
  response.end(raw ? content : content === undefined ? undefined : JSON.stringify(content));
});

// Workerの中からGoogleへの通信を、模擬のGoogleに向ける
const original = globalThis.fetch;
globalThis.fetch = (url, init) =>
  original(String(url).replace("https://oauth2.googleapis.com", GOOGLE), init);

const env = {
  GOOGLE_CLIENT_ID: "test.apps.googleusercontent.com",
  GOOGLE_CLIENT_SECRET: process.env.SECRET ?? "secret",
  ALLOWED_ORIGIN: process.env.ALLOWED_ORIGIN ?? "http://127.0.0.1:5180,http://127.0.0.1:38417",
  COOKIE_SECRET: "test",
};

listen(8787, async (request, response, body) => {
  const answer = await worker.fetch(
    new Request(PROXY + request.url, {
      method: request.method,
      headers: request.headers as Record<string, string>,
      body: body.length > 0 ? body : undefined,
    }),
    env,
  );
  const headers: Record<string, string | string[]> = Object.fromEntries(answer.headers);
  const cookies = answer.headers.getSetCookie();
  if (cookies.length > 0) headers["set-cookie"] = cookies;
  if (typeof headers.location === "string") {
    headers.location = headers.location.replace("https://accounts.google.com", GOOGLE);
  }
  response.writeHead(answer.status, headers).end(Buffer.from(await answer.arrayBuffer()));
});

console.log(`Google: ${GOOGLE}\nWorker: ${PROXY}`);
