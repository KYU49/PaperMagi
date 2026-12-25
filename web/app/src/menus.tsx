// 押した位置に開くメニュー。

import type { Id } from "./api";
import { inArtifact } from "./artifact";
import { tr } from "./i18n";
import {
  change,
  chooseFolder,
  detail,
  libraryName,
  makeMain,
  marks,
  menu,
  modal,
  openLibrary,
  otherDrive,
  readFolder,
  rows,
  supported,
  writeZip,
  type Menu,
} from "./state";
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
      return inArtifact ? (
        <Item text={tr("artifact.read_folder")} run={() => void readFolder()} />
      ) : (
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
    case "library": {
      if (inArtifact) {
        return (
          <>
            <Item text={tr("artifact.read_folder")} run={() => void readFolder()} />
            <Item text={tr("artifact.write_zip")} run={() => void writeZip()} />
          </>
        );
      }
      const drive = otherDrive();
      return (
        <>
          {supported && <Item text={tr("folder.other")} run={() => void chooseFolder()} />}
          {drive && (
            <Item
              text={tr("drive.open", { name: libraryName(drive) })}
              run={() => void openLibrary(drive)}
            />
          )}
          <Item text={tr("drive.connect")} run={() => (modal.value = { type: "drive" })} />
        </>
      );
    }
    case "attachment":
      return (
        <Item
          text={tr("paper.trash_file")}
          run={() => (modal.value = { type: "trash_attachment", paper: m.paper, file: m.file })}
        />
      );
    case "file":
      return (
        <>
          {m.file.role === "supporting" && (
            <Item
              text={tr("paper.make_main")}
              run={() => void makeMain(m.paper, m.file.id)}
            />
          )}
          <Item
            text={tr("paper.trash_file")}
            run={() => (modal.value = { type: "trash_file", paper: m.paper, file: m.file })}
          />
        </>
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
