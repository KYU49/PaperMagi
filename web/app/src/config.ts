// このブラウザだけの設定。同期フォルダには入れない。

import type { Id, LabelSort, Scope } from "./api";
import { store } from "./idb";

const KEY = "papermagi";

/** Google Driveへの接続。秘密の値は入れない。 */
export interface DriveSettings {
  client_id: string;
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
  client_id: string;
  /** 終わった項目。 */
  done: string[];
}

/** 前に開いていたもの。次に開いたときに戻す。 */
export interface LastView {
  /** 同期フォルダのID。 */
  library: Id;
  scope: Scope;
  tabs: { paper: Id; file?: Id }[];
  /** 見ていたタブ。論文リストなら `-1`。 */
  active: number;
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
  lastView?: LastView;
  driveDraft?: DriveDraft;
  /** 開くたびにログインする。 */
  signInEachTime?: boolean;
  /** 配色。なければOSに合わせる。 */
  theme?: "light" | "dark";
  /** 一覧の著者から右の、列の幅。 */
  columns?: number[];
  sidebarWidth?: number;
  detailWidth?: number;
  /** 左の欄で閉じているもの。 */
  scopesClosed?: boolean;
  marksClosed?: boolean;
  labelsClosed?: boolean;
  collapsed?: string[];
  labelSort?: LabelSort;
  /** 題名の訳文があれば、一覧に出す。 */
  titlesTranslated?: boolean;
  /** 論文リストの題名を、ブラウザの翻訳で訳す。 */
  translateTitles?: boolean;
  /** 抄録の訳文があっても、原文を出す。 */
  abstractOriginal?: boolean;
}

function load(): Config {
  let saved: Partial<Config> = {};
  try {
    saved = JSON.parse(localStorage.getItem(KEY) ?? "{}");
  } catch {
    // 壊れていたら、初めから作り直す
  }
  // 前の版の、Cloudflareを使う設定は引き継げない
  if (!saved.drive?.settings.client_id) delete saved.drive;
  return { ...saved, device: saved.device ?? crypto.randomUUID() };
}

export const stored: Config = load();

export function save(change: Partial<Config> = {}) {
  Object.assign(stored, change);
  localStorage.setItem(KEY, JSON.stringify(stored));
}

save();

// ---- 前に開いたフォルダ。フォルダの参照はlocalStorageに入らないので、IndexedDBに置く ----

const handles = store(KEY, "handles");

export const rememberFolder = (handle: FileSystemDirectoryHandle) =>
  handles("readwrite", (s) => s.put(handle, "folder"));

export const lastFolder = (): Promise<FileSystemDirectoryHandle | undefined> =>
  handles("readonly", (s) => s.get("folder")).catch(() => undefined);
