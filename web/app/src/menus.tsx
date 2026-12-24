// 押した位置に開くメニュー。

import type { Id } from "./api";
import { tr } from "./i18n";
import { change, detail, marks, menu, modal, rows, type Menu } from "./state";
import { renameLabel } from "./sidebar";
import { Choice, Icon, MarkIcon, MenuAt } from "./ui";
import type { ComponentChildren } from "preact";

const close = () => (menu.value = null);

const Item = ({ text, run }: { text: string; run: () => void }) => (
  <Choice
    onClick={() => {
      close();
      run();
    }}
  >
    {text}
  </Choice>
);

export function Menus() {
  const m = menu.value;
  if (!m) return null;
  return (
    <MenuAt key={`${m.x},${m.y}`} x={m.x} y={m.y} close={close}>
      {items(m)}
    </MenuAt>
  );
}

function items(m: Menu) {
  switch (m.type) {
    case "marks":
      return <MarkItems ids={m.ids} />;
    case "import":
      return (
        <Item
          text={tr("import.identifier")}
          run={() => (modal.value = { type: "identifiers" })}
        />
      );
    case "label":
      return (
        <>
          <Item text={tr("label.rename")} run={() => renameLabel(m.label.id)} />
          <Item
            text={tr("label.delete")}
            run={() => (modal.value = { type: "delete_label", label: m.label })}
          />
        </>
      );
    case "file":
      return (
        <Item
          // ブラウザにはOSのゴミ箱がなく、戻せない
          text={tr("list.purge")}
          run={() => (modal.value = { type: "trash_file", paper: m.paper, file: m.file })}
        />
      );
  }
}

/** 論文のマークと、「あとで読む」。 */
function marksOf(id: Id): { marks: Id[]; later: boolean } {
  const paper = detail.value?.paper;
  if (paper?.id === id) return { marks: paper.mark_ids ?? [], later: paper.is_read_later ?? false };
  const row = rows.value.find((r) => r.id === id);
  return { marks: row?.mark_ids ?? [], later: row?.is_read_later ?? false };
}

/** マークを付け外しする。続けて選べるように、開いたままにする。 */
function MarkItems({ ids }: { ids: Id[] }) {
  // 複数の論文を選んでいるときは、全部に付いている場合だけチェックを出す
  const now = ids.map(marksOf);
  const later = now.every((m) => m.later);
  const item = (key: string, symbol: ComponentChildren, name: string, on: boolean, f: () => void) => (
    <Choice key={key} class="mark-item" onClick={f}>
      {symbol}
      <span class="grow">{name}</span>
      {on && <Icon small name="check" />}
    </Choice>
  );
  return (
    <>
      {marks.value.map((m) => {
        const on = now.every((x) => x.marks.includes(m.id));
        return item(m.id, <MarkIcon mark={m} />, m.name, on, () =>
          change("set_mark", { ids, mark: m.id, on: !on }),
        );
      })}
      <hr />
      {item("later", <Icon small name="bookmark" />, tr("scope.read_later"), later, () =>
        change("set_read_later", { ids, on: !later }),
      )}
      <hr />
      <Choice
        class="muted"
        onClick={() => {
          close();
          modal.value = { type: "marks" };
        }}
      >
        {tr("mark.edit")}
      </Choice>
    </>
  );
}
