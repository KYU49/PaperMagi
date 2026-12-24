// このブラウザだけの設定。同期フォルダには入れない。

const KEY = "papermagi";

/** Google Driveへの接続。秘密の値は入れない。 */
export interface DriveSettings {
  /** 空なら、`client_id` だけで1時間ごとにログインする。 */
  worker_url?: string;
  client_id?: string;
}

export interface DriveFolder {
  id: string;
  name: string;
}

/** 最後に開いたGoogle Driveのフォルダ。 */
export interface DriveLibrary {
  settings: DriveSettings;
  folder: DriveFolder;
}

/** 設定の手順の途中。 */
export interface DriveDraft {
  step: number;
  simple: boolean;
  worker_url: string;
  client_id: string;
  /** 終わった項目。 */
  done: string[];
}

export interface Config {
  /** このブラウザに付けた番号。読んだ位置などを、端末ごとに分けて保存するのに使う。 */
  device: string;
  language?: string | null;
  citationStyle?: string;
  spread?: boolean;
  searchHistory?: string[];
  drive?: DriveLibrary;
  /** 最後に開いたのがGoogle Driveか。 */
  lastDrive?: boolean;
  driveDraft?: DriveDraft;
}

function load(): Config {
  let saved: Partial<Config> = {};
  try {
    saved = JSON.parse(localStorage.getItem(KEY) ?? "{}");
  } catch {
    // 壊れていたら、初めから作り直す
  }
  return { ...saved, device: saved.device ?? crypto.randomUUID() };
}

export const stored: Config = load();

export function save(change: Partial<Config> = {}) {
  Object.assign(stored, change);
  localStorage.setItem(KEY, JSON.stringify(stored));
}

save();

// ---- 前に開いたフォルダ。フォルダの参照はlocalStorageに入らないので、IndexedDBに置く ----

function store<T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(KEY, 1);
    open.onupgradeneeded = () => open.result.createObjectStore("handles");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      const request = f(db.transaction("handles", mode).objectStore("handles"));
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
      request.transaction!.oncomplete = () => db.close();
    };
  });
}

export const rememberFolder = (handle: FileSystemDirectoryHandle) =>
  store("readwrite", (s) => s.put(handle, "folder"));

export const lastFolder = (): Promise<FileSystemDirectoryHandle | undefined> =>
  store("readonly", (s) => s.get("folder")).catch(() => undefined);
