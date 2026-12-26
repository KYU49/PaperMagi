// 左の欄。分類、マーク、ラベルで一覧を絞り込む。

import { effect, signal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useLayoutEffect, useRef } from "preact/hooks";
import { run, type Id, type Label, type Scope } from "./api";
import { save, stored } from "./config";
import { tr } from "./i18n";
import {
  active,
  attempt,
  change,
  counts,
  labels,
  labelSort,
  libraryPlace,
  marks,
  menu,
  openSettings,
  reload,
  sameScope,
  scope,
  selectScope,
  sync,
} from "./state";
import { Choice, composing, cx, dropTarget, dragSource, focusAll, Icon, IconButton, MarkIcon } from "./ui";

/** 名前を入力しているラベル。 */
type Naming = { type: "new"; parent: Id | null } | { type: "rename"; id: Id };

const naming = signal<Naming | null>(null);
const collapsed = signal<ReadonlySet<Id>>(new Set(stored.collapsed));
const scopesClosed = signal(stored.scopesClosed ?? false);
const marksClosed = signal(stored.marksClosed ?? false);
const labelsClosed = signal(stored.labelsClosed ?? false);
effect(() =>
  save({
    collapsed: [...collapsed.value],
    scopesClosed: scopesClosed.value,
    marksClosed: marksClosed.value,
    labelsClosed: labelsClosed.value,
  }),
);

function setCollapsed(id: Id, on: boolean) {
  const next = new Set(collapsed.value);
  if (on) next.add(id);
  else next.delete(id);
  collapsed.value = next;
}

function startNaming(to: Naming) {
  labelsClosed.value = false;
  if (to.type === "new" && to.parent) setCollapsed(to.parent, false);
  naming.value = to;
}

export const renameLabel = (id: Id) => startNaming({ type: "rename", id });

/** 入力された名前でラベルを作るか、名前を変える。空なら何もしない。 */
async function finishNaming(name: string) {
  const to = naming.value;
  naming.value = null;
  if (!to || !name.trim()) return;
  if (to.type === "new") await change("create_label", { parent: to.parent, name: name.trim() });
  else await change("rename_label", { id: to.id, name: name.trim() });
}

export async function deleteLabel(label: Label) {
  const done = await attempt(() => run("delete_label", { id: label.id }));
  // 開いているラベルがなくなるので、1つ上に移る
  if (done && sameScope(scope.value, { type: "label", value: label.id })) {
    selectScope(label.parent ? { type: "label", value: label.parent } : { type: "all" });
  }
  await reload();
}

function moveLabel(id: Id, parent: Id | null, before: Id | null) {
  if (parent) setCollapsed(parent, false);
  void change("move_label", { id, parent, before });
}

/** 一覧でその分類を見ているか。論文を開いている間は、どれも選んでいない見た目にする。 */
const browsing = (s: Scope) => !active.value && sameScope(scope.value, s);

interface RowProps {
  depth?: number;
  leading?: ComponentChildren;
  name: string;
  count?: number;
  on?: boolean;
  trailing?: ComponentChildren;
  [prop: string]: unknown;
}

function NavRow({ depth = 0, leading, name, count, on, trailing, ...rest }: RowProps) {
  return (
    <Choice on={on} {...rest} style={{ paddingLeft: 14 * depth }}>
      <span class="leading">{leading}</span>
      <span class="grow truncate">{name}</span>
      {count !== undefined && <span class="count">{count}</span>}
      {trailing}
    </Choice>
  );
}

const Arrow = ({ open }: { open: boolean }) => (
  <Icon small name={open ? "chevronDown" : "chevronRight"} />
);

/** 行の先頭に置く、下にあるものを畳む矢印。 */
const Toggle = ({ open, flip }: { open: boolean; flip: () => void }) => (
  <IconButton
    small
    tip={tr("label.toggle")}
    onClick={(e) => {
      e.stopPropagation();
      unpin(e);
      flip();
    }}
  >
    <Arrow open={open} />
  </IconButton>
);

/** 上に固定する行の数。階層が深くても、ほかの行が見えなくならないようにする。 */
const MAX_PINNED = 5;

/** 数のままだと、pxが付いてしまう。 */
const levelStyle = (level: number) => ({ "--level": String(level) });

/** 見出しと、その下にあるもの。見出しは、下にあるものが見えている間は上に固定する。 */
const Group = ({ level, head, class: extra, children }: GroupProps) => (
  <div class={extra}>
    <div class={cx(level < MAX_PINNED && "pinned")} style={levelStyle(level)}>
      {head}
    </div>
    {children}
  </div>
);

interface GroupProps {
  level: number;
  head: ComponentChildren;
  class?: string;
  children?: ComponentChildren;
}

/** 固定した行を閉じるとき、元の行がちょうどその位置に来るように戻す。 */
function unpin(e: Event) {
  const head = (e.currentTarget as Element).closest<HTMLElement>(".pinned");
  const box = head?.closest(".scopes");
  if (!head || !box) return;
  const top = head.parentElement!.getBoundingClientRect().top;
  if (head.getBoundingClientRect().top - top < 1) return;
  box.scrollTop += top - box.getBoundingClientRect().top - parseFloat(getComputedStyle(head).top);
}

/** その下にラベルを追加するボタン。ラベルの行では、マウスを乗せたときだけ件数の代わりに出す。 */
const AddLabel = ({ parent }: { parent: Id | null }) => (
  <IconButton
    icon="plus"
    small
    class="add-label"
    tip={tr("label.add")}
    onClick={(e) => {
      e.stopPropagation();
      startNaming({ type: "new", parent });
    }}
  />
);

function NameInput({ depth, value = "" }: { depth: number; value?: string }) {
  const ref = useRef<HTMLInputElement>(null);
  const finished = useRef(false);
  useLayoutEffect(() => {
    // 先にフォーカスを移すと、入力欄が真ん中に来るまで大きく動く
    ref.current?.closest(".name-input")?.scrollIntoView({ block: "nearest" });
    focusAll(ref.current);
  }, []);
  const finish = (name: string) => {
    if (finished.current) return;
    finished.current = true;
    void finishNaming(name);
  };
  return (
    <div
      class="name-input"
      style={{ paddingLeft: 14 * depth + 20, ...levelStyle(Math.min(depth + 1, MAX_PINNED)) }}
    >
      <div class="input">
        <input
          ref={ref}
          defaultValue={value}
          placeholder={tr("label.new_placeholder")}
          onBlur={(e) => finish(e.currentTarget.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (composing(e)) return;
            if (e.key === "Enter") finish(e.currentTarget.value);
            if (e.key === "Escape") finish("");
          }}
        />
      </div>
    </div>
  );
}

function Labels({ parent, depth }: { parent: Id | null; depth: number }) {
  const children = labels.value.filter((l) => l.parent === parent);
  const n = naming.value;
  return (
    <>
      {n?.type === "new" && n.parent === parent && <NameInput depth={depth} />}
      {children.map((l, i) => (
        <LabelRow key={l.id} label={l} depth={depth} next={children[i + 1]?.id ?? null} />
      ))}
    </>
  );
}

function LabelRow({ label, depth, next }: { label: Label; depth: number; next: Id | null }) {
  const { id, parent } = label;
  const n = naming.value;
  const hasChildren = label.descendants.length > 0;
  const open = !collapsed.value.has(id);
  const manual = labelSort.value === "manual";
  // 自分や、自分の下には移せない
  const movable = (from: Id) =>
    from !== id && !labels.value.find((l) => l.id === from)?.descendants.includes(id);
  const renaming = n?.type === "rename" && n.id === id;
  const row = renaming ? (
    <NameInput depth={depth} value={label.name} />
  ) : (
    <div class="label-row">
      <NavRow
        depth={depth}
        name={label.name}
        count={counts.value.labels[id] ?? 0}
        on={browsing({ type: "label", value: id })}
        onClick={() => selectScope({ type: "label", value: id })}
        onContextMenu={(e: MouseEvent) => {
          e.preventDefault();
          menu.value = { type: "label", label, x: e.clientX, y: e.clientY };
        }}
        {...dragSource(
          () => ({ type: "label", id }),
          () => label.name,
        )}
        {...dropTarget(
          (d) => d.type === "papers" || movable(d.id),
          (d) => {
            if (d.type === "label") moveLabel(d.id, id, null);
            else void change("add_label", { ids: d.ids, path: label.path });
          },
        )}
        leading={hasChildren && <Toggle open={open} flip={() => setCollapsed(id, open)} />}
        trailing={<AddLabel parent={id} />}
      />
      {/* 自動で並べているときは、間に落とせない */}
      {manual && <Gap above accept={movable} drop={(from) => moveLabel(from, parent, id)} />}
      {/* 開いているラベルのすぐ下は、その子の場所になる */}
      {manual && !(hasChildren && open) && (
        <Gap accept={movable} drop={(from) => moveLabel(from, parent, next)} />
      )}
    </div>
  );
  return (
    <Group level={renaming ? MAX_PINNED : depth + 1} head={row}>
      {open && <Labels parent={id} depth={depth + 1} />}
    </Group>
  );
}

/** ラベルとラベルの間。ここに落とすと、その位置に並べる。 */
const Gap = ({
  above,
  accept,
  drop,
}: {
  above?: boolean;
  accept: (id: Id) => boolean;
  drop: (id: Id) => void;
}) => (
  <div
    class={cx("gap", above ? "above" : "below")}
    {...dropTarget(
      (d) => d.type === "label" && accept(d.id),
      (d) => d.type === "label" && drop(d.id),
    )}
  />
);

export function Sidebar({ width }: { width: number }) {
  const c = counts.value;
  const scopes = [
    [tr("scope.all"), c.all, "all"],
    [tr("scope.read_later"), c.read_later, "read_later"],
    [tr("scope.recently_added"), c.recently_added, "recently_added"],
    [tr("scope.recently_read"), c.recently_read, "recently_read"],
    [tr("scope.unsorted"), c.unsorted, "unsorted"],
    [tr("scope.metadata_only"), c.metadata_only, "metadata_only"],
    // ないことが多いので、あるときだけ出す
    ...(c.retracted > 0 || scope.value.type === "retracted"
      ? ([[tr("scope.retracted"), c.retracted, "retracted"]] as const)
      : []),
    ...(c.duplicates > 0 || scope.value.type === "duplicates"
      ? ([[tr("scope.duplicates"), c.duplicates, "duplicates"]] as const)
      : []),
    [tr("scope.trash"), c.trash, "trash"],
  ] as const;
  return (
    <nav class="sidebar" style={{ width }}>
      <div class="scopes">
        {scopes
          // 開いているものは、畳んでも残す
          .filter(([, , type]) => !scopesClosed.value || type === "all" || scope.value.type === type)
          .map(([name, count, type]) => (
            <NavRow
              key={type}
              name={name}
              leading={
                type === "all" && (
                  <Toggle
                    open={!scopesClosed.value}
                    flip={() => (scopesClosed.value = !scopesClosed.value)}
                  />
                )
              }
              count={count}
              on={browsing({ type })}
              onClick={() => selectScope({ type })}
            />
          ))}
        <Group
          class="section"
          level={0}
          head={
            <NavRow
              name={tr("mark.title")}
              leading={<Arrow open={!marksClosed.value} />}
              onClick={(e: MouseEvent) => {
                unpin(e);
                marksClosed.value = !marksClosed.value;
              }}
            />
          }
        >
          {!marksClosed.value &&
            marks.value.map((m) => (
              <NavRow
                key={m.id}
                name={m.name}
                leading={<MarkIcon mark={m} />}
                count={c.marks[m.id] ?? 0}
                on={browsing({ type: "mark", value: m.id })}
                onClick={() => selectScope({ type: "mark", value: m.id })}
                {...dropTarget(
                  (d) => d.type === "papers",
                  (d) =>
                    d.type === "papers" && change("set_mark", { ids: d.ids, mark: m.id, on: true }),
                )}
              />
            ))}
        </Group>
        <Group
          class="section"
          level={0}
          head={
            <NavRow
              name={tr("label.title")}
              leading={<Arrow open={!labelsClosed.value} />}
              trailing={
                <>
                  <IconButton
                    icon="sort"
                    small
                    tip={tr("label.sort")}
                    onClick={(e) => {
                      e.stopPropagation();
                      menu.value = { type: "label_sort", x: e.clientX, y: e.clientY };
                    }}
                  />
                  <AddLabel parent={null} />
                </>
              }
              onClick={(e: MouseEvent) => {
                unpin(e);
                labelsClosed.value = !labelsClosed.value;
              }}
              // 見出しに落とすと、一番上の階層の最後に移す
              {...dropTarget(
                (d) => d.type === "label",
                (d) => d.type === "label" && moveLabel(d.id, null, null),
              )}
            />
          }
        >
          {!labelsClosed.value && <Labels parent={null} depth={0} />}
        </Group>
      </div>
      <div class="sidebar-buttons">
        <IconButton icon="folder" tip={libraryPlace()} onClick={(e) => (menu.value = { type: "library", x: e.clientX, y: e.clientY })} />
        <IconButton icon="refresh" tip={tr("folder.check")} onClick={() => void sync()} />
        <IconButton icon="settings" tip={tr("settings.title")} onClick={() => void openSettings()} />
      </div>
    </nav>
  );
}
