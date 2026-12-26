// アイコンとマークの形。マークはデスクトップ版と同じファイルを使う。

import arrowLeft from "lucide-static/icons/arrow-left.svg?raw";
import folder from "../../../desktop/assets/icons/library-folder.svg?raw";
import sort from "lucide-static/icons/arrow-up-down.svg?raw";
import bookOpen from "lucide-static/icons/book-open.svg?raw";
import bookmark from "lucide-static/icons/bookmark.svg?raw";
import caseSensitive from "lucide-static/icons/case-sensitive.svg?raw";
import check from "lucide-static/icons/check.svg?raw";
import chevronDown from "lucide-static/icons/chevron-down.svg?raw";
import chevronRight from "lucide-static/icons/chevron-right.svg?raw";
import chevronUp from "lucide-static/icons/chevron-up.svg?raw";
import circleAlert from "lucide-static/icons/circle-alert.svg?raw";
import cloud from "lucide-static/icons/cloud.svg?raw";
import copy from "lucide-static/icons/copy.svg?raw";
import filePlus from "lucide-static/icons/file-plus.svg?raw";
import fileText from "lucide-static/icons/file-text.svg?raw";
import scope from "lucide-static/icons/folder.svg?raw";
import hand from "lucide-static/icons/hand.svg?raw";
import highlighter from "lucide-static/icons/highlighter.svg?raw";
import info from "lucide-static/icons/info.svg?raw";
import translate from "lucide-static/icons/languages.svg?raw";
import library from "lucide-static/icons/library.svg?raw";
import link from "lucide-static/icons/link.svg?raw";
import list from "lucide-static/icons/list.svg?raw";
import note from "lucide-static/icons/message-square.svg?raw";
import notePlus from "lucide-static/icons/message-square-plus.svg?raw";
import noteText from "lucide-static/icons/message-square-text.svg?raw";
import minus from "lucide-static/icons/minus.svg?raw";
import pointer from "lucide-static/icons/mouse-pointer-2.svg?raw";
import fit from "lucide-static/icons/move-horizontal.svg?raw";
import pencil from "lucide-static/icons/pencil.svg?raw";
import plus from "lucide-static/icons/plus.svg?raw";
import quote from "lucide-static/icons/quote.svg?raw";
import refresh from "lucide-static/icons/refresh-cw.svg?raw";
import regex from "lucide-static/icons/regex.svg?raw";
import history from "lucide-static/icons/rotate-ccw-clock.svg?raw";
import search from "lucide-static/icons/search.svg?raw";
import settings from "lucide-static/icons/settings.svg?raw";
import area from "lucide-static/icons/square-dashed.svg?raw";
import tag from "lucide-static/icons/tag.svg?raw";
import trash from "lucide-static/icons/trash.svg?raw";
import x from "lucide-static/icons/x.svg?raw";

export const icons = {
  arrowLeft,
  area,
  bookOpen,
  bookmark,
  caseSensitive,
  check,
  chevronDown,
  chevronRight,
  chevronUp,
  circleAlert,
  cloud,
  copy,
  filePlus,
  fileText,
  fit,
  folder,
  hand,
  highlighter,
  history,
  info,
  library,
  link,
  list,
  minus,
  note,
  notePlus,
  noteText,
  pencil,
  plus,
  pointer,
  quote,
  refresh,
  regex,
  scope,
  search,
  settings,
  sort,
  tag,
  translate,
  trash,
  x,
};

export type IconName = keyof typeof icons;

const files = import.meta.glob<string>("../../../desktop/assets/marks/*.svg", {
  eager: true,
  query: "?raw",
  import: "default",
});

/** マークの形。`none` は、マークが付いていないことを示す。 */
export const markShapes: Record<string, string> = Object.fromEntries(
  Object.entries(files).map(([path, svg]) => [
    path.replace(/^.*\/|\.svg$/g, ""),
    svg.replaceAll("#000", "currentColor"),
  ]),
);

/** 選べるマークの形。 */
export const SHAPES = [
  "star",
  "flag",
  "circle",
  "diamond",
  "square",
  "triangle",
  "heart",
  "cross",
];

/** 選べるマークの色。 */
export const COLORS = [
  "#C28500",
  "#CF3F2E",
  "#2468CC",
  "#1D7F55",
  "#7A4FC0",
  "#C2417C",
  "#0F8294",
  "#5C6166",
];

/** 選べるハイライトの色。掛け合わせて塗るので、薄い色にする。 */
export const HIGHLIGHTS = ["#FFE45C", "#BFE3FF", "#C9EFC0", "#FFCBDA", "#FFD6A0"];
