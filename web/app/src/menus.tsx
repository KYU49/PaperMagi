// 押した位置に開くメニュー。

import type { Id, LabelSort } from "./api";
import { inArtifact } from "./artifact";
import { tr } from "./i18n";
import {
  change,
  chooseFolder,
  chosen,
  detail,
  labels,
  labelSort,
  libraryName,
  makeMain,
  marks,
  MAX_OPEN,
  menu,
  modal,
  openLibrary,
  openPapers,
  otherDrive,
  readFolder,
  restoreSelected,
  rows,
  scope,
  sortLabels,
  supported,
  toTrash,
  writeZip,
  type Menu,
} from "./state";
import { renameLabel } from "./sidebar";
import { CheckItem, Choice, Icon, MarkIcon, MenuAt } from "./ui";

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

const LABEL_SORTS: [LabelSort, string][] = [
  ["name", "label.sort_name"],
  ["last_read", "label.sort_read"],
  ["last_edited", "label.sort_edited"],
  ["last_added", "label.sort_added"],
  ["manual", "label.sort_manual"],
];

/** 選んでいる論文への操作。 */
function PaperItems({ at: { x, y } }: { at: { x: number; y: number } }) {
  const ids = chosen.value;
  const n = ids.length;
  const s = scope.value;
  if (s.type === "trash") {
    return (
      <>
        <Item text={tr("list.restore")} run={() => void restoreSelected()} />
        <Item text={tr("list.purge")} run={() => (modal.value = { type: "purge", ids })} />
      </>
    );
  }
  const pdfs = rows.value.filter((r) => r.has_pdf && ids.includes(r.id)).map((r) => r.id);
  const label = s.type === "label" && labels.value.find((l) => l.id === s.value);
  return (
    <>
      {pdfs.length > 0 && pdfs.length <= MAX_OPEN && (
        <Item
          text={pdfs.length > 1 ? tr("list.open", { n: pdfs.length }) : tr("paper.open")}
          run={() => void openPapers(pdfs)}
        />
      )}
      <Item text={tr("mark.change")} run={() => (menu.value = { type: "marks", ids, x, y })} />
      <Item text={tr("cite.title")} run={() => (modal.value = { type: "cite", ids })} />
      <hr />
      {label && (
        <Item
          text={tr("label.leave", { name: label.name })}
          run={() => (modal.value = { type: "remove_label", papers: ids, label, below: true })}
        />
      )}
      <Item
        text={n > 1 ? tr("list.to_trash", { n }) : tr("paper.trash_file")}
        run={() => void toTrash(ids)}
      />
    </>
  );
}

function items(m: Menu) {
  switch (m.type) {
    case "marks":
      return <MarkItems ids={m.ids} />;
    case "papers":
      return <PaperItems at={m} />;
    case "label_sort":
      return LABEL_SORTS.map(([sort, name]) => (
        <CheckItem
          key={sort}
          name={tr(name)}
          on={labelSort.value === sort}
          onClick={() => {
            close();
            sortLabels(sort);
          }}
        />
      ));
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
  return (
    <>
      {marks.value.map((m) => {
        const on = now.every((x) => x.marks.includes(m.id));
        return (
          <CheckItem
            key={m.id}
            symbol={<MarkIcon mark={m} />}
            name={m.name}
            on={on}
            onClick={() => void change("set_mark", { ids, mark: m.id, on: !on })}
          />
        );
      })}
      <hr />
      <CheckItem
        symbol={<Icon small name="bookmark" />}
        name={tr("scope.read_later")}
        on={later}
        onClick={() => void change("set_read_later", { ids, on: !later })}
      />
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
