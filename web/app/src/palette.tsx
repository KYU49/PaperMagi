// コマンドパレット（Ctrl+K）。操作、分類、ラベル、論文を、名前で探して実行する。

import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { run, type Row } from "./api";
import { inArtifact } from "./artifact";
import { tr } from "./i18n";
import type { IconName } from "./icons";
import { LIST_SEARCH } from "./list";
import { PDF_SEARCH, tools } from "./reader/view";
import {
  activate,
  active,
  chooseFiles,
  chooseFolder,
  chosen,
  closeTab,
  counts,
  detail,
  labels,
  marks,
  modal,
  openPaper,
  openSettings,
  palette,
  readFolder,
  selectScope,
  showInList,
  side,
  supported,
  sync,
  toggleSpread,
  writeZip,
} from "./state";
import { Choice, composing, focusAll, Icon, TextField, useDismiss } from "./ui";
import type { Scope } from "./api";

/** 一緒に出す論文の件数。 */
const PAPERS = 8;

interface Item {
  icon: IconName;
  name: string;
  /** 名前の右に薄く出す補足。 */
  hint?: string;
  run: () => unknown;
}

const item = (icon: IconName, name: string, run: () => unknown, hint?: string): Item => ({
  icon,
  name,
  run,
  hint,
});

export const focusSearch = () =>
  focusAll(
    document.getElementById(active.value ? PDF_SEARCH : LIST_SEARCH) as HTMLInputElement | null,
  );

/** 今の画面でできる操作と、移動できる分類。 */
function commands(): Item[] {
  const out: Item[] = [];
  const reader = active.value;
  if (reader) {
    out.push(
      item("search", tr("reader.search"), focusSearch),
      ...tools().map(([tool, icon, name]) =>
        item(icon, name, () => reader.tool.value !== tool && reader.setTool(tool)),
      ),
      item("fit", tr("reader.fit"), () => reader.fitWidth()),
      item("bookOpen", tr("reader.spread"), toggleSpread),
    );
    if (reader.shownTranslation.value) {
      const name = reader.showTranslation.value ? tr("translate.original") : tr("translate.show");
      out.push(item("translate", name, () => reader.toggleTranslation()));
    }
    if (reader.outline.value.length) {
      const toggle = () => (reader.showOutline.value = !reader.showOutline.value);
      out.push(item("list", tr("reader.outline"), toggle));
    }
    out.push(
      item("highlighter", tr("reader.notes"), () => (side.value = "notes")),
      item("info", tr("reader.info"), () => (side.value = "info")),
      item("x", tr("reader.close_tab"), () => closeTab(reader)),
      item("library", tr("list.title"), () => activate(null)),
    );
  } else {
    out.push(item("search", tr("list.search"), focusSearch));
  }
  const ids = chosen.value;
  if (ids.length) {
    out.push(item("quote", tr("cite.title"), () => (modal.value = { type: "cite", ids })));
  }
  const paper = detail.value?.paper;
  if (paper) {
    const edit = () => (modal.value = { type: "edit", id: paper.id });
    out.push(item("pencil", tr("edit.title"), edit));
  }
  const go = (icon: IconName, name: string, to: Scope) => item(icon, name, () => selectScope(to));
  out.push(
    item("filePlus", tr("import.files"), chooseFiles),
    item("refresh", tr("folder.check"), sync),
    ...(supported ? [item("folder", tr("folder.other"), chooseFolder)] : []),
    ...(inArtifact
      ? [
          item("folder", tr("artifact.read_folder"), readFolder),
          item("folder", tr("artifact.write_zip"), writeZip),
        ]
      : [
          item("link", tr("import.identifier"), () => (modal.value = { type: "identifiers" })),
          item("cloud", tr("drive.connect"), () => (modal.value = { type: "drive" })),
        ]),
    item("settings", tr("settings.title"), openSettings),
    go("scope", tr("scope.all"), { type: "all" }),
    go("scope", tr("scope.read_later"), { type: "read_later" }),
    go("scope", tr("scope.recently_added"), { type: "recently_added" }),
    go("scope", tr("scope.recently_read"), { type: "recently_read" }),
    go("scope", tr("scope.unsorted"), { type: "unsorted" }),
    go("scope", tr("scope.metadata_only"), { type: "metadata_only" }),
    ...(counts.value.retracted > 0
      ? [go("scope", tr("scope.retracted"), { type: "retracted" })]
      : []),
    ...(counts.value.duplicates > 0
      ? [go("scope", tr("scope.duplicates"), { type: "duplicates" })]
      : []),
    go("scope", tr("scope.trash"), { type: "trash" }),
    ...marks.value.map((m) => go("bookmark", m.name, { type: "mark", value: m.id })),
    ...labels.value.map((l) => go("tag", l.path, { type: "label", value: l.id })),
  );
  return out;
}

const paperItem = (r: Row): Item =>
  item(
    "fileText",
    r.title || tr("list.no_title"),
    () => (r.has_pdf ? openPaper(r.id) : showInList(r.id)),
    `${r.is_retracted ? `${tr("retraction.tag")}  ` : ""}${r.authors} ${r.year ?? ""}`.trim(),
  );

const close = () => (palette.value = false);

export function Palette() {
  const ref = useDismiss(close);
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [papers, setPapers] = useState<Row[]>([]);
  const [at, setAt] = useState(0);

  useLayoutEffect(() => input.current?.focus(), []);
  useEffect(() => {
    let current = true;
    const search = text.trim();
    if (!search) return setPapers([]);
    run("list", {
      scope: { type: "all" },
      search,
      sort: "relevance",
      ascending: false,
      limit: PAPERS,
    }).then(
      (r) => current && setPapers(r),
      () => {},
    );
    return () => void (current = false);
  }, [text]);

  // 空白で区切った語を、全て含むもの
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const matches = (i: Item) => words.every((w) => i.name.toLowerCase().includes(w));
  const items = [...commands().filter(matches), ...papers.map(paperItem)];
  const current = Math.min(at, Math.max(items.length - 1, 0));
  const pick = (i: Item | undefined) => {
    if (!i) return;
    // 入力欄に移る操作もあるので、先に閉じる
    close();
    setTimeout(i.run);
  };
  const step = (by: number) => setAt((current + by + items.length) % Math.max(items.length, 1));
  return (
    <div class="palette">
      <div
        ref={ref}
        class="popup"
        onKeyDown={(e) => {
          e.stopPropagation();
          if (composing(e) || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
          e.preventDefault();
          step(e.key === "ArrowDown" ? 1 : -1);
        }}
      >
        <TextField
          inputRef={input}
          value={text}
          placeholder={tr("common.palette")}
          onText={(t) => {
            setText(t);
            setAt(0);
          }}
          onEnter={() => pick(items[current])}
        />
        <div class="palette-items">
          {items.map((i, n) => (
            <PaletteRow key={n} item={i} on={n === current} pick={() => pick(i)} />
          ))}
          {items.length === 0 && <div class="muted no-match">{tr("common.no_match")}</div>}
        </div>
      </div>
    </div>
  );
}

function PaletteRow({ item, on, pick }: { item: Item; on: boolean; pick: () => void }) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (on) ref.current?.scrollIntoView({ block: "nearest" });
  }, [on]);
  return (
    <Choice on={on} onClick={pick}>
      <Icon name={item.icon} />
      <span ref={ref} class="grow truncate">
        {item.name}
      </span>
      <span class="hint truncate">{item.hint}</span>
    </Choice>
  );
}
