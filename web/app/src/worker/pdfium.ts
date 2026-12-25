// pdfium（WebAssembly版）でPDFを開き、描き、文字を取り出す。
//
// 座標は、ページの左上を原点とするpt。デスクトップ版の `pdf/src/engine.rs` と同じ値を返す。

import { init, type WrappedPdfiumModule } from "@embedpdf/pdfium";
import wasmUrl from "@embedpdf/pdfium/pdfium.wasm?url";
import type { OutlineItem } from "../api";

/** 座標は整数でしか返ってこないので、大きく描くときの値を求めてから戻す。 */
const SCALE = 20;
const FAR = 1000;
/** 開いたままにしておくページの数（PDFごと）。 */
const KEEP = 4;
const PASSWORD_ERROR = 4;
/** 注釈も描き、色を赤・緑・青の順に並べる。 */
const FLAGS = 0x01 | 0x10;
const BGRA = 4;

type Matrix = [number, number, number, number, number, number];

interface Doc {
  data: number;
  doc: number;
  /** ページ番号と、開いたページ。使った順。 */
  pages: Map<number, number>;
  sizes: Float32Array;
}

export class Pdfium {
  private docs = new Map<number, Doc>();
  private next = 1;

  private constructor(private lib: WrappedPdfiumModule) {}

  static async load(): Promise<Pdfium> {
    const response = await fetch(wasmUrl);
    const lib = await init({ wasmBinary: await response.arrayBuffer() });
    lib.PDFiumExt_Init();
    return new Pdfium(lib);
  }

  private get memory(): Uint8Array<ArrayBuffer> {
    // メモリが広がると別の領域になるので、毎回取り直す
    return (this.lib.pdfium as unknown as { HEAPU8: Uint8Array<ArrayBuffer> }).HEAPU8;
  }

  /** `size` バイトを一時的に使う。 */
  private using<T>(size: number, f: (at: number) => T): T {
    const { malloc, free } = this.lib.pdfium.wasmExports;
    const at = malloc(Math.max(size, 8));
    if (!at) throw new Error("out of memory");
    try {
      return f(at);
    } finally {
      free(at);
    }
  }

  private float(at: number): number {
    return this.lib.pdfium.getValue(at, "float");
  }

  private load(bytes: Uint8Array): Doc {
    const { malloc, free } = this.lib.pdfium.wasmExports;
    const data = malloc(bytes.length);
    if (!data) throw new Error("out of memory");
    this.memory.set(bytes, data);
    const doc = this.lib.FPDF_LoadMemDocument(data, bytes.length, "");
    if (!doc) {
      const code = this.lib.FPDF_GetLastError();
      free(data);
      throw new Error(code === PASSWORD_ERROR ? "locked" : `pdfium: ${code}`);
    }
    return { data, doc, pages: new Map(), sizes: new Float32Array() };
  }

  private unload(d: Doc) {
    for (const p of d.pages.values()) this.lib.FPDF_ClosePage(p);
    this.lib.FPDF_CloseDocument(d.doc);
    this.lib.pdfium.wasmExports.free(d.data);
  }

  private page(d: Doc, i: number): number {
    let page = d.pages.get(i);
    if (page) {
      d.pages.delete(i);
    } else {
      page = this.lib.FPDF_LoadPage(d.doc, i);
      if (!page) throw new Error(`page ${i + 1}`);
    }
    d.pages.set(i, page);
    for (const [old, p] of d.pages) {
      if (d.pages.size <= KEEP) break;
      this.lib.FPDF_ClosePage(p);
      d.pages.delete(old);
    }
    return page;
  }

  private matrix(page: number, width: number, height: number): Matrix {
    const [w, h] = [Math.round(width * SCALE), Math.round(height * SCALE)];
    const at = (x: number, y: number) =>
      this.using(8, (p) => {
        this.lib.FPDF_PageToDevice(page, 0, 0, w, h, 0, x, y, p, p + 4);
        const get = (q: number) => this.lib.pdfium.getValue(q, "i32") / SCALE;
        return [get(p), get(p + 4)] as const;
      });
    const [o, x, y] = [at(0, 0), at(FAR, 0), at(0, FAR)];
    // 90度単位の回転しかないので、係数は-1、0、1のどれか
    const k = (v: number, base: number) => Math.round((v - base) / FAR);
    return [k(x[0], o[0]), k(y[0], o[0]), o[0], k(x[1], o[1]), k(y[1], o[1]), o[1]];
  }

  open(bytes: Uint8Array): number {
    const d = this.load(bytes);
    try {
      const count = this.lib.FPDF_GetPageCount(d.doc);
      d.sizes = new Float32Array(count * 8);
      for (let i = 0; i < count; i++) {
        const page = this.page(d, i);
        const width = this.lib.FPDF_GetPageWidthF(page);
        const height = this.lib.FPDF_GetPageHeightF(page);
        d.sizes.set([width, height, ...this.matrix(page, width, height)], i * 8);
      }
    } catch (e) {
      this.unload(d);
      throw e;
    }
    const number = this.next++;
    this.docs.set(number, d);
    return number;
  }

  private get(number: number): Doc {
    const d = this.docs.get(number);
    if (!d) throw new Error("closed");
    return d;
  }

  close(number: number) {
    const d = this.docs.get(number);
    this.docs.delete(number);
    if (d) this.unload(d);
  }

  sizes(number: number): Float32Array {
    return this.get(number).sizes;
  }

  private withText<T>(page: number, f: (text: number, count: number) => T): T {
    const text = this.lib.FPDFText_LoadPage(page);
    if (!text) throw new Error("text");
    try {
      return f(text, Math.max(this.lib.FPDFText_CountChars(text), 0));
    } finally {
      this.lib.FPDFText_ClosePage(text);
    }
  }

  chars(number: number, i: number): [Uint32Array, Float32Array] {
    const d = this.get(number);
    const [a, b, c, e, f, g] = d.sizes.subarray(i * 8 + 2, i * 8 + 8);
    return this.withText(this.page(d, i), (text, count) => {
      const codes = new Uint32Array(count);
      const rects = new Float32Array(count * 4).fill(NaN);
      this.using(16, (box) => {
        for (let n = 0; n < count; n++) {
          codes[n] = this.lib.FPDFText_GetUnicode(text, n);
          if (!this.lib.FPDFText_GetLooseCharBox(text, n, box)) continue;
          const [left, top, right, bottom] = [0, 4, 8, 12].map((o) => this.float(box + o));
          const [x0, x1] = [a * left + b * top + c, a * right + b * bottom + c];
          const [y0, y1] = [e * left + f * top + g, e * right + f * bottom + g];
          const [w, h] = [Math.abs(x1 - x0), Math.abs(y1 - y0)];
          rects.set([Math.min(x0, x1), Math.min(y0, y1), w, h], n * 4);
        }
      });
      return [codes, rects];
    });
  }

  private utf16(at: number, bytes: number): string {
    return new TextDecoder("utf-16le").decode(this.memory.slice(at, at + bytes));
  }

  plain(bytes: Uint8Array): string[] {
    const d = this.load(bytes);
    try {
      return Array.from({ length: this.lib.FPDF_GetPageCount(d.doc) }, (_, i) =>
        this.withText(this.page(d, i), (text, count) =>
          this.using((count + 1) * 4, (at) => {
            // 終わりの印も数に入る
            const n = this.lib.FPDFText_GetText(text, 0, count, at);
            return this.utf16(at, Math.max(n - 1, 0) * 2);
          }),
        ),
      );
    } finally {
      this.unload(d);
    }
  }

  render(number: number, i: number, width: number): ImageData {
    const d = this.get(number);
    const [w, h] = d.sizes.subarray(i * 8, i * 8 + 2);
    const height = Math.max(Math.round((width * h) / w), 1);
    const page = this.page(d, i);
    return this.using(width * height * 4, (at) => {
      const bitmap = this.lib.FPDFBitmap_CreateEx(width, height, BGRA, at, width * 4);
      if (!bitmap) throw new Error("bitmap");
      try {
        this.lib.FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0xffffffff);
        this.lib.FPDF_RenderPageBitmap(bitmap, page, 0, 0, width, height, 0, FLAGS);
      } finally {
        this.lib.FPDFBitmap_Destroy(bitmap);
      }
      const pixels = new Uint8ClampedArray(this.memory.slice(at, at + width * height * 4).buffer);
      return new ImageData(pixels, width, height);
    });
  }

  /** 目次の移動先の、ページの中での高さ。 */
  private height(number: number, page: number, dest: number): number | null {
    // XYZ、FitH、FitR、FitBH。ほかは高さが決まっていない
    const PLACES: Record<number, number> = { 1: 1, 3: 0, 5: 3, 7: 0 };
    const top = this.using(4 + 4 * 4, (at) => {
      const place = PLACES[this.lib.FPDFDest_GetView(dest, at, at + 4)];
      const count = this.lib.pdfium.getValue(at, "i32");
      return place < count ? this.float(at + 4 + place * 4) : null;
    });
    const [f, g] = this.get(number).sizes.subarray(page * 8 + 6, page * 8 + 8);
    // 0は、決まっていないという意味で使われている
    return top ? f * top + g : null;
  }

  outline(number: number): OutlineItem[] {
    const { doc } = this.get(number);
    const out: OutlineItem[] = [];
    const seen = new Set<number>();
    const walk = (parent: number, depth: number) => {
      let item = this.lib.FPDFBookmark_GetFirstChild(doc, parent);
      // 壊れたPDFでは、目次が循環していることがある
      while (item && !seen.has(item) && depth < 20) {
        seen.add(item);
        const bytes = this.lib.FPDFBookmark_GetTitle(item, 0, 0);
        const title = this.using(bytes, (at) => {
          this.lib.FPDFBookmark_GetTitle(item, at, bytes);
          return this.utf16(at, Math.max(bytes - 2, 0));
        });
        let dest = this.lib.FPDFBookmark_GetDest(doc, item);
        const action = dest ? 0 : this.lib.FPDFBookmark_GetAction(item);
        if (action) dest = this.lib.FPDFAction_GetDest(doc, action);
        const page = dest ? this.lib.FPDFDest_GetDestPageIndex(doc, dest) : -1;
        if (title.trim()) {
          const y = page < 0 ? null : this.height(number, page, dest);
          out.push({ title: title.trim(), page: page < 0 ? null : page, depth, y });
        }
        walk(item, depth + 1);
        item = this.lib.FPDFBookmark_GetNextSibling(doc, item);
      }
    };
    walk(0, 0);
    return out;
  }
}
