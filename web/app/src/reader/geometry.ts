// 座標の変換と、ページの並べ方。

import type { Annotation, Box, NoteKind, PageSize, PdfRect } from "../api";

/** 倍率1のときの、1ptあたりの論理ピクセル。 */
const PX_PER_PT = 96 / 72;
/** ページの間と端のすき間。 */
export const GAP = 14;
/**
 * ページと右の欄の間の、注釈の引き出し線を通すすき間。
 * 右の欄を切り替えてもページが動かないように、注釈を出していなくても空けておく。
 */
const GUTTER = 24;
/** ピンの大きさ（pt）。coreの `annotations::PIN_SIZE` と同じ。 */
const PIN_SIZE = 18;

export const pointToView = ([, , a, b, c, d, e, f]: PageSize, x: number, y: number) =>
  [a * x + b * y + c, d * x + e * y + f] as const;

export function pointToPdf([, , a, b, c, d, e, f]: PageSize, x: number, y: number) {
  const det = a * e - b * d;
  const [u, v] = [x - c, y - f];
  return [(e * u - b * v) / det, (a * v - d * u) / det] as const;
}

export function rectToView(size: PageSize, r: PdfRect): Box {
  const [x0, y0] = pointToView(size, r.x0, r.y0);
  const [x1, y1] = pointToView(size, r.x1, r.y1);
  return [Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0)];
}

export function rectToPdf(size: PageSize, [x, y, w, h]: Box): PdfRect {
  const [x0, y0] = pointToPdf(size, x, y);
  const [x1, y1] = pointToPdf(size, x + w, y + h);
  const round = (v: number) => Math.round(v * 100) / 100;
  return {
    x0: round(Math.min(x0, x1)),
    y0: round(Math.min(y0, y1)),
    x1: round(Math.max(x0, x1)),
    y1: round(Math.max(y0, y1)),
  };
}

export const inside = ([x, y, w, h]: Box, px: number, py: number) =>
  px >= x && px <= x + w && py >= y && py <= y + h;

/** 注釈の占める範囲。 */
export function boxesOf(size: PageSize, kind: NoteKind): Box[] {
  if (kind.type === "highlight") return kind.quads.map((q) => rectToView(size, q));
  if (kind.type === "area") return [rectToView(size, kind.rect)];
  const [x, y] = pointToView(size, kind.x, kind.y);
  return [[x - PIN_SIZE / 2, y - PIN_SIZE / 2, PIN_SIZE, PIN_SIZE]];
}

/** 注釈の線をつなぐ高さ。 */
export function anchorOf(size: PageSize, { kind }: Annotation): number {
  const [box] = boxesOf(size, kind);
  if (!box) return 0;
  return kind.type === "area" ? box[1] : box[1] + box[3] / 2;
}

export interface Layout {
  /** 1ptあたりの論理ピクセル。 */
  scale: number;
  columns: number;
  pages: { left: number; top: number; width: number; height: number }[];
  /** 注釈の欄も合わせた、全体の幅。 */
  width: number;
  height: number;
}

const chunks = <T>(list: T[], n: number) =>
  Array.from({ length: Math.ceil(list.length / n) }, (_, i) => list.slice(i * n, i * n + n));

/** 段の幅（pt）。最後に1ページだけ残ったときは、左に寄せるために2ページ分とする。 */
const rowWidth = (row: PageSize[], columns: number) =>
  (row.reduce((sum, p) => sum + p[0], 0) * columns) / row.length;

function widest(pages: PageSize[], columns: number) {
  return Math.max(1, ...chunks(pages, columns).map((r) => rowWidth(r, columns)));
}

export const columnsOf = (pages: PageSize[], spread: boolean) =>
  spread && pages.length > 1 ? 2 : 1;

/** ページを並べる。`panel` は、注釈の欄の幅。 */
export function layOut(pages: PageSize[], zoom: number, columns: number, panel: number): Layout {
  const scale = zoom * PX_PER_PT;
  const wide = widest(pages, columns);
  const out: Layout["pages"] = [];
  let top = GAP;
  for (const row of chunks(pages, columns)) {
    let left = GAP + ((wide - rowWidth(row, columns)) / 2) * scale;
    for (const [w, h] of row) {
      out.push({ left, top, width: w * scale, height: h * scale });
      left += w * scale + GAP;
    }
    top += Math.max(...row.map((p) => p[1])) * scale + GAP;
  }
  const width = wide * scale + GAP * (columns + 1) + GUTTER + panel;
  return { scale, columns, pages: out, width, height: top };
}

/** ページと注釈の両方が、横に収まる倍率。 */
export function fittingZoom(pages: PageSize[], view: number, columns: number, panel: number) {
  const available = view - GUTTER - panel - GAP * (columns + 1) - 8;
  return available / (widest(pages, columns) * PX_PER_PT);
}
