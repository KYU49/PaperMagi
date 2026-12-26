// 画面の状態と、それを変える操作。

import { batch, computed, effect, signal } from "@preact/signals";
import {
  api,
  run,
  whenChanged,
  whenCrashed,
  whenSignedOut,
  type Attachment,
  type Counts,
  type Duplicate,
  type Fillable,
  type Id,
  type Imported,
  type Label,
  type LabelSort,
  type Mark,
  type OpenLink,
  type Ops,
  type Paper,
  type PaperDetail,
  type PaperFile,
  type Progress,
  type Row,
  type Scope,
  type SortKey,
} from "./api";
import {
  lastFolder,
  rememberFolder,
  save,
  stored,
  type DriveLibrary,
  type DriveSettings,
  type LastView,
} from "./config";
import {
  browserLibrary,
  exportLibrary,
  importLibrary,
  inArtifact,
  saveFromArtifact,
} from "./artifact";
import { HERE, signIn } from "./drive";
import { language, tr } from "./i18n";
import { Reader } from "./reader/reader";

/** 他の端末での変更を確かめる間隔（ミリ秒）。 */
const SYNC_INTERVAL = 30_000;
/** 開いてから最初の同期の間に、読めた論文を画面に出す間隔（ミリ秒）。 */
const LOADING_INTERVAL = 1000;
/** 撤回の確認を続けて行うときに空ける時間（ミリ秒）。 */
const RETRACTION_INTERVAL = 1500;
/** Workerがこの時間（ミリ秒）のうちに再び止まったら、同じ原因とみなして作り直さない。 */
const CRASH_INTERVAL = 20_000;
/** 成功の知らせを出しておく時間（ミリ秒）。 */
const STATUS_TIME = 6_000;
/** 知らせに入れるタイトルの長さ。 */
const TITLE_IN_MESSAGE = 40;
/** まとめて開ける論文の数。間違えて全ての論文を選んだまま開かないようにする。 */
export const MAX_OPEN = 50;

export interface Sort {
  key: SortKey;
  ascending: boolean;
}

/** 並べ替えの初期状態（追加した日の新しい順）。 */
const DEFAULT_SORT: Sort = { key: "added_at", ascending: false };

export type SettingsForm = Ops["settings"][1];

export type Modal =
  | { type: "duplicates"; list: Duplicate[]; fillable: Fillable[] }
  | { type: "references"; list: Fillable[] }
  | { type: "identifiers" }
  | { type: "links"; links: OpenLink[] }
  | { type: "problems"; list: string[] }
  | { type: "merge"; ids: Id[] }
  | { type: "purge"; ids: Id[] }
  /** `below` なら、下位のラベルも外す。 */
  | { type: "remove_label"; papers: Id[]; label: Label; below?: boolean }
  | { type: "delete_label"; label: Label }
  | { type: "trash_file"; paper: Id; file: PaperFile }
  | { type: "trash_attachment"; paper: Id; file: Attachment }
  | { type: "delete_waiting"; paper: Id; note: string }
  | { type: "delete_note"; reader: Reader; id: string }
  | { type: "cite"; ids: Id[] }
  | { type: "edit"; id: Id }
  | { type: "marks" }
  | { type: "settings"; form: SettingsForm }
  | { type: "drive" };

/** 押した位置に開くメニュー。 */
export type Menu = { x: number; y: number } & (
  | { type: "marks"; ids: Id[] }
  | { type: "label"; label: Label }
  | { type: "label_sort" }
  /** 選んでいる論文。 */
  | { type: "papers" }
  | { type: "file"; paper: Id; file: PaperFile }
  | { type: "attachment"; paper: Id; file: Attachment }
  | { type: "import" }
  | { type: "library" }
);

/** 論文の保存先。 */
export type Library =
  | { type: "folder"; handle: FileSystemDirectoryHandle }
  | ({ type: "drive" } & DriveLibrary);

export const libraryName = (l: Library) => (l.type === "drive" ? l.folder.name : l.handle.name);

export const folder = signal<Library | null>(null);

/** 開いているフォルダ。左下のボタンの説明に出す。ブラウザからは、フォルダの名前しか分からない。 */
export function libraryPlace(): string {
  const l = folder.value;
  if (!l || inArtifact) return tr("folder.other");
  return l.type === "drive" ? `${tr("drive.title")}: ${libraryName(l)}` : libraryName(l);
}
/** 前に開いたが、許可やログインがまだの保存先。 */
export const previous = signal<Library | null>(null);
/** Google Driveのログインが切れている。 */
export const signedOut = signal(false);
/** ログインの窓を開いている間、やめるための関数。 */
export const signingIn = signal<(() => void) | null>(null);
export const opening = signal(false);
/** 開いた後に、保存先を裏で調べている。 */
export const filling = signal(false);
export const progress = signal<Progress | null>(null);

const NO_COUNTS: Counts = {
  all: 0,
  read_later: 0,
  recently_added: 0,
  recently_read: 0,
  unsorted: 0,
  metadata_only: 0,
  retracted: 0,
  duplicates: 0,
  trash: 0,
  labels: {},
  marks: {},
};
export const counts = signal<Counts>(NO_COUNTS);
export const labels = signal<Label[]>([]);
export const labelSort = signal<LabelSort>(stored.labelSort ?? "manual");
export const marks = signal<Mark[]>([]);

export const scope = signal<Scope>({ type: "all" });
export const search = signal("");
/** 検索のとき、開いている分類ではなく全体から探す。 */
export const searchAll = signal(false);
export const sort = signal<Sort>(DEFAULT_SORT);
export const rows = signal<Row[]>([]);
export const selected = signal<Id[]>([]);
export const detail = signal<PaperDetail | null>(null);

/** 題名の訳文があれば、一覧に出す。 */
export const titlesTranslated = signal(stored.titlesTranslated ?? true);
/** 抄録の訳文があっても、原文を出す。 */
export const abstractOriginal = signal(stored.abstractOriginal ?? false);
effect(() =>
  save({ titlesTranslated: titlesTranslated.value, abstractOriginal: abstractOriginal.value }),
);

export const tabs = signal<Reader[]>([]);
/** 開いているPDF。`null` は論文リスト。 */
export const active = signal<Reader | null>(null);
export const spread = signal(stored.spread ?? false);
export const side = signal<"notes" | "info">("notes");

export const DETAIL_RANGE = [240, 560] as const;
const windowWidth = signal(innerWidth);
addEventListener("resize", () => (windowWidth.value = innerWidth));
export const chosenWidth = signal(stored.detailWidth ?? 320);
effect(() => save({ detailWidth: chosenWidth.value }));
/** 右の欄の幅。一覧でも論文を読むときも同じ。狭いウィンドウでは、4割までにする。 */
export const detailWidth = computed(() =>
  Math.min(chosenWidth.value, Math.max(windowWidth.value * 0.4, DETAIL_RANGE[0])),
);

export const modal = signal<Modal | null>(null);
export const menu = signal<Menu | null>(null);
export const palette = signal(false);
export const status = signal<{
  text: string;
  error: boolean;
  /** 取り込めなかったもの。一覧で出す。 */
  problems?: string[];
  /** この論文を読んでいる間だけ出す。 */
  reader?: Reader;
} | null>(null);

export const searching = computed(() => search.value.trim() !== "");
/** 選んでいるか、開いている論文。一覧に出ている順。 */
export const chosen = computed<Id[]>(() => {
  if (active.value) return [active.value.paper];
  const ids = new Set(selected.value);
  return rows.value.filter((r) => ids.has(r.id)).map((r) => r.id);
});

export const sameScope = (a: Scope, b: Scope) => JSON.stringify(a) === JSON.stringify(b);

/** 開いているフォルダのID。前のタブを戻すまでは `null`。 */
const libraryId = signal<Id | null>(null);

effect(() => {
  const library = libraryId.value;
  if (!library) return;
  const tab = (t: Reader) => ({ paper: t.paper, file: t.files.value[t.file.value]?.id });
  const view = tabs.value.map(tab);
  const shown = active.value ? tabs.value.indexOf(active.value) : -1;
  save({ lastView: { library, scope: scope.value, tabs: view, active: shown } });
});

/** 前に開いていたタブを戻す。PDFは、見るときまで読み込まない。 */
async function restoreTabs(library: Id, last?: LastView) {
  const opened = folder.value;
  const found: { reader: Reader; on: boolean }[] = [];
  for (const [i, t] of (last?.tabs ?? []).entries()) {
    // 消えた論文と、ゴミ箱に入れた論文は開かない
    const paper = (await run("paper", { id: t.paper }).catch(() => null))?.paper;
    if (!paper || paper.deleted_at || activeFiles(paper).length === 0) continue;
    found.push({ reader: new Reader(paper, activeFiles(paper), t.file), on: i === last!.active });
  }
  // 読み込みを待つ間に、別のフォルダを開いたとき
  if (folder.value !== opened) return;
  batch(() => {
    // 待つ間に、もう論文を開いているとき
    if (tabs.value.length === 0) {
      tabs.value = found.map((f) => f.reader);
      const shown = found.find((f) => f.on);
      if (shown) activate(shown.reader);
    }
    libraryId.value = library;
  });
}

// ---- 知らせ ----

let statusTimer = 0;

export function say(text: string) {
  clearTimeout(statusTimer);
  status.value = { text, error: false };
  statusTimer = window.setTimeout(() => (status.value = null), STATUS_TIME);
}

export const reason = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** 失敗は、閉じるまで出しておく。 */
export function fail(e: unknown) {
  clearTimeout(statusTimer);
  status.value = { text: reason(e), error: true };
}

/** 読んでいる論文についての失敗。離れたら消す。 */
export function failReading(reader: Reader, key: string, detail: string) {
  const title = reader.title.value;
  const short = title.length > TITLE_IN_MESSAGE ? `${title.slice(0, TITLE_IN_MESSAGE).trimEnd()}…` : title;
  clearTimeout(statusTimer);
  status.value = { text: tr(key, { title: short, detail }), error: true, reader };
}

/** 失敗したら知らせる。成功したら `true`。 */
export async function attempt(f: () => Promise<unknown>): Promise<boolean> {
  try {
    await f();
    return true;
  } catch (e) {
    fail(e);
    return false;
  }
}

// ---- フォルダ ----

/** このブラウザで、手元のフォルダを読み書きできるか。 */
export const supported = !inArtifact && "showDirectoryPicker" in window;

export async function chooseFolder() {
  let handle: FileSystemDirectoryHandle;
  try {
    handle = await showDirectoryPicker({ id: "library", mode: "readwrite" });
  } catch (e) {
    // 選ばずに閉じたとき
    if (e instanceof DOMException && e.name === "AbortError") return;
    return fail(tr("folder.open_failed", { detail: reason(e) }));
  }
  await openFolder(handle);
}


/** 押したときの処理の中で呼ぶ。許可を求める画面が出ることがある。 */
export async function openFolder(handle: FileSystemDirectoryHandle) {
  await attempt(async () => {
    const granted = await handle.requestPermission({ mode: "readwrite" });
    if (granted === "granted") await load({ type: "folder", handle });
  });
}

/** 前に開いた保存先を、もう一度開く。押したときの処理の中で呼ぶ。 */
export async function openLibrary(l: Library) {
  if (l.type === "folder") return openFolder(l.handle);
  await attempt(async () => {
    const ready = await api.isSignedIn(l.settings);
    if (ready || (await signInDrive(l.settings))) await load(l);
  });
}

/** 前に使ったGoogle Driveのフォルダ。今開いていれば `null`。 */
export function otherDrive(): Library | null {
  const drive = stored.drive;
  return drive && folder.value?.type !== "drive" ? { type: "drive", ...drive } : null;
}

whenSignedOut(() => (signedOut.value = true));

/**
 * Googleにログインする。途中でやめたら `false`。押したときの処理の中で呼ぶ。
 * `secret` は、クライアントシークレットを新しく入力したときだけ渡す。
 */
export async function signInDrive(settings: DriveSettings, secret?: string): Promise<boolean> {
  signingIn.value?.();
  const login = signIn(() => api.beginLogin(settings, HERE, !stored.signInEachTime, secret));
  signingIn.value = login.cancel;
  try {
    await api.finishLogin(settings, await login.done);
    signedOut.value = false;
    // ログインが切れたために出たエラーは、もう関係がない
    status.value = null;
    return true;
  } catch (e) {
    if (e === "cancelled") return false;
    if (e === "popup") throw new Error(tr("drive.popup"));
    throw e;
  } finally {
    if (signingIn.value === login.cancel) signingIn.value = null;
  }
}

/** ログインが切れた後に、開いている論文はそのままで、ログインし直す。 */
export async function signInAgain() {
  const l = folder.value;
  if (l?.type !== "drive") return;
  await attempt(async () => {
    if (await signInDrive(l.settings)) await sync();
  });
}

/** Google Driveからログアウトして、開いているものを閉じる。 */
export async function signOutDrive() {
  const l = folder.value;
  if (l?.type !== "drive") return;
  modal.value = null;
  libraryId.value = null;
  await closeAllTabs();
  await attempt(() => api.logout(l.settings));
  batch(() => {
    signedOut.value = true;
    folder.value = null;
    previous.value = l;
  });
}

/** 開いた後に、保存先を裏で調べる。読めた論文から一覧に出す。 */
async function fill() {
  const opened = folder.value;
  const show = async () => {
    const p = await run("loading", {}).catch(() => null);
    if (!p || folder.value !== opened || !filling.value) return;
    const { done, all } = progress.value ?? {};
    progress.value = p;
    if (p.done !== done || p.all !== all) await Promise.all([refreshState(), refresh()]);
  };
  filling.value = true;
  const timer = setInterval(() => void show().catch(() => {}), LOADING_INTERVAL);
  await sync();
  clearInterval(timer);
  if (folder.value !== opened) return;
  batch(() => {
    filling.value = false;
    progress.value = null;
  });
}

export async function load(library: Library) {
  const before = folder.value;
  libraryId.value = null;
  await closeAllTabs();
  opening.value = true;
  try {
    await api.language(language.value);
    if (library.type === "drive") {
      await api.openDrive(library.settings, library.folder.id, stored.device);
    } else {
      await api.open(library.handle, stored.device);
    }
    const id = await run("library_id", {});
    const last = stored.lastView?.library === id ? stored.lastView : undefined;
    batch(() => {
      folder.value = library;
      if (library.type === "drive") signedOut.value = false;
      previous.value = null;
      scope.value = last?.scope ?? { type: "all" };
      search.value = "";
      sort.value = DEFAULT_SORT;
      selected.value = [];
      detail.value = null;
      modal.value = null;
      status.value = null;
    });
    await reload();
    await restoreTabs(id, last);
    void fill().then(checkRetractions);
    save({ lastDrive: library.type === "drive" });
    if (library.type === "drive") {
      save({ drive: { settings: library.settings, folder: library.folder } });
    } else {
      await rememberFolder(library.handle).catch(() => {});
    }
  } catch (e) {
    // 前に開いていたものは、もう閉じている
    folder.value = null;
    previous.value = library.type === "drive" ? library : (before ?? library);
    fail(tr("folder.open_failed", { detail: reason(e) }));
  } finally {
    opening.value = false;
  }
}

/** 前のフォルダを調べ終わったか。それまでは、ボタンを出さない。後から増えると押し間違える。 */
export const ready = signal(false);

/** 起動したとき。前のフォルダを、許可が残っていればそのまま開く。 */
export async function start() {
  await reopen().catch(() => {});
  ready.value = true;
}

/** Artifactの中のライブラリに、手元のフォルダの内容を読み込む。 */
export async function readFolder() {
  await attempt(async () => {
    const handle = await browserLibrary();
    const n = await importLibrary(handle, (done, all) => say(tr("folder.reading", { done, all })));
    if (n === null) return;
    if (n === false) throw new Error(tr("artifact.not_library"));
    await load({ type: "folder", handle });
    say(tr("artifact.read", { n }));
  });
}

/** Artifactの中のライブラリを、ZIPで保存する。 */
export async function writeZip() {
  await attempt(async () => {
    say(tr("artifact.writing"));
    const path = await saveFromArtifact("PaperLibrary.zip", await exportLibrary(await browserLibrary()));
    if (path) say(tr("cite.exported", { path }));
    else status.value = null;
  });
}

async function reopen() {
  if (inArtifact) return load({ type: "folder", handle: await browserLibrary() });
  if (import.meta.env.DEV && location.search.includes("opfs")) {
    // 画面の確認用。ブラウザの中の領域を、同期フォルダの代わりにする
    const root = await navigator.storage.getDirectory();
    const handle = await root.getDirectoryHandle("test-library", { create: true });
    return load({ type: "folder", handle });
  }
  if (stored.lastDrive && stored.drive) {
    const library: Library = { type: "drive", ...stored.drive };
    if (await api.isSignedIn(library.settings)) return load(library);
    // ログインの窓は、ボタンを押さないと開けない
    previous.value = library;
    return;
  }
  const handle = supported ? await lastFolder() : undefined;
  if (!handle) return;
  const granted = await handle.queryPermission({ mode: "readwrite" });
  if (granted === "granted") await load({ type: "folder", handle });
  else previous.value = { type: "folder", handle };
}

let lastCrash = 0;

whenCrashed(async (detail) => {
  const library = folder.value;
  const now = Date.now();
  const again = now - lastCrash < CRASH_INTERVAL;
  lastCrash = now;
  console.error(detail);
  // 止まった原因のPDFを、もう一度開かないようにする
  save({ lastView: undefined });
  batch(() => {
    libraryId.value = null;
    // 開いていたPDFの番号は、作り直したWorkerでは使えない
    tabs.value = [];
    active.value = null;
    modal.value = null;
  });
  // Google Driveのログインは、保存していなければ、止まったWorkerと一緒に消えている
  const usable = library?.type !== "drive" || (await api.isSignedIn(library.settings));
  if (library && usable && !again) {
    await load(library);
  } else {
    folder.value = null;
    previous.value = library;
    await api.language(language.value);
  }
  fail(tr("common.failed", { detail }));
});

effect(() => {
  document.documentElement.lang = language.value;
  // エラーの文は、保存先を開く前（接続の設定中）にも出る
  void api.language(language.value).then(() => folder.peek() && refreshState());
});

// ---- 更新 ----

/** 調べている保存先。 */
let syncing: Library | null = null;

/** 他の端末での変更を取り込む。 */
export async function sync() {
  const opened = folder.value;
  if (!opened || syncing === opened) return;
  if (opened.type === "drive" && signedOut.value) return;
  syncing = opened;
  try {
    for (const t of tabs.value) void t.checkFile();
    const r = await run("sync", {});
    if (folder.value !== opened) return;
    if (r.error) fail(tr("folder.unreadable", { detail: r.error }));
    if (r.changed) await reload();
  } catch (e) {
    // 別の保存先を開くと、途中でやめる
    if (folder.value === opened && !opening.value) {
      fail(tr("folder.check_failed", { detail: reason(e) }));
    }
  } finally {
    if (syncing === opened) syncing = null;
  }
}

const syncIfVisible = () => {
  if (document.visibilityState === "visible" && !opening.value) void sync();
};
setInterval(syncIfVisible, SYNC_INTERVAL);
whenChanged(syncIfVisible);
document.addEventListener("visibilitychange", syncIfVisible);

export async function refreshState() {
  const s = await run("state", { label_sort: labelSort.value });
  batch(() => {
    counts.value = s.counts;
    labels.value = s.labels;
    marks.value = s.marks;
  });
}

let listing = 0;

/** 一覧を読み直す。続けて呼ばれたら、最後の結果だけを使う。 */
export async function refresh() {
  const number = ++listing;
  const everywhere = searching.value && searchAll.value;
  const result = await run("list", {
    scope: everywhere ? { type: "all" } : scope.value,
    search: search.value,
    sort: sort.value.key,
    ascending: sort.value.ascending,
  });
  if (number === listing) rows.value = result;
}

let loading = 0;

export async function loadDetail() {
  const number = ++loading;
  const id = active.value?.paper ?? selected.value.at(-1);
  // 消えた論文を選んでいたときは、右の欄を閉じる
  const found = id ? await run("paper", { id }).catch(() => null) : null;
  if (number !== loading) return;
  detail.value = found;
  if (found) tabs.value.find((t) => t.paper === found.paper.id)?.mergeNotes(found.notes);
}

export async function reload() {
  await attempt(() => Promise.all([refreshState(), refresh(), loadDetail()]));
  const { labels: l, marks: m } = counts.value;
  const s = scope.value;
  // 見ていたラベルやマークを、他の端末で消したとき
  const gone =
    (s.type === "label" && !(s.value in l) && !labels.value.some((x) => x.id === s.value)) ||
    (s.type === "mark" && !(s.value in m) && !marks.value.some((x) => x.id === s.value));
  if (gone) selectScope({ type: "all" });
}

/** 論文を変更して、表示を更新する。 */
export async function change<K extends keyof Ops>(op: K, args: Ops[K][0]) {
  await attempt(() => run(op, args));
  await reload();
}

// ---- 一覧 ----

export function selectScope(to: Scope) {
  batch(() => {
    activate(null);
    scope.value = to;
    searchAll.value = false;
    selected.value = [];
    detail.value = null;
  });
  void attempt(refresh);
}

export function setSearch(text: string) {
  batch(() => {
    if (!text.trim()) searchAll.value = false;
    search.value = text;
  });
  void attempt(refresh);
}

/** 順、逆順、初期状態の3つを切り替える。 */
export function sortBy(key: SortKey) {
  // 日付と年は新しい順、文字は昇順から始める
  const first = key !== "last_read_at" && key !== "year";
  const now = sort.value;
  if (now.key !== key) sort.value = { key, ascending: first };
  else if (now.ascending === first) sort.value = { key, ascending: !first };
  else sort.value = DEFAULT_SORT;
  void attempt(refresh);
}

let anchor: Id | undefined;

export function clickRow(row: Row, e: MouseEvent) {
  const ids = rows.value.map((r) => r.id);
  const [from, to] = [anchor ? ids.indexOf(anchor) : -1, ids.indexOf(row.id)];
  if (e.shiftKey && from >= 0) {
    selected.value = ids.slice(Math.min(from, to), Math.max(from, to) + 1);
  } else {
    const now = selected.value;
    if (!(e.ctrlKey || e.metaKey)) selected.value = [row.id];
    else if (now.includes(row.id)) selected.value = now.filter((id) => id !== row.id);
    else selected.value = [...now, row.id];
    anchor = row.id;
  }
  void loadDetail();
}

/** 右クリックした論文を選び、メニューを開く。選んである論文なら、選択を変えない。 */
export function openPaperMenu(row: Row, e: MouseEvent) {
  e.preventDefault();
  if (!selected.value.includes(row.id)) {
    selected.value = [row.id];
    anchor = row.id;
    void loadDetail();
  }
  menu.value = { type: "papers", x: e.clientX, y: e.clientY };
}

export function sortLabels(sort: LabelSort) {
  labelSort.value = sort;
  save({ labelSort: sort });
  void attempt(refreshState);
}

/** 一覧で1つの論文を選ぶ。 */
export function showInList(id: Id) {
  selectScope({ type: "all" });
  selected.value = [id];
  void loadDetail();
}

export async function toTrash(ids: Id[]) {
  selected.value = [];
  await change("trash", { ids });
}

export async function restoreSelected() {
  const ids = selected.value;
  selected.value = [];
  await change("restore", { ids });
}

// ---- 撤回の確認と、公開版のPDF ----

/** 撤回された論文がないかを、裏で調べる。通信できなければ、次に開いたときに調べる。 */
async function checkRetractions() {
  const opened = folder.value;
  let found = 0;
  try {
    for (let more = true; more; ) {
      const r = await run("check_retractions", {});
      if (folder.value !== opened) return;
      found += r.found;
      more = r.more;
      if (more) await new Promise((done) => setTimeout(done, RETRACTION_INTERVAL));
    }
  } catch {
    // 急ぐものではないので、知らせない
  }
  if (found === 0 || folder.value !== opened) return;
  say(tr("retraction.found", { n: found }));
  await reload();
}

/** 無料で公開されているPDFを探して追加する。 */
export async function findPdfs(ids: Id[]) {
  say(tr("pdf.finding"));
  await attempt(async () => {
    const r = await run("find_pdfs", { ids });
    if (r.failed) fail(r.text);
    else if (r.text) say(r.text);
    else status.value = null;
    if (r.links.length > 0 && !modal.value) modal.value = { type: "links", links: r.links };
  });
  await reload();
}

// ---- 取り込み ----

function pickFiles(accept: string, then: (files: File[]) => Promise<void>) {
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.accept = accept;
  input.onchange = () => void then([...(input.files ?? [])]);
  input.click();
}

export const chooseFiles = () => pickFiles(".pdf,.bib,.bibtex,.ris,.json,.txt", importFiles);

export async function importFiles(files: File[]) {
  if (!folder.value || files.length === 0) return;
  say(tr("import.running", { n: files.length }));
  let [added, known] = [0, 0];
  const problems: string[] = [];
  const duplicates: Duplicate[] = [];
  const fillable: Fillable[] = [];
  for (const f of files) {
    try {
      const r = await api.import(f.name, await f.arrayBuffer());
      added += r.added;
      known += r.known;
      // 論文のPDFの知らせには、ファイル名が入っている
      const pdf = f.name.toLowerCase().endsWith(".pdf");
      problems.push(...r.problems.map((p) => (pdf ? p : `${f.name}: ${p}`)));
      if (r.duplicate) duplicates.push(r.duplicate);
      if (r.fillable) fillable.push(r.fillable);
    } catch (e) {
      problems.push(`${f.name}: ${reason(e)}`);
    }
  }
  reportAdded({ added, known, problems });
  if (duplicates.length) modal.value = { type: "duplicates", list: duplicates, fillable };
  else if (fillable.length) modal.value = { type: "references", list: fillable };
  await reload();
}

export function reportAdded({ added, known, problems }: Imported) {
  const parts: string[] = [];
  if (added > 0 || (known === 0 && problems.length === 0)) {
    parts.push(tr("import.added", { n: added }));
  }
  if (known > 0) parts.push(tr("import.known", { n: known }));
  if (problems.length === 1) parts.push(problems[0]);
  else if (problems.length) {
    parts.push(tr("import.failed", { n: problems.length, detail: problems[0] }));
  }
  const text = parts.join(" / ");
  clearTimeout(statusTimer);
  if (problems.length > 1) status.value = { text, error: true, problems };
  else if (problems.length) fail(text);
  else say(text);
}

// ---- タブ ----

export const activeFiles = (p: Paper) => p.files.filter((f) => !f.deleted_at);
export const activeAttachments = (p: Paper) => (p.attachments ?? []).filter((f) => !f.deleted_at);

export function activate(reader: Reader | null) {
  menu.value = null;
  if (active.value === reader) return;
  reader?.wake();
  active.value = reader;
  const about = status.value?.reader;
  if (about && about !== reader) status.value = null;
  void loadDetail();
}

/** `file` は表示するPDF。なければ、開いているときはそのまま、開いていなければ本文。 */
export async function openPaper(id: Id, file?: Id) {
  const open = tabs.value.find((t) => t.paper === id);
  if (open) {
    if (file) open.showFile(file);
    return activate(open);
  }
  await attempt(async () => {
    const { paper } = await run("paper", { id });
    // 読み込みを待つ間に、もう一度開かれたとき
    if (tabs.value.some((t) => t.paper === id)) return;
    if (activeFiles(paper).length === 0) return say(tr("reader.no_pdf"));
    const reader = new Reader(paper, activeFiles(paper), file);
    tabs.value = [...tabs.value, reader];
    activate(reader);
  });
}

/** いくつもの論文を、それぞれのタブで開く。PDFのない論文は開かない。 */
export async function openPapers(ids: Id[]) {
  await attempt(async () => {
    const opened = folder.value;
    const found = await Promise.all(ids.map((id) => run("paper", { id })));
    if (folder.value !== opened) return;
    const isOpen = (id: Id) => tabs.value.some((t) => t.paper === id);
    const readers = found
      .map((d) => d.paper)
      .filter((p) => !isOpen(p.id) && activeFiles(p).length > 0)
      .map((p) => new Reader(p, activeFiles(p)));
    tabs.value = [...tabs.value, ...readers];
    const first = ids.map((id) => tabs.value.find((t) => t.paper === id)).find(Boolean);
    if (first) activate(first);
    else say(tr("reader.no_pdf"));
  });
}

export async function closeTab(reader: Reader) {
  const i = tabs.value.indexOf(reader);
  tabs.value = tabs.value.filter((t) => t !== reader);
  if (active.value === reader) activate(tabs.value[i - 1] ?? null);
  await reader.close();
  // 開いた日などが変わっている
  if (!active.value) await attempt(() => Promise.all([refresh(), refreshState()]));
}

/** 論文のタブを閉じる。書きかけの注釈の保存が終わるまで待つ。 */
export async function closePapers(ids: Id[]) {
  for (const t of tabs.value.filter((t) => ids.includes(t.paper))) await closeTab(t);
}

async function closeAllTabs() {
  const all = tabs.value;
  batch(() => {
    tabs.value = [];
    active.value = null;
  });
  await Promise.all(all.map((t) => t.close()));
}

export function toggleSpread() {
  spread.value = !spread.value;
  save({ spread: spread.value });
}

/** PDFをゴミ箱に移す。開いていれば、表示もやめる。 */
export async function trashFile(paper: Id, file: Id) {
  const reader = tabs.value.find((t) => t.paper === paper);
  if (reader) {
    if (reader.files.value.length > 1) await reader.forgetFile(file);
    else await closeTab(reader);
  }
  await change("delete_file", { id: paper, file });
}

/** 補足のPDFと、今の本文を入れ替える。 */
export async function makeMain(id: Id, file: Id) {
  const reader = tabs.value.find((t) => t.paper === id);
  await reader?.settle();
  await change("make_main", { id, file });
  if (!reader) return;
  await attempt(async () => reader.setFiles(activeFiles((await run("paper", { id })).paper)));
  await reader.checkFile();
}

/** 論文に付けるファイルを選ぶ。 */
export const chooseAttachments = (paper: Id) => pickFiles("", (files) => addFiles(paper, files));

async function addFiles(id: Id, files: File[]) {
  if (files.length === 0) return;
  say(tr("import.running", { n: files.length }));
  const problems: string[] = [];
  for (const f of files) {
    try {
      const added = await api.addFile(id, f.name, await f.arrayBuffer());
      if (!added) problems.push(tr("paper.same_file"));
    } catch (e) {
      problems.push(`${f.name}: ${reason(e)}`);
    }
  }
  if (problems.length) fail(problems.join(" / "));
  else status.value = null;
  const reader = tabs.value.find((t) => t.paper === id);
  if (reader) {
    await attempt(async () => reader.addFiles(activeFiles((await run("paper", { id })).paper)));
  }
  await reload();
}

export const downloadAttachment = (paper: Id, file: Attachment) =>
  attempt(async () => {
    const name = file.path.split("/").pop()!;
    const data = new Blob([await api.attachment(paper, file.id)]);
    if (inArtifact) await saveFromArtifact(name, data);
    else download(name, data);
  });

/** PDFを待っている注釈を、今のPDFに付ける。 */
export async function attachWaiting(id: Id) {
  await attempt(async () => {
    const left = await run("attach_waiting", { id });
    if (left > 0) fail(tr("note.place_left", { n: left }));
  });
  await tabs.value.find((t) => t.paper === id)?.checkFile();
  await reload();
}

// ---- コピー ----

/** `html` があれば、Wordなどに貼り付けたときに斜体や太字が残る。 */
export async function copy(plain: string, html?: string) {
  await attempt(async () => {
    if (!html) return navigator.clipboard.writeText(plain);
    const blob = (text: string, type: string) => new Blob([text], { type });
    await navigator.clipboard.write([
      new ClipboardItem({
        "text/plain": blob(plain, "text/plain"),
        "text/html": blob(html, "text/html"),
      }),
    ]);
  });
}

function download(name: string, data: Blob) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(data);
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
}

/** 文字をファイルに保存する。やめたら `null`、保存したら名前。 */
export async function saveText(name: string, text: string): Promise<string | null> {
  if (inArtifact) return saveFromArtifact(name, text);
  if (!("showSaveFilePicker" in window)) {
    download(name, new Blob([text]));
    return name;
  }
  let handle: FileSystemFileHandle;
  try {
    handle = await showSaveFilePicker({ id: "export", suggestedName: name });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") return null;
    throw e;
  }
  const out = await handle.createWritable();
  await out.write(text);
  await out.close();
  return handle.name;
}

export const citationStyle = signal(stored.citationStyle ?? "american-chemical-society");

export function chooseStyle(id: string) {
  citationStyle.value = id;
  save({ citationStyle: id });
}

/** 参考文献を、選んである書式ですぐにコピーする。 */
export async function copyReferences() {
  const ids = chosen.value;
  if (ids.length === 0) return;
  await attempt(async () => {
    const c = await run("cite", { ids, style: citationStyle.value });
    await copy(c.references.plain, c.references.html);
    say(tr("cite.copied"));
  });
}

export async function openSettings() {
  await attempt(async () => {
    modal.value = { type: "settings", form: await run("settings", {}) };
  });
}
