// 時間のかかる処理をまとめて引き受けるWorker。Rust（`web/`）とpdfiumを動かす。

import init, {
  App,
  check_client_id,
  check_worker_url,
  describe_login_error,
  drive_folders,
  import_drive_settings,
  set_language,
  start,
} from "./pkg/papermagi_web.js";
import wasmUrl from "./pkg/papermagi_web_bg.wasm?url";
import type { DriveSettings } from "../config";
import { askWorker, Drive } from "./drive";
import { Folder } from "./folder";
import { Pdfium } from "./pdfium";

/** 1回の通信を待つ時間（ミリ秒）。 */
const TIMEOUT = 30_000;

interface Request {
  id: number;
  method: keyof typeof methods;
  args: never[];
}

const post = (message: unknown, transfer: Transferable[] = []) =>
  (self as unknown as Worker).postMessage(message, transfer);

/** 復帰できない異常。画面側でWorkerを作り直す。 */
const crash = (detail: string) => post({ crash: detail });

const http = {
  async get(url: string): Promise<[number, string]> {
    const response = await fetch(url, {
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(TIMEOUT),
    });
    return [response.status, await response.text()];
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
function driveFor(settings: DriveSettings): Drive {
  const same =
    drive?.settings.worker_url === settings.worker_url &&
    drive?.settings.client_id === settings.client_id;
  if (!drive || !same) drive = new Drive(settings, () => post({ signedOut: true }));
  return drive;
}

function closeApp() {
  app?.free();
  app = undefined;
  folder?.close();
  folder = undefined;
}

const methods = {
  async openDrive(settings: DriveSettings, root: string, device: string) {
    const pdfium = await ready;
    closeApp();
    app = await App.open_drive(driveFor(settings), root, http, pdfium, device);
  },
  /** ログインの窓から戻った後に呼ぶ。`token` は、Workerを使わないときだけ。 */
  async signedIn(settings: DriveSettings, token?: string, seconds?: number) {
    const d = driveFor(settings);
    d.fresh = true;
    if (token && seconds) d.accept(token, seconds);
    await ready;
    try {
      await d.token(!token);
    } catch (e) {
      throw typeof e === "string" ? describe_login_error(e) : e;
    }
  },
  async driveFolders(settings: DriveSettings, create: boolean) {
    await ready;
    return JSON.parse(await drive_folders(driveFor(settings), create));
  },
  logout: (settings: DriveSettings) => driveFor(settings).logout(),
  askWorker,
  async checkWorkerUrl(text: string) {
    await ready;
    return check_worker_url(text);
  },
  async checkClientId(text: string) {
    await ready;
    return check_client_id(text);
  },
  async importDriveSettings(data: ArrayBuffer) {
    await ready;
    return JSON.parse(import_drive_settings(new Uint8Array(data)));
  },
  async describeLoginError(code: string) {
    await ready;
    return describe_login_error(code);
  },
  async open(root: FileSystemDirectoryHandle, device: string) {
    const pdfium = await ready;
    closeApp();
    folder = new Folder(root);
    app = await App.open(folder, http, pdfium, device);
    folder.watch(() => post({ changed: true }));
  },
  async language(name: string) {
    await ready;
    set_language(name);
  },
  async run(op: string) {
    return JSON.parse(await opened().run(op));
  },
  async import(name: string, data: ArrayBuffer) {
    return JSON.parse(await opened().import(name, new Uint8Array(data)));
  },
  async addStyle(data: ArrayBuffer) {
    return JSON.parse(await opened().add_style(new Uint8Array(data)));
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
