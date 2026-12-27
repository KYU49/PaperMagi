// Workerとの通信と、受け渡しするデータの形。
//
// 操作の名前と引数は、`app/src/ops.rs` の `Op` に合わせる。

import type { DriveFolder, DriveSettings } from "./config";

export type Id = string;

export type Scope =
  | {
      type:
        | "all"
        | "read_later"
        | "recently_added"
        | "recently_read"
        | "unsorted"
        | "metadata_only"
        | "retracted"
        | "duplicates"
        | "trash";
    }
  | { type: "label" | "mark"; value: Id };

export type SortKey =
  | "added_at"
  | "title"
  | "authors"
  | "year"
  | "container_title"
  | "last_read_at"
  | "relevance";

/** 左の欄でのラベルの並び順。日時は新しい順。 */
export type LabelSort = "manual" | "name" | "last_read" | "last_edited" | "last_added";

export interface ListQuery {
  scope: Scope;
  search: string;
  sort: SortKey;
  ascending: boolean;
  limit?: number;
}

export interface Row {
  id: Id;
  title: string;
  /** 題名の訳文。 */
  title_ja: string | null;
  authors: string;
  year: number | null;
  container_title: string | null;
  mark_ids: Id[];
  is_read_later: boolean;
  has_pdf: boolean;
  is_retracted: boolean;
  added_at: string;
  last_read_at: string | null;
}

export interface Counts {
  all: number;
  read_later: number;
  recently_added: number;
  recently_read: number;
  unsorted: number;
  metadata_only: number;
  retracted: number;
  duplicates: number;
  trash: number;
  labels: Record<Id, number>;
  marks: Record<Id, number>;
}

/** 重複していそうな論文の組。 */
export interface DuplicateGroup {
  ids: Id[];
  reasons: ("doi" | "pmid" | "same_file" | "same_content" | "title")[];
  /** 確かめなくても、同じ論文だと言えるか。 */
  certain: boolean;
}

export interface DuplicateChoices {
  papers: {
    id: Id;
    title: string;
    authors: string;
    source: string;
    doi: string | null;
    labels: string[];
    memo: string;
    notes: number;
    pdfs: number;
    added_at: string;
  }[];
  /** 残すのに向いている論文。 */
  keep: Id;
}

export interface Label {
  id: Id;
  name: string;
  parent: Id | null;
  depth: number;
  path: string;
  descendants: Id[];
}

export interface Mark {
  id: Id;
  name: string;
  shape: string;
  color: string;
}

export interface PaperFile {
  id: Id;
  role: "main" | "supporting";
  path: string;
  deleted_at?: string;
}

/** PDF以外のファイル。 */
export interface Attachment {
  id: Id;
  path: string;
  deleted_at?: string;
}

export interface Author {
  family?: string;
  given?: string;
  literal?: string;
}

export interface PartialDate {
  year: number;
  month?: number;
  day?: number;
}

/** 取得できなかったPDF。ブラウザで開いてもらう。 */
export interface OpenLink {
  title: string;
  url: string;
}

export interface Biblio {
  title: string;
  authors: Author[];
  container_title?: string;
  issued?: PartialDate;
  volume?: string;
  issue?: string;
  page?: string;
  doi?: string;
  pmid?: string;
  abstract?: string;
  keywords?: string[];
  retraction?: { doi?: string; date?: PartialDate };
}

export interface Paper {
  id: Id;
  biblio: Biblio;
  label_ids: Id[];
  mark_ids?: Id[];
  is_read_later?: boolean;
  memo?: { text: string };
  files: PaperFile[];
  attachments?: Attachment[];
  deleted_at?: string;
}

/** PDFの座標（左下が原点、pt）。 */
export interface PdfRect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export type NoteKind =
  | { type: "highlight"; quads: PdfRect[]; text: string }
  | { type: "area"; rect: PdfRect }
  | { type: "pin"; x: number; y: number };

export interface Annotation {
  id: string;
  file_id: Id;
  page: number;
  kind: NoteKind;
  color: string;
  note?: string;
  storage: "pdf" | "overlay";
  created_at: string;
  updated_at: string;
  deleted_at?: string;
  /** 付いていたPDFが、まだない。 */
  waiting_for?: string;
}

/** 表示用の座標（左上が原点、pt）の `[x, y, 幅, 高さ]`。 */
export type Box = [number, number, number, number];
/** `[幅, 高さ, a, b, c, d, e, f]`。PDFの (x, y) は、表示では (ax + by + c, dx + ey + f)。 */
export type PageSize = [number, number, number, number, number, number, number, number];

export interface OpenedPdf {
  doc: number;
  /** pdfiumが付けた番号。描画に使う。 */
  handle: number;
  pages: PageSize[];
  digest: string;
  notes: Annotation[];
  /** PDFに書き込んである注釈の色。 */
  drawn: Record<string, string>;
  /** 前に書き込めなかった注釈がある。 */
  pending: boolean;
  position?: { page: number; y: number; zoom: number } | null;
}

export interface OutlineItem {
  title: string;
  page: number | null;
  depth: number;
  /** ページの上からの高さ（pt）。 */
  y: number | null;
}

/** 引用文献の1件。 */
export interface Reference {
  /** 番号。番号のない一覧では空。 */
  label: string;
  text: string;
  /** 論文を特定できないときに開く、検索のページ。 */
  search_url: string;
}

/** 引用文献が指す論文。 */
export interface Cited {
  biblio: Biblio | null;
  url: string | null;
  /** 取り込み済みなら、その論文。 */
  paper: Id | null;
  has_pdf: boolean;
  /** 抄録の訳文。 */
  abstract_ja: string | null;
}

export interface Selected {
  text: string;
  rects: Box[];
}

/** 訳す前の段落。 */
export interface Paragraph {
  size: number;
  source: string;
  text: string;
  parts: { page: number; rect: PdfRect; chars: number }[];
}

export interface TranslationText {
  file: Id;
  paragraphs: {
    size: number;
    source: string;
    text: string;
    parts: { page: number; rect: PdfRect; text: string }[];
  }[];
}

export interface Duplicate {
  token: number;
  file: string;
  paper: Id;
  title: string;
  in_trash: boolean;
  has_main: boolean;
}

export interface Fillable {
  token: number;
  items: { title: string; fields: string }[];
}

export interface PaperDetail {
  paper: Paper;
  notes: Annotation[];
  title_ja: string | null;
  abstract_ja: string | null;
}

export interface Imported {
  added: number;
  known: number;
  problems: string[];
  duplicate?: Duplicate;
  fillable?: Fillable | null;
}

export interface Form {
  csl_type: string;
  title: string;
  authors: string;
  container_title: string;
  container_title_short: string;
  issued: string;
  volume: string;
  issue: string;
  page: string;
  publisher: string;
  doi: string;
  pmid: string;
  abstract_text: string;
  keywords: string;
}

export interface Copyable {
  plain: string;
  html: string;
  markdown: string;
}

export interface Citation {
  numeric: boolean;
  citation: Copyable;
  references: Copyable;
}

export interface Style {
  id: string;
  title: string;
}

export interface MarkRow {
  id: Id | null;
  name: string | null;
  shape: string;
  color: string;
  deleted: boolean;
}

/** 開いてから最初の同期の進み具合。`all` が0なら、まだ調べている。 */
export interface Progress {
  done: number;
  all: number;
}

/** 操作ごとの `[引数, 結果]`。 */
export interface Ops {
  sync: [{}, { changed: boolean; error: string | null }];
  loading: [{}, Progress | null];
  library_id: [{}, Id];
  state: [{ label_sort: LabelSort }, { counts: Counts; labels: Label[]; marks: Mark[] }];
  list: [ListQuery, Row[]];
  paper: [{ id: Id }, PaperDetail];
  set_mark: [{ ids: Id[]; mark: Id; on: boolean }, null];
  set_read_later: [{ ids: Id[]; on: boolean }, null];
  set_memo: [{ id: Id; text: string }, null];
  add_label: [{ ids: Id[]; path: string }, null];
  remove_label: [{ id: Id; label: Id }, null];
  /** 下位のラベルも外す。 */
  leave_label: [{ ids: Id[]; label: Id }, null];
  trash: [{ ids: Id[] }, null];
  restore: [{ ids: Id[] }, null];
  purge: [{ ids: Id[] }, null];
  delete_file: [{ id: Id; file: Id }, null];
  delete_attachment: [{ id: Id; file: Id }, null];
  /** 今のPDFに付けられなかった数を返す。 */
  attach_waiting: [{ id: Id }, number];
  /** 補足のPDFを本文にし、今の本文を補足にする。 */
  make_main: [{ id: Id; file: Id }, null];
  delete_waiting: [{ id: Id; note: string }, null];
  create_label: [{ parent: Id | null; name: string }, unknown];
  rename_label: [{ id: Id; name: string }, null];
  delete_label: [{ id: Id }, null];
  move_label: [{ id: Id; parent: Id | null; before: Id | null }, null];
  update_marks: [{ rows: MarkRow[] }, null];
  resolve_duplicate: [
    { token: number; choice: { type: "new" | "skip" } | { type: "merge"; paper: Id } },
    boolean,
  ];
  fill_references: [{ token: number; fill: boolean }, number];
  add_identifiers: [{ text: string }, Imported];
  find_pdfs: [{ ids: Id[] }, { text: string; failed: boolean; links: OpenLink[] }];
  duplicates: [{}, DuplicateGroup[]];
  duplicate_choices: [{ ids: Id[] }, DuplicateChoices];
  merge: [{ keep: Id; others: Id[] }, null];
  merge_certain: [{}, { n: number; error: string | null }];
  keep_apart: [{ ids: Id[]; others: Id[] }, null];
  check_retractions: [Record<string, never>, { found: number; more: boolean }];
  form: [{ id: Id }, Form];
  save_form: [{ id: Id; form: Form }, null];
  fetch_form: [{ form: Form; pmid: boolean }, Form];
  styles: [{}, Style[]];
  cite: [{ ids: Id[]; style: string }, Citation];
  export: [{ ids: Id[]; format: string }, { text: string; extension: string }];
  settings: [{}, { template: string; presets: string[] }];
  check_template: [{ template: string; paper: Id | null }, { error?: string; name?: string | null }];
  set_template: [
    { template: string; rename: boolean },
    { done: number; failed: number; error: string | null } | null,
  ];
  open_pdf: [{ paper: Id; file: Id }, OpenedPdf];
  close_pdf: [{ doc: number }, null];
  check_pdf: [
    { doc: number; digest: string; revision: string | null },
    { revision: string; opened?: OpenedPdf } | null,
  ];
  put_note: [{ paper: Id; note: Annotation }, Annotation[]];
  write_notes: [
    { paper: Id; file: Id; reopen: boolean },
    OpenedPdf | { refused: string } | null,
  ];
  save_position: [{ paper: Id; file: Id; page: number; y: number; zoom: number }, null];
  lines: [{ doc: number; page: number }, Box[]];
  caret: [{ doc: number; page: number; x: number; y: number }, number | null];
  select: [{ doc: number; page: number; anchor: number; x: number; y: number }, Selected | null];
  word: [{ doc: number; page: number; x: number; y: number }, Selected | null];
  search: [
    { doc: number; page: number; query: string; case_sensitive: boolean; regex: boolean },
    Box[][],
  ];
  heading: [{ doc: number; title: string; page: number; y: number | null }, Box[]];
  references: [{ doc: number }, Reference[]];
  cited: [{ text: string; known?: Biblio | null }, Cited];
  translation: [{ paper: Id }, TranslationText | null];
  paragraphs: [{ doc: number }, Paragraph[]];
  /** 訳文を、段落の部分ごとに分ける。 */
  split_paragraph: [{ paragraph: Paragraph }, TranslationText["paragraphs"][number]];
  /** デスクトップ版で訳したものがあれば、保存せずに `false` を返す。 */
  save_translation: [{ paper: Id; file: Id; paragraphs: Paragraph[] }, boolean];
  save_translated: [
    { field: "title" | "abstract"; items: { id: Id; source: string; text: string }[] },
    null,
  ];
}

interface Waiting {
  resolve: (value: never) => void;
  reject: (reason: Error) => void;
}

let worker: Worker | undefined;
let waiting = new Map<number, Waiting>();
let next = 0;
let onCrash: (detail: string) => void = () => {};

/** Workerが止まったときに呼ぶ処理。止まったWorkerは捨ててあり、次の呼び出しで作り直す。 */
export function whenCrashed(f: (detail: string) => void) {
  onCrash = f;
}

let onSignedOut = () => {};
/** Google Driveのログインが切れたとき。 */
export const whenSignedOut = (f: () => void) => {
  onSignedOut = f;
};

let onChange = () => {};
/** ほかのアプリや端末がフォルダを変えたとき。 */
export const whenChanged = (f: () => void) => {
  onChange = f;
};

function crashed(detail: string) {
  worker?.terminate();
  worker = undefined;
  const all = [...waiting.values()];
  waiting = new Map();
  for (const w of all) w.reject(new Error(detail));
  onCrash(detail);
}

function connect(): Worker {
  if (worker) return worker;
  worker = new Worker(new URL("./worker/index.ts", import.meta.url), { type: "module" });
  worker.onmessage = ({ data }) => {
    if ("crash" in data) return crashed(data.crash);
    if ("changed" in data) return onChange();
    if ("signedOut" in data) return onSignedOut();
    const w = waiting.get(data.id);
    waiting.delete(data.id);
    if ("error" in data) w?.reject(new Error(data.error));
    else w?.resolve(data.result as never);
  };
  worker.onerror = (e) => crashed(e.message);
  return worker;
}

function call<T>(method: string, args: unknown[], transfer: Transferable[] = []): Promise<T> {
  return new Promise((resolve, reject) => {
    const id = next++;
    const target = connect();
    waiting.set(id, { resolve, reject });
    target.postMessage({ id, method, args }, transfer);
  });
}

export const api = {
  open: (root: FileSystemDirectoryHandle, device: string) => call<void>("open", [root, device]),
  openDrive: (settings: DriveSettings, root: string, device: string) =>
    call<void>("openDrive", [settings, root, device]),
  beginLogin: (settings: DriveSettings, redirect: string, stay: boolean, secret?: string) =>
    call<string>("beginLogin", [settings, redirect, stay, secret]),
  finishLogin: (settings: DriveSettings, query: string) =>
    call<void>("finishLogin", [settings, query]),
  isSignedIn: (settings: DriveSettings) => call<boolean>("isSignedIn", [settings]),
  hasSecret: (clientId: string) => call<boolean>("hasSecret", [clientId]),
  driveFolders: (settings: DriveSettings, create: boolean) =>
    call<DriveFolder[]>("driveFolders", [settings, create]),
  logout: (settings: DriveSettings) => call<void>("logout", [settings]),
  checkClientId: (text: string) => call<string>("checkClientId", [text]),
  importDriveSettings: (data: ArrayBuffer) => call<DriveSettings>("importDriveSettings", [data]),
  language: (name: string) => call<void>("language", [name]),
  import: (name: string, data: ArrayBuffer) => call<Imported>("import", [name, data], [data]),
  /** 同じものがすでにあれば `false`。 */
  addFile: (paper: Id, name: string, data: ArrayBuffer) =>
    call<boolean>("addFile", [paper, name, data], [data]),
  attachment: (paper: Id, file: Id) => call<Uint8Array<ArrayBuffer>>("attachment", [paper, file]),
  addStyle: (data: ArrayBuffer) => call<Style>("addStyle", [data], [data]),
  render: (handle: number, page: number, width: number) =>
    call<ImageBitmap>("render", [handle, page, width]),
  outline: (handle: number) => call<OutlineItem[]>("outline", [handle]),
};

/** Rustの操作を1つ行う。 */
export const run = <K extends keyof Ops>(op: K, args: Ops[K][0]): Promise<Ops[K][1]> =>
  call("run", [JSON.stringify({ op, ...args })]);
