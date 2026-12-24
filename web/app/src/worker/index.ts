// 時間のかかる処理をまとめて引き受けるWorker。Rust（`web/`）とpdfiumを動かす。

import init, { App, set_language, start } from "./pkg/papermagi_web.js";
import wasmUrl from "./pkg/papermagi_web_bg.wasm?url";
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
const opened = () => {
  if (!app) throw new Error("not open");
  return app;
};

const methods = {
  async open(root: FileSystemDirectoryHandle, device: string) {
    const pdfium = await ready;
    app?.free();
    app = undefined;
    folder?.close();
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
