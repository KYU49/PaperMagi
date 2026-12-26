// 時間のかかる処理をまとめて引き受けるWorker。Rust（`web/`）とpdfiumを動かす。

import init, {
  App,
  check_client_id,
  describe_login_error,
  drive_folders,
  import_drive_settings,
  set_language,
  start,
} from "./pkg/papermagi_web.js";
import wasmUrl from "./pkg/papermagi_web_bg.wasm?url";
import type { DriveSettings } from "../config";
import { Drive } from "./drive";
import { Folder } from "./folder";
import { Pdfium } from "./pdfium";
import { loadSecret } from "./vault";

/** 1回の通信を待つ時間（ミリ秒）。 */
const TIMEOUT = 30_000;
/** ファイルを受け取るのを待つ時間（ミリ秒）。 */
const FILE_TIMEOUT = 90_000;

interface Request {
  id: number;
  method: keyof typeof methods;
  args: never[];
}

const post = (message: unknown, transfer: Transferable[] = []) =>
  (self as unknown as Worker).postMessage(message, transfer);

/** 復帰できない異常。画面側でWorkerを作り直す。 */
const crash = (detail: string) => post({ crash: detail });

const request = (url: string, timeout: number) =>
  fetch(url, {
    credentials: "omit",
    referrerPolicy: "no-referrer",
    signal: AbortSignal.timeout(timeout),
  });

const http = {
  async get(url: string): Promise<[number, string]> {
    const response = await request(url, TIMEOUT);
    return [response.status, await response.text()];
  },
  async file(url: string): Promise<[number, Uint8Array]> {
    const response = await request(url, FILE_TIMEOUT);
    return [response.status, new Uint8Array(await response.arrayBuffer())];
  },
};

const ready = (async () => {
  const [pdfium] = await Promise.all([Pdfium.load(), init({ module_or_path: wasmUrl })]);
  start(crash);
  return pdfium;
})();

let app: App | undefined;
let folder: Folder | undefined;
let drive: Drive | undefined;
const opened = () => {
  if (!app) throw new Error("not open");
  return app;
};

/** 同じ設定なら、受け取ったトークンを使い続ける。 */
function driveFor({ client_id }: DriveSettings): Drive {
  if (drive?.clientId !== client_id) {
    drive = new Drive(client_id, () => post({ signedOut: true }));
  }
  return drive;
}

/** ログインのエラーの種類を、説明の文に直す。 */
async function explain<T>(f: () => Promise<T>): Promise<T> {
  await ready;
  try {
    return await f();
  } catch (e) {
    if (e instanceof TypeError) throw describe_login_error(e.message); // 通信できない
    // Rustのエラーは、すでに文になっている
    throw typeof e === "string" && /^[a-z_]+$/.test(e) ? describe_login_error(e) : e;
  }
}

/** `app` で動いている処理。 */
const running = new Set<Promise<unknown>>();

/** `app` で処理する。 */
async function use<T>(f: (app: App) => Promise<T>): Promise<T> {
  const task = f(opened());
  running.add(task);
  try {
    return await task;
  } finally {
    running.delete(task);
  }
}

async function closeApp() {
  const closing = app;
  app = undefined;
  folder?.close();
  folder = undefined;
  closing?.stop();
  // 動いている間は捨てられない
  await Promise.allSettled(running);
  closing?.free();
}

const methods = {
  async openDrive(settings: DriveSettings, root: string, device: string) {
    const pdfium = await ready;
    await closeApp();
    app = await App.open_drive(driveFor(settings), root, http, pdfium, device);
  },
  /** ログインの画面のアドレスを作る。`secret` は、新しく入力したときだけ。 */
  beginLogin: (settings: DriveSettings, redirect: string, stay: boolean, secret?: string) =>
    explain(() => driveFor(settings).begin(redirect, stay, secret)),
  /** ログインの窓から戻った後に呼ぶ。 */
  finishLogin: (settings: DriveSettings, query: string) =>
    explain(() => driveFor(settings).finish(query)),
  async driveFolders(settings: DriveSettings, create: boolean) {
    await ready;
    return JSON.parse(await drive_folders(driveFor(settings), create));
  },
  isSignedIn: (settings: DriveSettings) => driveFor(settings).ready(),
  hasSecret: async (clientId: string) => (await loadSecret(clientId)) !== null,
  logout: (settings: DriveSettings) => driveFor(settings).logout(),
  async checkClientId(text: string) {
    await ready;
    return check_client_id(text);
  },
  async importDriveSettings(data: ArrayBuffer) {
    await ready;
    return JSON.parse(import_drive_settings(new Uint8Array(data)));
  },
  async open(root: FileSystemDirectoryHandle, device: string) {
    const pdfium = await ready;
    await closeApp();
    folder = new Folder(root);
    app = await App.open(folder, http, pdfium, device);
    folder.watch(() => post({ changed: true }));
  },
  async language(name: string) {
    await ready;
    set_language(name);
  },
  async run(op: string) {
    return JSON.parse(await use((a) => a.run(op)));
  },
  async import(name: string, data: ArrayBuffer) {
    return JSON.parse(await use((a) => a.import(name, new Uint8Array(data))));
  },
  async addFile(paper: string, name: string, data: ArrayBuffer) {
    return use((a) => a.add_file(paper, name, new Uint8Array(data)));
  },
  async attachment(paper: string, file: string) {
    return use((a) => a.attachment(paper, file));
  },
  async addStyle(data: ArrayBuffer) {
    return JSON.parse(await use((a) => a.add_style(new Uint8Array(data))));
  },
  async render(doc: number, page: number, width: number) {
    return createImageBitmap((await ready).render(doc, page, width));
  },
  async outline(doc: number) {
    return (await ready).outline(doc);
  },
};

self.addEventListener("message", async (e: MessageEvent<Request>) => {
  const { id, method, args } = e.data;
  try {
    const result: unknown = await (methods[method] as (...a: never[]) => unknown)(...args);
    post({ id, result }, result instanceof ImageBitmap ? [result] : []);
  } catch (error) {
    if (error instanceof WebAssembly.RuntimeError) return crash(error.message);
    post({ id, error: error instanceof Error ? error.message : String(error) });
  }
});

self.addEventListener("unhandledrejection", (e) => crash(String(e.reason)));
