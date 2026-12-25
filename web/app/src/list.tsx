// 論文リスト。左に表、右に選んだ論文の情報を出す。

import { signal } from "@preact/signals";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Row, SortKey } from "./api";
import { Detail } from "./detail";
import { shortDate, tr } from "./i18n";
import {
  change,
  chooseFiles,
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
  toTrash,
} from "./state";
import { Button, cx, dragSource, Icon, IconButton, MarkIcon, Splitter, Tag, TextField } from "./ui";

const ROW_HEIGHT = 34;
/** 印の列に並べる数。これより多く付いているときは、先頭から出す。 */
const MARKS_IN_ROW = 4;

export const LIST_SEARCH = "list-search";

const detailWidth = signal(320);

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

function Header({ name, sortKey, column }: { name: string; sortKey: SortKey; column: string }) {
  const on = sort.value.key === sortKey;
  return (
    <div class={cx("cell", column, "sortable", on && "on")} onClick={() => sortBy(sortKey)}>
      <span class="truncate">{name}</span>
      {on && <Icon small name={sort.value.ascending ? "chevronUp" : "chevronDown"} />}
    </div>
  );
}

function PaperRow({ row }: { row: Row }) {
  const on = selected.value.includes(row.id);
  const target = on ? selected.value : [row.id];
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
            : row.title || tr("list.no_title"),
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
        {row.title || tr("list.no_title")}
      </div>
      <div class="cell authors">{row.authors}</div>
      <div class="cell year">{row.year}</div>
      <div class="cell journal">{row.container_title}</div>
      <div class="cell added">{shortDate(row.added_at)}</div>
      <div class="cell opened">{shortDate(row.last_read_at)}</div>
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
        <div class="message">{searching.value ? tr("list.not_found") : tr("list.empty")}</div>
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
          <Header column="title" name={tr("column.title")} sortKey="title" />
          <Header column="authors" name={tr("column.authors")} sortKey="authors" />
          <Header column="year" name={tr("column.year")} sortKey="year" />
          <Header column="journal" name={tr("column.journal")} sortKey="container_title" />
          <Header column="added" name={tr("column.added")} sortKey="added_at" />
          <Header column="opened" name={tr("column.opened")} sortKey="last_read_at" />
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
