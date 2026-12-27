// 開いているPDF1つの状態と操作。画面は `view.tsx` が描く。

import { batch, computed, effect, signal, untracked } from "@preact/signals";
import {
  api,
  run,
  type Annotation,
  type Box,
  type Id,
  type NoteKind,
  type OpenedPdf,
  type OutlineItem,
  type PageSize,
  type Paper,
  type Paragraph,
  type PaperFile,
  type Cited,
  type Reference,
  type Selected,
  type TranslationText,
} from "../api";
import { save, stored } from "../config";
import { COLORS, HIGHLIGHTS } from "../icons";
import { tr } from "../i18n";
import { copy, detail, fail, failReading, modal, reason, side, spread } from "../state";
import { isEnglish, translator as ready } from "../translate";
import {
  boxesOf,
  columnsOf,
  fittingZoom,
  GAP,
  inside,
  layOut,
  pointToPdf,
  rectToPdf,
  rectToView,
} from "./geometry";

/** 続けて付けることが多いので、最後の変更からこの時間がたってからPDFに書き込む。 */
const WRITE_DELAY = 1500;
/** すでにPDFにある注釈の色を変えたり消したりしたときは、古い見た目が残らないように早く書き込む。 */
const REWRITE_DELAY = 200;
/** 読む手が止まってから、位置を保存するまでの時間。 */
const SAVE_DELAY = 1200;
/** 見えている範囲から離れても、画像を残しておくページの数。 */
const KEEP_PAGES = 4;
const MAX_HISTORY = 30;

/** 手で動かす、文字を選ぶ、図や表を囲む、ピンを置く。 */
export type Tool = "hand" | "text" | "area" | "pin";

/** ページ上の位置（表示用の座標、pt）。 */
export interface Spot {
  page: number;
  x: number;
  y: number;
}

interface Position {
  page: number;
  y: number;
}

export interface PageImage {
  bitmap: ImageBitmap;
  revision: number;
  /** 描いたときに、PDFに書き込んであった注釈の色。 */
  drawn: Record<string, string>;
}

type Drag =
  | { type: "pan"; x: number; y: number; left: number; top: number }
  | { type: "text"; page: number; anchor: Promise<number | null> }
  | { type: "area"; from: Spot; to: Spot };

export interface Translated extends TranslationText {
  /** これより大きい文字は見出しとみなす（pt）。 */
  heading: number;
}

export const searchHistory = signal<string[]>(stored.searchHistory ?? []);
export const searchOptions = signal({ caseSensitive: false, regex: false });

const now = () => new Date().toISOString();
/** 更新日時を進める。時計が遅れていても、必ず前の値より新しくする。 */
const touch = (before: string) =>
  new Date(Math.max(Date.now(), Date.parse(before) + 1)).toISOString();

/** 時刻の順に並ぶUUID（v7）。 */
function newId(): string {
  const b = crypto.getRandomValues(new Uint8Array(16));
  const t = Date.now();
  for (let i = 0; i < 6; i++) b[i] = Math.floor(t / 2 ** (40 - i * 8)) & 0xff;
  b[6] = (b[6] & 0x0f) | 0x70;
  b[8] = (b[8] & 0x3f) | 0x80;
  const hex = [...b].map((v) => v.toString(16).padStart(2, "0")).join("");
  return hex.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
}

export const sameColor = (a: string, b?: string) => a.toLowerCase() === b?.toLowerCase();

const clamp = (v: number, min: number, max: number) => Math.min(Math.max(v, min), max);

export class Reader {
  readonly paper: Id;
  readonly title = signal("");
  readonly files = signal<PaperFile[]>([]);
  readonly file = signal(0);

  readonly pdf = signal<OpenedPdf | null>(null);
  readonly error = signal<string | null>(null);
  readonly outline = signal<OutlineItem[]>([]);
  readonly showOutline = signal(false);
  readonly contents = signal<"outline" | "references">("outline");
  /** 引用文献。`null` は、まだ読み取っていない。 */
  readonly references = signal<Reference[] | null>(null);
  /** 目次と引用文献の一覧の、スクロールした位置。 */
  readonly contentsTop = { outline: 0, references: 0 };
  /** 引用文献について調べた結果。 */
  readonly cited = new Map<Reference, Cited>();
  /** 移動した先で点滅させる範囲。 */
  readonly flash = signal<{ page: number; boxes: Box[]; id: number } | null>(null);
  readonly notes = signal<Annotation[]>([]);
  readonly translation = signal<Translated | null>(null);
  readonly showTranslation = signal(false);
  /** 翻訳の進み具合（%）。 */
  readonly translating = signal<number | null>(null);
  private job: object | null = null;
  /** 全体の表示と逆にしている段落。 */
  readonly flipped = signal<ReadonlySet<number>>(new Set());

  /** 今の倍率。見開きと1ページずつで、別に覚えておく。 */
  readonly zoom = signal(1);
  private singleZoom = 1;
  readonly images = signal<ReadonlyMap<number, PageImage>>(new Map());
  /** 見えているページと、その少し先のページ。 */
  readonly near = signal<{ first: number; last: number }>({ first: 0, last: -1 });
  readonly page = signal(1);

  readonly tool = signal<Tool>("text");
  /** 注釈を置き終わったら戻るツール。 */
  private base: "hand" | "text" = "text";
  readonly selection = signal<{ page: number; selected: Selected } | null>(null);
  readonly area = signal<{ from: Spot; to: Spot } | null>(null);
  /** 操作のメニューを出している注釈。 */
  readonly noteMenu = signal<string | null>(null);
  /** メモを書いている注釈。 */
  readonly editing = signal<string | null>(null);
  readonly cursor = signal("");
  /** マウスを乗せている段落とその部分。 */
  readonly hover = signal<{ paragraph: number; part: number } | null>(null);

  readonly query = signal("");
  readonly hits = signal<{ page: number; boxes: Box[] }[]>([]);
  readonly hit = signal(0);
  readonly searching = signal(false);
  readonly searchError = signal<string | null>(null);

  readonly layout = computed(() => {
    const pages = this.pdf.value?.pages ?? [];
    const columns = columnsOf(pages, spread.value);
    return layOut(pages, this.zoom.value, columns);
  });
  /** 今表示しているPDFの、削除されていない注釈。 */
  readonly current = computed(() => {
    const id = this.files.value[this.file.value]?.id;
    return this.notes.value.filter((a) => !a.deleted_at && a.file_id === id);
  });

  /** 押した注釈か、メモを書いている注釈。 */
  readonly picked = computed(() => this.editing.value ?? this.noteMenu.value);

  private awake = false;
  private scroller: HTMLElement | null = null;
  /** 次に表示したときに移動する位置。 */
  private jump: Position | null = null;
  /** 表示する広さが分かったら、幅に合わせる。`spread` は、見開きの倍率だけを合わせる。 */
  private fit: "open" | "spread" | null = "open";
  private lines = new Map<number, Box[]>();
  private generation = 0;
  private revision = 0;
  private checked: string | null = null;
  private drag: Drag | null = null;
  private selecting: Promise<void> = Promise.resolve();
  private undoStack: { id: string; before: Annotation | null }[] = [];
  private color = HIGHLIGHTS[0];
  private dirty = false;
  private writing: Promise<void> | null = null;
  private refused = false;
  private writeTimer = 0;
  private saveTimer = 0;
  private stop: () => void;

  constructor(paper: Paper, files: PaperFile[], file?: Id) {
    this.paper = paper.id;
    this.title.value = paper.biblio.title;
    this.files.value = files;
    const main = files.findIndex((f) => f.role === "main");
    const asked = files.findIndex((f) => f.id === file);
    this.file.value = Math.max(asked, asked < 0 ? main : 0, 0);
    let first = true;
    this.stop = effect(() => {
      const on = spread.value;
      if (!first) untracked(() => this.changeSpread(on));
      first = false;
    });
  }

  // ---- 読み込み ----

  private get fileId(): Id | undefined {
    return this.files.value[this.file.value]?.id;
  }

  /** 初めて見るときに、PDFを読み込む。 */
  wake() {
    if (this.awake) return;
    this.awake = true;
    void this.load();
    void this.loadTranslation();
  }

  private async load() {
    const file = this.fileId;
    if (!file) return;
    const generation = ++this.generation;
    this.clearImages();
    this.closeDoc();
    batch(() => {
      this.error.value = null;
      this.outline.value = [];
      this.references.value = null;
      Object.assign(this.contentsTop, { outline: 0, references: 0 });
      this.flash.value = null;
      this.hits.value = [];
      this.editing.value = null;
      this.clearSelection();
    });
    [this.undoStack, this.dirty, this.refused, this.checked] = [[], false, false, null];
    try {
      const opened = await run("open_pdf", { paper: this.paper, file });
      if (generation !== this.generation) return void run("close_pdf", { doc: opened.doc });
      const p = opened.position;
      batch(() => {
        if (p) {
          this.zoom.value = this.singleZoom = p.zoom;
          this.jump = { page: p.page - 1, y: p.y };
          this.fit = spread.value ? "spread" : null;
        } else {
          this.fit = "open";
          this.jump = { page: 0, y: -GAP };
        }
        this.accept(opened);
      });
      if (this.query.value) void this.runSearch();
      const outline = await api.outline(opened.handle).catch(() => []);
      if (generation !== this.generation) return;
      this.outline.value = outline;
      this.fillContents();
    } catch (e) {
      if (generation === this.generation) this.error.value = reason(e);
    }
  }

  /** 開いたPDFに切り替える。描いてある画像は、新しいものができるまで残しておく。 */
  private accept(opened: OpenedPdf) {
    this.closeDoc();
    this.revision++;
    this.lines.clear();
    batch(() => {
      this.pdf.value = opened;
      this.mergeNotes(opened.notes);
    });
    this.fitIfNeeded();
    if (opened.pending) this.scheduleWrite(REWRITE_DELAY);
    this.updateNear();
  }

  private closeDoc() {
    const old = this.pdf.value;
    if (old) void run("close_pdf", { doc: old.doc }).catch(() => {});
  }

  private clearImages() {
    for (const i of this.images.value.values()) i.bitmap.close();
    this.images.value = new Map();
  }

  /** 他のアプリや端末がPDFを変えていたら、読み直す。 */
  async checkFile() {
    const pdf = this.pdf.value;
    if (!pdf || this.busy) return;
    const { doc, digest } = pdf;
    const r = await run("check_pdf", { doc, digest, revision: this.checked }).catch(() => null);
    if (!r) return;
    // 待つ間に注釈を付け始めたら、次の機会にする
    if (this.pdf.value !== pdf || this.busy) {
      if (r.opened) void run("close_pdf", { doc: r.opened.doc });
      return;
    }
    this.checked = r.revision;
    if (r.opened) {
      this.jump = this.position();
      this.accept(r.opened);
      this.restore();
    }
  }

  /** 注釈を操作しているか、まだPDFに書き込んでいない。PDFを差し替えてはいけない。 */
  private get busy() {
    const waiting = (this.dirty && !this.refused) || this.writing;
    return Boolean(waiting || this.drag || this.editing.value);
  }

  async close() {
    this.stop();
    this.job = null;
    this.finishEdit();
    this.savePosition();
    await this.flush();
    this.generation++;
    this.closeDoc();
    this.clearImages();
  }

  async selectFile(i: number) {
    if (i === this.file.value) return;
    if (!this.awake) {
      this.file.value = i;
      return;
    }
    this.finishEdit();
    this.savePosition();
    void this.flush();
    this.file.value = i;
    await this.load();
  }

  showFile(id: Id) {
    const i = this.files.value.findIndex((f) => f.id === id);
    if (i >= 0) void this.selectFile(i);
  }

  /** 開いた後に追加されたPDFを、選べるようにする。 */
  addFiles(files: PaperFile[]) {
    const known = new Set(this.files.value.map((f) => f.id));
    this.files.value = [...this.files.value, ...files.filter((f) => !known.has(f.id))];
  }

  /** 書きかけの注釈を、PDFに書き込む。 */
  async settle() {
    this.finishEdit();
    await this.flush();
  }

  /** PDFの役割が変わったとき。見ているPDFは変えない。 */
  setFiles(files: PaperFile[]) {
    const shown = this.fileId;
    batch(() => {
      this.files.value = files;
      this.file.value = Math.max(files.findIndex((f) => f.id === shown), 0);
    });
  }

  /** 削除するPDFの表示をやめる。書きかけの注釈は、書き込んでから。 */
  async forgetFile(id: Id) {
    const shown = this.fileId;
    if (shown === id) {
      this.finishEdit();
      await this.flush();
    }
    const files = this.files.value.filter((f) => f.id !== id);
    this.files.value = files;
    if (shown === id) {
      this.file.value = 0;
      await this.load();
    } else {
      this.file.value = files.findIndex((f) => f.id === shown);
    }
  }

  // ---- 配置とスクロール ----

  attach(el: HTMLElement | null) {
    if (!el && this.scroller) this.jump = this.position();
    this.scroller = el;
    if (!el) return;
    this.fitIfNeeded();
    this.restore();
  }

  /** 覚えておいた位置に戻す。大きさが変わって描き直した後に呼ぶ。 */
  restore() {
    if (!this.scroller || !this.pdf.value || !this.jump) return;
    const p = this.jump;
    this.jump = null;
    const page = this.layout.value.pages[p.page];
    if (page) this.scroller.scrollTop = page.top + p.y * this.layout.value.scale;
    this.scrolled();
  }

  position(): Position {
    if (this.jump || !this.scroller) return this.jump ?? { page: 0, y: 0 };
    const { pages, scale, columns } = this.layout.value;
    const top = this.scroller.scrollTop;
    let page = pages.findIndex((p) => top < p.top + p.height + GAP);
    if (page < 0) page = Math.max(pages.length - 1, 0);
    page -= page % columns;
    return { page, y: (top - (pages[page]?.top ?? 0)) / scale };
  }

  private fitting(columns: number) {
    const width = this.scroller?.clientWidth ?? 0;
    return fittingZoom(this.pdf.value?.pages ?? [], width, columns);
  }

  private fitIfNeeded() {
    if (!this.fit || !this.pdf.value || !this.scroller?.clientWidth) return;
    const width = (columns: number) => clamp(this.fitting(columns), 0.25, 1.6);
    if (this.fit === "open") this.singleZoom = width(1);
    this.fit = null;
    const { columns } = this.layout.value;
    this.zoom.value = columns > 1 ? width(columns) : this.singleZoom;
  }

  setZoom(zoom: number) {
    this.jump = this.position();
    this.zoom.value = clamp(zoom, 0.25, 5);
  }

  fitWidth() {
    this.setZoom(this.fitting(this.layout.value.columns));
  }

  private changeSpread(on: boolean) {
    if (!this.pdf.value || this.fit === "open") return;
    this.jump = this.position();
    if (on) {
      this.singleZoom = this.zoom.value;
      this.fit = "spread";
      this.fitIfNeeded();
    } else {
      this.fit = null;
      this.zoom.value = this.singleZoom;
    }
  }

  // ---- 目次と引用文献 ----

  toggleOutline() {
    this.showOutline.value = !this.showOutline.value;
    this.fillContents();
  }

  showContents(contents: "outline" | "references") {
    this.contents.value = contents;
    this.fillContents();
  }

  private reading = 0;

  /** 目次のないPDFでは、引用文献を出す。読み取りには時間がかかるので、見るときに行う。 */
  private fillContents() {
    const doc = this.pdf.value?.doc;
    if (!this.showOutline.value || doc === undefined) return;
    if (this.outline.value.length === 0) this.contents.value = "references";
    if (this.contents.value !== "references" || this.references.value || this.reading === doc) return;
    this.reading = doc;
    const generation = this.generation;
    run("references", { doc })
      // 注釈を書き込んで、開き直したとき
      .catch(() => run("references", { doc: this.pdf.value?.doc ?? doc }))
      .catch(() => [])
      .then((found) => {
        if (generation === this.generation) this.references.value = found;
      });
  }

  async goToHeading({ title, page, y }: OutlineItem) {
    const doc = this.pdf.value?.doc;
    if (page === null || doc === undefined) return;
    const generation = this.generation;
    const boxes = await run("heading", { doc, title, page, y }).catch(() => []);
    if (generation === this.generation) this.flashAt(page, boxes, y ?? 0);
  }

  /** `boxes` が見えるところへ移動して、点滅させる。なければ `y` の高さへ移動する。 */
  flashAt(page: number, boxes: Box[], y = 0) {
    const p = this.layout.value.pages[page];
    if (!p || !this.scroller) return;
    const top = boxes.length ? Math.min(...boxes.map((b) => b[1])) : y;
    // 前の行も少し見せる
    const above = Math.min(this.scroller.clientHeight * 0.15, 100);
    this.scroller.scrollTo({ top: p.top + top * this.layout.value.scale - above });
    this.flash.value = { page, boxes, id: (this.flash.value?.id ?? 0) + 1 };
  }

  /** 注釈のある場所へ移動する。 */
  showPlace(id: string) {
    const a = this.note(id);
    const size = a && this.pdf.value?.pages[a.page - 1];
    if (size) this.flashAt(a.page - 1, boxesOf(size, a.kind));
  }

  /** ページの見えている範囲と、ページを並べた範囲の左上（どちらも画面上の位置）。 */
  viewport() {
    const el = this.scroller;
    if (!el) return null;
    const { left, top } = el.getBoundingClientRect();
    const margin = Math.max((el.clientWidth - this.layout.value.width) / 2, 0);
    return {
      top,
      right: left + el.clientWidth,
      bottom: top + el.clientHeight,
      x: left + margin - el.scrollLeft,
      y: top - el.scrollTop,
    };
  }

  scrolled() {
    this.updateNear();
    this.page.value = this.position().page + 1;
    clearTimeout(this.saveTimer);
    this.saveTimer = window.setTimeout(() => this.savePosition(), SAVE_DELAY);
  }

  private savePosition() {
    if (!this.saveTimer) return;
    clearTimeout(this.saveTimer);
    this.saveTimer = 0;
    const file = this.fileId;
    if (!file || !this.pdf.value) return;
    const { page, y } = this.position();
    // 見開きの倍率は、1ページずつ表示するときには小さすぎる
    const zoom = this.layout.value.columns > 1 ? this.singleZoom : this.zoom.value;
    void run("save_position", { paper: this.paper, file, page: page + 1, y, zoom }).catch(() => {});
  }

  // ---- 画像 ----

  updateNear() {
    if (!this.scroller) return;
    const height = Math.max(this.scroller.clientHeight, 600);
    const top = this.scroller.scrollTop;
    const { pages } = this.layout.value;
    const visible = (p: (typeof pages)[number]) =>
      p.top + p.height > top - height * 0.5 && p.top < top + height * 1.5;
    const first = pages.findIndex(visible);
    const last = pages.findLastIndex(visible);
    if (first !== this.near.value.first || last !== this.near.value.last) {
      this.near.value = { first, last };
    }
    void this.renderPages();
  }

  private rendering = false;

  /** 見えているページから順に、1つずつ描く。途中で動いたら、見えなくなったページは飛ばす。 */
  private async renderPages() {
    if (this.rendering) return;
    this.rendering = true;
    try {
      for (let next = this.nextPage(); next; next = this.nextPage()) {
        const { page, width } = next;
        const [generation, revision, pdf] = [this.generation, this.revision, this.pdf.value!];
        const bitmap = await api.render(pdf.handle, page, width).catch(() => null);
        if (generation !== this.generation) {
          bitmap?.close();
          continue;
        }
        if (!bitmap) {
          // 描く間にPDFが差し替わったときは、新しいPDFで描き直す
          if (revision !== this.revision) continue;
          break;
        }
        const images = new Map(this.images.value);
        images.get(page)?.bitmap.close();
        images.set(page, { bitmap, revision, drawn: pdf.drawn });
        const { first, last } = this.near.value;
        for (const [i, old] of images) {
          if (i + KEEP_PAGES >= first && i <= last + KEEP_PAGES) continue;
          old.bitmap.close();
          images.delete(i);
        }
        this.images.value = images;
      }
    } finally {
      this.rendering = false;
    }
  }

  private nextPage(): { page: number; width: number } | undefined {
    if (!this.pdf.value || !this.scroller) return undefined;
    const { pages } = this.layout.value;
    const start = this.position().page;
    const { first, last } = this.near.value;
    const near = Array.from({ length: Math.max(last - first + 1, 0) }, (_, i) => first + i);
    // 今読んでいるページから下、次に上
    const order = [...near.filter((p) => p >= start), ...near.filter((p) => p < start)];
    for (const page of order) {
      if (!pages[page]) continue;
      const width = clamp(Math.round(pages[page].width * devicePixelRatio), 1, 6000);
      const image = this.images.value.get(page);
      if (image?.revision !== this.revision || image.bitmap.width !== width) return { page, width };
    }
    return undefined;
  }

  // ---- 検索 ----

  setQuery(query: string) {
    if (this.query.value === query) return;
    this.query.value = query;
    void this.runSearch();
  }

  private searchRun = 0;

  async runSearch() {
    const number = ++this.searchRun;
    batch(() => {
      this.hits.value = [];
      this.hit.value = 0;
      this.searchError.value = null;
      this.searching.value = false;
    });
    const pdf = this.pdf.value;
    const query = this.query.value;
    if (!query.trim() || !pdf) return;
    this.searching.value = true;
    const { caseSensitive: case_sensitive, regex } = searchOptions.value;
    const origin = this.position().page;
    let jumped = false;
    try {
      for (let page = 0; page < pdf.pages.length; page++) {
        const doc = this.pdf.value?.doc ?? pdf.doc;
        const found = await run("search", { doc, page, query, case_sensitive, regex });
        if (number !== this.searchRun) return;
        if (!found.length) continue;
        const first = this.hits.value.length;
        this.hits.value = [...this.hits.value, ...found.map((boxes) => ({ page, boxes }))];
        // 今読んでいるページ以降で、最初に見つかった箇所へ移動する
        if (!jumped && page >= origin) {
          jumped = true;
          this.hit.value = first;
          this.showHit();
        }
      }
      if (!jumped) this.showHit();
    } catch (e) {
      if (number === this.searchRun) this.searchError.value = reason(e);
    } finally {
      if (number === this.searchRun) this.searching.value = false;
    }
  }

  stepSearch(forward: boolean) {
    const n = this.hits.value.length;
    if (!n) return;
    this.hit.value = (this.hit.value + (forward ? 1 : n - 1)) % n;
    this.showHit();
    const query = this.query.value.trim();
    searchHistory.value = [query, ...searchHistory.value.filter((q) => q !== query)].slice(
      0,
      MAX_HISTORY,
    );
    save({ searchHistory: searchHistory.value });
  }

  private showHit() {
    const hit = this.hits.value[this.hit.value];
    const view = this.scroller;
    if (!hit || !view) return;
    const { pages, scale, width } = this.layout.value;
    const [x, y, w, h] = hit.boxes[0].map((v) => v * scale);
    const margin = Math.max((view.clientWidth - width) / 2, 0);
    const top = pages[hit.page].top + y;
    const left = margin + pages[hit.page].left + x;
    // すでに見えていれば動かさない
    const { scrollTop, scrollLeft, clientHeight } = view;
    const shown = view.clientWidth;
    if (top < scrollTop + 20 || top + h > scrollTop + clientHeight - 20) {
      view.scrollTop = top - clientHeight / 3;
    }
    if (left < scrollLeft + 10 || left + w > scrollLeft + shown - 20) {
      view.scrollLeft = left - shown / 2;
    }
  }

  // ---- 訳文 ----

  private async loadTranslation() {
    const t = await run("translation", { paper: this.paper }).catch(() => null);
    if (t) this.putTranslation(t);
  }

  private putTranslation(t: TranslationText) {
    // 文字数で数えた真ん中の大きさを、本文とみなす
    const sizes = t.paragraphs.map((p) => [p.size, p.source.length]).sort((a, b) => a[0] - b[0]);
    const half = sizes.reduce((sum, [, n]) => sum + n, 0) / 2;
    let seen = 0;
    const body = sizes.find(([, n]) => (seen += n) >= half)?.[0] ?? 10;
    this.translation.value = { ...t, heading: body * 1.15 };
  }

  /** 翻訳できるPDF（本文）を表示しているか。 */
  get translatable() {
    return this.pdf.value !== null && this.files.value[this.file.value]?.role === "main";
  }

  /** 本文を、見ているページから訳す。押したときの処理の中で呼ぶ。 */
  async translate() {
    const [pdf, file] = [this.pdf.value, this.fileId];
    if (!pdf || !file || this.job) return;
    const job = (this.job = {});
    const going = () => this.job === job;
    this.translating.value = 0;
    try {
      const translator = await ready();
      const list = await run("paragraphs", { doc: pdf.doc });
      // 開いた後に、ほかの端末から届いた訳文
      await this.loadTranslation();
      if (!going()) return;
      this.showTranslation.value = true;
      if (this.shownTranslation.value) return;
      const left = new Set([...list.keys()].filter((i) => isEnglish(list[i].source)));
      if (left.size === 0) throw new Error(tr("translate.no_text"));
      const empty = (p: Paragraph) => ({ ...p, parts: p.parts.map((x) => ({ ...x, text: "" })) });
      this.putTranslation({ file, paragraphs: list.map(empty) });
      const all = [...left].reduce((sum, i) => sum + list[i].source.length, 0);
      let done = 0;
      while (left.size > 0) {
        const ahead = (i: number) => list[i].parts.some((p) => p.page >= this.page.value);
        const waiting = [...left];
        const i = waiting.find(ahead) ?? waiting[0];
        left.delete(i);
        const paragraph = list[i];
        // 訳せなかった段落は、原文のままにする
        paragraph.text = (await translator.translate(paragraph.source).catch(() => "")).trim();
        const split = await run("split_paragraph", { paragraph });
        if (!going()) return;
        done += paragraph.source.length;
        const t = this.translation.value!;
        this.translation.value = { ...t, paragraphs: t.paragraphs.with(i, split) };
        this.translating.value = Math.floor((done * 100) / all);
      }
      if (list.every((p) => !p.text)) throw new Error(tr("translate.failed"));
      await run("save_translation", { paper: this.paper, file, paragraphs: list });
      // 訳している間に、デスクトップ版の訳文が届いていれば、そちらを出す
      await this.loadTranslation();
    } catch (e) {
      if (!going()) return;
      this.dropTranslation();
      fail(e);
    } finally {
      if (going()) this.job = this.translating.value = null;
    }
  }

  /** 翻訳をやめる。途中の訳文は残さない。 */
  stopTranslating() {
    this.job = this.translating.value = null;
    this.dropTranslation();
  }

  private dropTranslation() {
    batch(() => {
      this.translation.value = null;
      this.showTranslation.value = false;
    });
    void this.loadTranslation();
  }

  /** 表示しているPDFの訳文。 */
  readonly shownTranslation = computed(() => {
    const t = this.translation.value;
    return t && t.file === this.files.value[this.file.value]?.id ? t : null;
  });

  /** 段落に訳文を表示しているか。 */
  translates(i: number): boolean {
    const on = this.showTranslation.value !== this.flipped.value.has(i);
    return on && Boolean(this.shownTranslation.value?.paragraphs[i]?.text);
  }

  toggleTranslation() {
    batch(() => {
      this.showTranslation.value = !this.showTranslation.value;
      this.flipped.value = new Set();
      this.clearSelection();
    });
  }

  flip(i: number) {
    const next = new Set(this.flipped.value);
    if (!next.delete(i)) next.add(i);
    batch(() => {
      this.flipped.value = next;
      this.clearSelection();
    });
  }

  private paragraphAt({ page, x, y }: Spot) {
    const size = this.pdf.value?.pages[page];
    const list = this.shownTranslation.value?.paragraphs ?? [];
    if (!size) return null;
    for (const [paragraph, p] of list.entries()) {
      if (!p.text) continue;
      const at = (q: (typeof p.parts)[number]) =>
        q.page === page + 1 && inside(rectToView(size, q.rect), x, y);
      const part = p.parts.findIndex(at);
      if (part >= 0) return { paragraph, part };
    }
    return null;
  }

  /** 位置に訳文を重ねているか。下に隠れている文字は選べないようにする。 */
  private covered(spot: Spot) {
    const at = this.paragraphAt(spot);
    return at !== null && this.translates(at.paragraph);
  }

  // ---- 注釈の保存 ----

  /** 他の端末での変更などを取り込む。手元の新しい変更は残す。 */
  mergeNotes(notes: Annotation[]) {
    const merged = new Map(notes.map((a) => [a.id, a]));
    for (const a of this.notes.value) {
      const other = merged.get(a.id);
      if (!other || Date.parse(other.updated_at) < Date.parse(a.updated_at)) merged.set(a.id, a);
    }
    this.notes.value = [...merged.values()];
  }

  note(id: string) {
    return this.notes.value.find((a) => a.id === id);
  }

  private put(a: Annotation) {
    this.undoStack.push({ id: a.id, before: this.note(a.id) ?? null });
    this.store(a);
  }

  private store(a: Annotation) {
    this.notes.value = [...this.notes.value.filter((x) => x.id !== a.id), a];
    this.dirty = true;
    this.scheduleWrite(this.pdf.value?.drawn[a.id] ? REWRITE_DELAY : WRITE_DELAY);
    run("put_note", { paper: this.paper, note: a }).then((notes) => {
      const d = detail.value;
      if (d?.paper.id === this.paper) detail.value = { ...d, notes };
    }, fail);
  }

  change(id: string, f: (a: Annotation) => Partial<Annotation>) {
    const before = this.note(id);
    if (!before) return;
    const change = f(before);
    const keys = Object.keys(change) as (keyof Annotation)[];
    if (keys.every((k) => before[k] === change[k])) return;
    this.put({ ...before, ...change, updated_at: touch(before.updated_at) });
  }

  /** 注釈の削除を確認する。まだ何も書いていないピンは、確認せずに消す。 */
  askDelete(id: string, written = this.note(id)?.note ?? "") {
    const a = this.note(id);
    if (!a) return;
    this.noteMenu.value = null;
    if (a.kind.type === "pin" && !a.note && !written.trim()) this.delete(id);
    else modal.value = { type: "delete_note", reader: this, id };
  }

  delete(id: string) {
    batch(() => {
      this.noteMenu.value = null;
      if (this.editing.value === id) this.editing.value = null;
      this.change(id, () => ({ deleted_at: now() }));
    });
  }

  undo() {
    const last = this.undoStack.pop();
    const current = last && this.note(last.id);
    if (!current) return;
    const a = last.before ?? { ...current, deleted_at: now() };
    batch(() => {
      this.noteMenu.value = null;
      this.editing.value = null;
      this.store({ ...a, updated_at: touch(current.updated_at) });
    });
  }

  private scheduleWrite(delay: number) {
    if (this.refused) return;
    clearTimeout(this.writeTimer);
    this.writeTimer = window.setTimeout(() => void this.write(true), delay);
  }

  /** 書き込み待ちの注釈をPDFに書き込む。`reopen` なら、表示も新しいPDFに切り替える。 */
  private async write(reopen: boolean) {
    clearTimeout(this.writeTimer);
    if (this.writing) {
      // 終わってから、もう一度書き込む
      if (reopen) return this.scheduleWrite(WRITE_DELAY);
      await this.writing;
    }
    const file = this.fileId;
    if (!file) return;
    this.dirty = false;
    const generation = this.generation;
    const work = async () => {
      try {
        const r = await run("write_notes", { paper: this.paper, file, reopen });
        if (!r) return;
        if ("refused" in r) {
          this.refused = true;
          return failReading(this, "note.refused", r.refused);
        }
        if (generation !== this.generation) return void run("close_pdf", { doc: r.doc });
        this.accept(r);
      } catch (e) {
        // 書き込めなくても、JSONには残っている。次に開いたときに書き込む
        this.dirty = true;
        if (reopen) failReading(this, "note.write_failed", reason(e));
      }
    };
    this.writing = work();
    await this.writing;
    this.writing = null;
  }

  /** 書き込み待ちがあれば、すぐに書き込む。 */
  private async flush() {
    clearTimeout(this.writeTimer);
    if (this.dirty && !this.refused) await this.write(false);
    else await this.writing;
  }

  /** ページを閉じようとしたときに、まだ保存していないものがあるか。 */
  get unsaved() {
    return (this.dirty && !this.refused) || this.writing !== null || this.editing.value !== null;
  }

  // ---- 注釈の追加 ----

  private create(page: number, kind: NoteKind, color: string, edit: boolean) {
    const file = this.fileId;
    if (!file) return;
    const at = now();
    const id = newId();
    batch(() => {
      this.selection.value = null;
      this.put({
        id,
        file_id: file,
        page: page + 1,
        kind,
        color,
        note: "",
        storage: "pdf",
        created_at: at,
        updated_at: at,
      });
      if (edit) this.edit(id);
    });
  }

  /** 選んだ文字にハイライトを付ける。 */
  highlight(color: string | null, edit: boolean) {
    const s = this.selection.value;
    const size: PageSize | undefined = s ? this.pdf.value?.pages[s.page] : undefined;
    if (!s || !size) return;
    this.color = color ?? this.color;
    const quads = s.selected.rects.map((r) => rectToPdf(size, r));
    const kind: NoteKind = { type: "highlight", quads, text: s.selected.text };
    this.create(s.page, kind, this.color, edit);
  }

  edit(id: string) {
    batch(() => {
      this.finishEdit();
      this.noteMenu.value = null;
      this.selection.value = null;
      side.value = "notes";
      this.editing.value = id;
    });
  }

  /** 書いている途中のメモ。入力欄を閉じるときに保存する。 */
  draft = "";

  finishEdit() {
    const id = this.editing.value;
    if (!id) return;
    const text = this.draft.trim();
    batch(() => {
      this.editing.value = null;
      // 何も書かれていないピンは、置く意味がない
      if (this.note(id)?.kind.type === "pin" && !text) this.delete(id);
      else this.change(id, (a) => ({ note: text || (a.note ? "" : a.note) }));
    });
  }

  // ---- マウス ----

  setTool(tool: Tool) {
    if (tool === "hand" || tool === "text") this.base = tool;
    // もう一度押したら、やめる
    this.tool.value = this.tool.value === tool ? this.base : tool;
    this.clearSelection();
  }

  clearSelection() {
    this.drag = null;
    batch(() => {
      this.selection.value = null;
      this.noteMenu.value = null;
      this.area.value = null;
    });
  }

  copySelection(): boolean {
    const text = this.selection.value?.selected.text;
    if (text) void copy(text);
    return Boolean(text);
  }

  /** 画面上の位置を、`page` 上の位置にする。ページの外でもよい。 */
  private onPage(page: number, e: MouseEvent): Spot {
    const el = this.scroller!;
    const bounds = el.getBoundingClientRect();
    const { pages, scale, width } = this.layout.value;
    const margin = Math.max((el.clientWidth - width) / 2, 0);
    const x = e.clientX - bounds.left + el.scrollLeft - margin - pages[page].left;
    const y = e.clientY - bounds.top + el.scrollTop - pages[page].top;
    return { page, x: x / scale, y: y / scale };
  }

  private locate(e: MouseEvent): Spot | null {
    const pdf = this.pdf.value;
    if (!pdf || !this.scroller) return null;
    const { first, last } = this.near.value;
    for (let page = Math.max(first, 0); page <= last; page++) {
      const s = this.onPage(page, e);
      const [w, h] = pdf.pages[page];
      if (inside([0, 0, w, h], s.x, s.y)) return s;
    }
    return null;
  }

  /** 位置にある注釈。重なっていれば、後から付けたもの。 */
  private noteAt({ page, x, y }: Spot): Annotation | undefined {
    const size = this.pdf.value?.pages[page];
    if (!size) return undefined;
    return this.current.value
      .filter((a) => a.page === page + 1)
      .filter((a) => boxesOf(size, a.kind).some((b) => inside(b, x, y)))
      .sort((a, b) => a.created_at.localeCompare(b.created_at))
      .at(-1);
  }

  async mouseDown(e: MouseEvent) {
    this.clearSelection();
    const el = this.scroller;
    const pdf = this.pdf.value;
    if (!el || !pdf) return;
    const tool = this.tool.value;
    if (tool === "hand") {
      this.drag = { type: "pan", x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop };
      this.cursor.value = "grabbing";
      return;
    }
    const spot = this.locate(e);
    if (!spot || tool === "pin") return;
    if (tool === "area") {
      this.drag = { type: "area", from: spot, to: spot };
      return;
    }
    if (this.covered(spot)) return;
    if (e.detail === 2) {
      const selected = await run("word", { doc: pdf.doc, ...spot }).catch(() => null);
      if (selected?.rects.length) this.selection.value = { page: spot.page, selected };
      return;
    }
    const anchor = run("caret", { doc: pdf.doc, ...spot }).catch(() => null);
    this.drag = { type: "text", page: spot.page, anchor };
  }

  private latest: Spot | null = null;

  /** 文字の選択を、今のマウスの位置まで広げる。待っている間の位置は飛ばす。 */
  private extend(spot: Spot, drag: Drag & { type: "text" }) {
    const waiting = this.latest !== null;
    this.latest = spot;
    if (waiting) return;
    this.selecting = this.selecting.then(async () => {
      const [anchor, at, doc] = [await drag.anchor, this.latest, this.pdf.value?.doc];
      this.latest = null;
      if (anchor === null || !at || doc === undefined) return;
      const { page, x, y } = at;
      const selected = await run("select", { doc, page, anchor, x, y }).catch(() => null);
      this.selection.value = selected?.rects.length ? { page, selected } : null;
    });
  }

  mouseMove(e: MouseEvent) {
    // ウィンドウの外でボタンを離したとき
    if (this.drag && !(e.buttons & 1)) this.clearSelection();
    const drag = this.drag;
    if (drag?.type === "pan") {
      this.scroller?.scrollTo(drag.left + drag.x - e.clientX, drag.top + drag.y - e.clientY);
    } else if (drag?.type === "text") {
      // 1つのハイライトは1ページの中だけにする
      this.extend(this.onPage(drag.page, e), drag);
    } else if (drag?.type === "area") {
      const to = this.onPage(drag.from.page, e);
      const [w, h] = this.pdf.value!.pages[to.page];
      drag.to = { page: to.page, x: clamp(to.x, 0, w), y: clamp(to.y, 0, h) };
      this.area.value = { from: drag.from, to: drag.to };
    } else {
      this.pointAt(e);
    }
  }

  private pointAt(e: MouseEvent) {
    // スクロールで隠れたページの上に、操作の帯などが重なっている
    const outside = !this.scroller?.contains(e.target as Node);
    const spot = outside ? null : this.locate(e);
    const at = spot && this.paragraphAt(spot);
    const h = this.hover.value;
    if (at?.paragraph !== h?.paragraph || at?.part !== h?.part) this.hover.value = at;
    this.cursor.value = this.cursorAt(spot);
  }

  private cursorAt(spot: Spot | null): string {
    const tool = this.tool.value;
    if (!spot) return tool === "hand" ? "grab" : "";
    if (tool === "area" || tool === "pin") return "crosshair";
    if (this.noteAt(spot)) return "pointer";
    if (tool === "hand") return "grab";
    const lines = this.lines.get(spot.page);
    if (!lines) void this.loadLines(spot.page);
    const text = lines?.some((l) => inside(l, spot.x, spot.y));
    return text && !this.covered(spot) ? "text" : "";
  }

  private async loadLines(page: number) {
    const doc = this.pdf.value?.doc;
    if (doc === undefined) return;
    this.lines.set(page, []);
    const lines = await run("lines", { doc, page }).catch(() => []);
    if (this.pdf.value?.doc === doc) this.lines.set(page, lines);
  }

  async mouseUp(e: MouseEvent) {
    const drag = this.drag;
    this.drag = null;
    const spot = this.locate(e);
    this.cursor.value = this.cursorAt(spot);
    if (this.tool.value === "pin") {
      if (!spot) return;
      const [x, y] = pointToPdf(this.pdf.value!.pages[spot.page], spot.x, spot.y);
      this.tool.value = this.base;
      return this.create(spot.page, { type: "pin", x, y }, this.color, true);
    }
    if (drag?.type === "area") {
      const { from, to } = drag;
      this.area.value = null;
      const box: Box = [
        Math.min(from.x, to.x),
        Math.min(from.y, to.y),
        Math.abs(from.x - to.x),
        Math.abs(from.y - to.y),
      ];
      // 小さすぎるものは、押し間違いとみなす
      if (box[2] <= 5 || box[3] <= 5) return;
      const rect = rectToPdf(this.pdf.value!.pages[from.page], box);
      this.tool.value = this.base;
      // 薄い蛍光色は細い線では見えにくいので、枠には濃い色を使う
      return this.create(from.page, { type: "area", rect }, COLORS[2], true);
    }
    const el = this.scroller;
    if (drag?.type === "pan") {
      if (el?.scrollLeft !== drag.left || el.scrollTop !== drag.top) return;
    } else if (drag?.type === "text") {
      await this.selecting;
      if (this.selection.value) return;
    } else {
      return;
    }
    // 動かさずに離したので、クリックとみなす
    const note = spot && this.noteAt(spot);
    batch(() => {
      this.noteMenu.value = note?.id ?? null;
      if (note?.note?.trim()) side.value = "notes";
    });
  }
}
