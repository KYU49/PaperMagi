// 論文リスト。左に表、右に選んだ論文の情報を出す。

import { effect, signal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Row, SortKey } from "./api";
import { save, stored } from "./config";
import { Detail } from "./detail";
import { shortDate, shortTime, tr } from "./i18n";
import {
  change,
  chooseFiles,
  filling,
  chosen,
  clickRow,
  detail,
  findPdfs,
  importFiles,
  labels,
  marks,
  menu,
  modal,
  openPaper,
  rows,
  scope,
  search,
  searchAll,
  searching,
  selected,
  setSearch,
  sort,
  sortBy,
  refresh,
  titlesTranslated,
  toTrash,
} from "./state";
import { Button, cx, dragSource, Grip, Icon, IconButton, MarkIcon, Splitter, Tag, TextField } from "./ui";

/** 行の高さ。`styles.css` の `.paper` に合わせる。 */
const ROW_HEIGHT = 54;
/** 印の列に並べる数。これより多く付いているときは、先頭から出す。 */
const MARKS_IN_ROW = 4;

export const LIST_SEARCH = "list-search";

const detailWidth = signal(stored.detailWidth ?? 320);

/** 著者、年、雑誌名、追加日、最終閲覧の列の幅。 */
const COLUMNS = [180, 54, 140, 74, 74];
/** ここから右は日付の列。 */
const DATES = 3;
const MIN_COLUMN = 40;
const columns = signal(stored.columns?.length === COLUMNS.length ? stored.columns : COLUMNS);
effect(() => save({ columns: columns.value, detailWidth: detailWidth.value }));

/** 列の境目を動かす。題名との境目では著者の列だけを、ほかでは左右の列の幅を変える。 */
function resizeColumn(right: number, before: number[], moved: number) {
  const next = [...before];
  let by = Math.min(moved, before[right] - MIN_COLUMN);
  if (right > 0) {
    by = Math.max(by, MIN_COLUMN - before[right - 1]);
    next[right - 1] += by;
  }
  next[right] = Math.min(before[right] - by, 600);
  columns.value = next;
}

/** 著者から右の列。見出しと行で、幅をそろえる。 */
const Cell = ({ column, children }: { column: number; children?: ComponentChildren }) => (
  <div class={cx("cell", column >= DATES && "date")} style={{ width: columns.value[column] }}>
    {children}
  </div>
);

/** 並んだ著者名を、最後の著者とその前に分ける。 */
function Authors({ names }: { names: string }) {
  const at = names.lastIndexOf(", ");
  return (
    <>
      {at >= 0 && <div class="truncate">{names.slice(0, at)}</div>}
      <div class="truncate">{at >= 0 ? names.slice(at + 2) : names}</div>
    </>
  );
}

function scopeName(): string {
  const s = scope.value;
  if (s.type === "label") return labels.value.find((l) => l.id === s.value)?.path ?? "";
  if (s.type === "mark") return marks.value.find((m) => m.id === s.value)?.name ?? "";
  const names = {
    all: tr("scope.all"),
    read_later: tr("scope.read_later"),
    recently_added: tr("scope.recently_added"),
    recently_read: tr("scope.recently_read"),
    unsorted: tr("scope.unsorted"),
    metadata_only: tr("scope.metadata_only"),
    retracted: tr("scope.retracted"),
    duplicates: tr("scope.duplicates"),
    trash: tr("scope.trash"),
  };
  return names[s.type];
}

/** 論文に付いているマーク。並び順は、どの論文でも同じにする。 */
export function Marks({ ids, later, max }: { ids: string[]; later?: boolean; max?: number }) {
  const shown = marks.value.filter((m) => ids.includes(m.id)).slice(0, max);
  return (
    <>
      {shown.map((m) => (
        <MarkIcon key={m.id} mark={m} />
      ))}
      {later && <Icon small name="bookmark" />}
      {shown.length === 0 && !later && <MarkIcon />}
    </>
  );
}

function Toolbar() {
  const everywhere = searching.value && searchAll.value;
  const n = selected.value.length;
  return (
    <div class="list-toolbar">
      <div class="list-search">
        <TextField
          id={LIST_SEARCH}
          value={search.value}
          placeholder={tr("list.search")}
          clearable
          onText={setSearch}
        />
      </div>
      <span class="muted scope-name truncate">{everywhere ? tr("scope.all") : scopeName()}</span>
      <span class="muted nowrap">{tr("list.count", { n: rows.value.length })}</span>
      {searching.value && scope.value.type !== "all" && (
        <Button
          onClick={() => {
            searchAll.value = !searchAll.value;
            void refresh();
          }}
        >
          {everywhere ? tr("list.search_scope") : tr("list.search_all")}
        </Button>
      )}
      <div class="grow" />
      {rows.value.some((r) => r.title_ja) && (
        <Button
          kind="outlined"
          class="titles"
          onClick={() => (titlesTranslated.value = !titlesTranslated.value)}
        >
          {titlesTranslated.value ? tr("translate.titles_original") : tr("translate.titles")}
        </Button>
      )}
      {((n > 1 && scope.value.type !== "trash") ||
        (scope.value.type === "duplicates" && rows.value.length > 0)) && (
        <Button onClick={() => (modal.value = { type: "merge", ids: chosen.value })}>
          {tr("merge.merge")}
        </Button>
      )}
      {n > 0 &&
        (scope.value.type === "trash" ? (
          <>
            <Button
              onClick={() => {
                const ids = selected.value;
                selected.value = [];
                void change("restore", { ids });
              }}
            >
              {tr("list.restore")}
            </Button>
            <Button
              kind="danger"
              onClick={() => (modal.value = { type: "purge", ids: selected.value })}
            >
              {tr("list.purge")}
            </Button>
          </>
        ) : (
          <>
            {scope.value.type === "metadata_only" && (
              <Button onClick={() => void findPdfs(chosen.value)}>{tr("pdf.find")}</Button>
            )}
            <Button onClick={() => (modal.value = { type: "cite", ids: chosen.value })}>
              {tr("cite.title")}
            </Button>
            <Button onClick={() => void toTrash(selected.value)}>
              {tr("list.to_trash", { n })}
            </Button>
          </>
        ))}
      <IconButton icon="filePlus" tip={tr("import.files")} onClick={chooseFiles} />
      <IconButton
        class="narrow"
        aria-label={tr("import.identifier")}
        onClick={(e) => (menu.value = { type: "import", x: e.clientX, y: e.clientY })}
      >
        <Icon small name="chevronDown" />
      </IconButton>
    </div>
  );
}

/** `column` は、著者から右の何番目の列か。題名には付けない。 */
function Header({ name, sortKey, column }: { name: string; sortKey: SortKey; column?: number }) {
  const on = sort.value.key === sortKey;
  const before = useRef(columns.value);
  return (
    <div
      class={cx("cell", "sortable", column === undefined && "title", column! >= DATES && "date", on && "on")}
      style={column === undefined ? undefined : { width: columns.value[column] }}
      onClick={() => sortBy(sortKey)}
    >
      {column !== undefined && (
        <Grip
          class="column-edge"
          onStart={() => (before.current = columns.value)}
          onMove={(moved) => resizeColumn(column, before.current, moved)}
        />
      )}
      <span class="truncate">{name}</span>
      {on && <Icon small name={sort.value.ascending ? "chevronUp" : "chevronDown"} />}
    </div>
  );
}

function PaperRow({ row }: { row: Row }) {
  const on = selected.value.includes(row.id);
  const target = on ? selected.value : [row.id];
  const title = row.title || tr("list.no_title");
  const translated = titlesTranslated.value && row.title_ja;
  return (
    <div
      class={cx("row", "paper", on && "on")}
      onClick={(e) => clickRow(row, e)}
      onDblClick={() => void openPaper(row.id)}
      {...dragSource(
        () => ({ type: "papers", ids: target }),
        () =>
          target.length > 1
            ? tr("list.dragging", { n: target.length })
            : translated || title,
      )}
    >
      <div class="cell marks">
        <IconButton
          class="mark-button"
          tip={tr("mark.change")}
          onClick={(e) => {
            e.stopPropagation();
            menu.value = { type: "marks", ids: target, x: e.clientX, y: e.clientY };
          }}
          onDblClick={(e) => e.stopPropagation()}
        >
          <Marks ids={row.mark_ids} later={row.is_read_later} max={MARKS_IN_ROW} />
        </IconButton>
      </div>
      <div class="cell title">
        {row.is_retracted && <Tag>{tr("retraction.tag")}</Tag>}
        <span class="two-lines" title={translated ? `${translated}\n${title}` : title}>
          {translated || title}
        </span>
      </div>
      <Cell column={0}>
        <Authors names={row.authors} />
      </Cell>
      <Cell column={1}>{row.year}</Cell>
      <Cell column={2}>
        <div class="two-lines">{row.container_title}</div>
      </Cell>
      <Cell column={3}>{shortDate(row.added_at)}</Cell>
      <Cell column={4}>{shortTime(row.last_read_at)}</Cell>
    </div>
  );
}

/** 見えている行だけを作る。数千件あっても重くならない。 */
function Rows() {
  const ref = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 800 });
  useLayoutEffect(() => {
    const el = ref.current!;
    const update = () => setView({ top: el.scrollTop, height: el.clientHeight });
    const resized = new ResizeObserver(update);
    resized.observe(el);
    el.addEventListener("scroll", update, { passive: true });
    return () => {
      resized.disconnect();
      el.removeEventListener("scroll", update);
    };
  }, []);
  const all = rows.value;
  const first = Math.max(Math.floor(view.top / ROW_HEIGHT) - 5, 0);
  const shown = all.slice(first, first + Math.ceil(view.height / ROW_HEIGHT) + 10);
  return (
    <div ref={ref} class="rows">
      {all.length === 0 ? (
        <div class="message">{tr(filling.value ? "folder.opening" : searching.value ? "list.not_found" : "list.empty")}</div>
      ) : (
        <div style={{ height: all.length * ROW_HEIGHT, paddingTop: first * ROW_HEIGHT }}>
          {shown.map((r) => (
            <PaperRow key={r.id} row={r} />
          ))}
        </div>
      )}
    </div>
  );
}

const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;

export function PaperList() {
  const [over, setOver] = useState(false);
  return (
    <div class="list">
      <div
        class={cx("table", over && "over")}
        onDragOver={(e) => {
          if (!hasFiles(e)) return;
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node)) setOver(false);
        }}
        onDrop={(e) => {
          setOver(false);
          if (!hasFiles(e)) return;
          e.preventDefault();
          void importFiles([...(e.dataTransfer?.files ?? [])]);
        }}
      >
        <Toolbar />
        <div class="row header">
          <div class="cell marks" />
          <Header name={tr("column.title")} sortKey="title" />
          <Header column={0} name={tr("column.authors")} sortKey="authors" />
          <Header column={1} name={tr("column.year")} sortKey="year" />
          <Header column={2} name={tr("column.journal")} sortKey="container_title" />
          <Header column={3} name={tr("column.added")} sortKey="added_at" />
          <Header column={4} name={tr("column.opened")} sortKey="last_read_at" />
        </div>
        <Rows />
      </div>
      {detail.value && (
        <>
          <Splitter
            side="right"
            size={detailWidth.value}
            min={240}
            max={560}
            onSize={(w) => (detailWidth.value = w)}
          />
          <div class="list-side" style={{ width: detailWidth.value }}>
            <Detail />
          </div>
        </>
      )}
    </div>
  );
}
