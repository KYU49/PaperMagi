// 画面の中央に出すダイアログ。引用だけは `cite.tsx` にある。

import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { run, type Duplicate, type Fillable, type Form, type Id, type MarkRow } from "./api";
import { inArtifact } from "./artifact";
import { Cite } from "./cite";
import { save } from "./config";
import { chosenLanguage, languages, tr } from "./i18n";
import { COLORS, SHAPES } from "./icons";
import { Merge } from "./merge";
import { deleteLabel } from "./sidebar";
import { chooseTheme, chosenTheme } from "./theme";
import { DriveWizard, exportDriveSettings } from "./wizard";
import {
  attempt,
  change,
  counts,
  detail,
  fail,
  folder,
  marks,
  modal,
  readFolder,
  reason,
  reload,
  reportAdded,
  say,
  selected,
  signOutDrive,
  tabs,
  trashFile,
  writeZip,
  type Library,
  type SettingsForm,
} from "./state";
import { fileName } from "./detail";
import {
  Button,
  Choice,
  Confirm,
  cx,
  Dialog,
  FieldTitle,
  IconButton,
  MarkIcon,
  Swatch,
  Switch,
  TextField,
} from "./ui";

const close = () => (modal.value = null);

export function Modals() {
  const m = modal.value;
  if (!m) return null;
  switch (m.type) {
    case "duplicates":
      return <Duplicates key={m.list[0].token} list={m.list} fillable={m.fillable} />;
    case "references":
      return <References list={m.list} />;
    case "identifiers":
      return <Identifiers />;
    case "links":
      return (
        <Dialog title={tr("pdf.links_title")} close={close} cancel={close}>
          <div>{tr("pdf.links_body")}</div>
          <div class="open-links">
            {m.links.map((l) => (
              <a key={l.url} class="truncate" href={l.url} target="_blank" rel="noreferrer">
                {l.title}
              </a>
            ))}
          </div>
        </Dialog>
      );
    case "problems":
      return (
        <Dialog title={tr("import.problems_title")} close={close} cancel={close}>
          <div class="problems">
            {m.list.map((p, i) => (
              <div key={i}>{p}</div>
            ))}
          </div>
        </Dialog>
      );
    case "merge":
      return <Merge ids={m.ids} />;
    case "cite":
      return <Cite ids={m.ids} />;
    case "edit":
      return <Editor id={m.id} />;
    case "marks":
      return <MarkEditor />;
    case "drive":
      return <DriveWizard />;
    case "settings":
      return <Settings form={m.form} />;
    case "purge":
      return (
        <Confirm
          title={tr("purge.title", { n: m.ids.length })}
          body={tr("purge.body")}
          ok={tr("list.purge")}
          danger
          close={close}
          run={() => {
            selected.value = [];
            void change("purge", { ids: m.ids });
          }}
        />
      );
    case "remove_label":
      return (
        <Confirm
          title={tr("label.remove_title", { name: m.label.path.replaceAll("/", " / ") })}
          body={m.below && m.label.descendants.length > 0 && tr("label.remove_children")}
          ok={tr("label.remove")}
          close={close}
          run={() =>
            void (m.below
              ? change("leave_label", { ids: m.papers, label: m.label.id })
              : change("remove_label", { id: m.papers[0], label: m.label.id }))
          }
        />
      );
    case "delete_label": {
      const n = m.label.descendants.length;
      return (
        <Confirm
          title={tr("label.delete_title", { name: m.label.path.replaceAll("/", " / ") })}
          body={n ? tr("label.delete_children", { n }) : tr("label.delete_body")}
          ok={tr("label.delete")}
          danger
          close={close}
          run={() => void deleteLabel(m.label)}
        />
      );
    }
    case "trash_file":
    case "trash_attachment":
      return (
        <Confirm
          title={tr(m.type === "trash_file" ? "paper.trash_title" : "paper.trash_other_title")}
          body={
            <>
              {fileName(m.file.path)}
              <br />
              {tr("web.trash_days", { n: folder.value?.type === "drive" ? 30 : 7 })}
            </>
          }
          ok={tr("paper.trash_file")}
          danger
          close={close}
          run={() =>
            m.type === "trash_file"
              ? void trashFile(m.paper, m.file.id)
              : void change("delete_attachment", { id: m.paper, file: m.file.id })
          }
        />
      );
    case "delete_waiting":
      return (
        <Confirm
          title={tr("note.delete_title")}
          ok={tr("note.delete")}
          danger
          close={close}
          run={() => void change("delete_waiting", { id: m.paper, note: m.note })}
        />
      );
    case "delete_note":
      return (
        <Confirm
          title={tr("note.delete_title")}
          ok={tr("note.delete")}
          danger
          close={close}
          run={() => m.reader.delete(m.id)}
        />
      );
  }
}

// ---- 取り込み ----

function Duplicates({ list, fillable }: { list: Duplicate[]; fillable: Fillable[] }) {
  const d = list[0];
  const [busy, setBusy] = useState(false);
  const resolve = async (choice: { type: "new" | "skip" } | { type: "merge"; paper: Id }) => {
    setBusy(true);
    await attempt(async () => {
      const added = await run("resolve_duplicate", { token: d.token, choice });
      if (!added) say(tr("duplicate.same_pdf"));
    });
    const rest = list.slice(1);
    if (rest.length) modal.value = { type: "duplicates", list: rest, fillable };
    else if (fillable.length) modal.value = { type: "references", list: fillable };
    else close();
    await reload();
  };
  return (
    <Dialog title={tr("duplicate.title")}>
      <div>{tr("duplicate.incoming", { file: d.file })}</div>
      <div>{tr("duplicate.existing", { title: d.title })}</div>
      {d.in_trash && <div>{tr("duplicate.in_trash")}</div>}
      {list.length > 1 && <div class="muted">{tr("duplicate.remaining", { n: list.length })}</div>}
      <div class="buttons">
        {/* 本文のPDFがまだなければ、本文として追加される */}
        <Button disabled={busy} onClick={() => resolve({ type: "merge", paper: d.paper })}>
          {d.has_main ? tr("duplicate.attach") : tr("duplicate.attach_main")}
        </Button>
        <Button disabled={busy} onClick={() => resolve({ type: "new" })}>
          {tr("duplicate.new")}
        </Button>
        <Button kind="primary" disabled={busy} onClick={() => resolve({ type: "skip" })}>
          {tr("duplicate.skip")}
        </Button>
      </div>
    </Dialog>
  );
}

/** 登録済みの論文に、足りない情報を足すかどうか。 */
function References({ list }: { list: Fillable[] }) {
  /** 並べる論文の数。残りは数だけを出す。 */
  const SHOWN = 6;
  const items = list.flatMap((f) => f.items);
  const finish = async (fill: boolean) => {
    close();
    await attempt(async () => {
      let n = 0;
      for (const { token } of list) n += await run("fill_references", { token, fill });
      if (fill) say(tr("references.done", { n }));
    });
    if (fill) await reload();
  };
  return (
    <Dialog title={tr("references.add_title")} cancel={() => void finish(false)}>
      <div>{tr("references.add_body")}</div>
      <div class="column">
        {items.slice(0, SHOWN).map((i, n) => (
          <div key={n}>{tr("references.add_item", i)}</div>
        ))}
        {items.length > SHOWN && (
          <div class="muted">{tr("references.more", { n: items.length - SHOWN })}</div>
        )}
      </div>
      <div class="buttons">
        <Button onClick={() => finish(false)}>{tr("references.skip")}</Button>
        <Button kind="primary" onClick={() => finish(true)}>
          {tr("references.add")}
        </Button>
      </div>
    </Dialog>
  );
}

function Identifiers() {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => ref.current?.focus(), []);
  const add = async () => {
    const text = ref.current!.value;
    if (!text.trim()) return;
    close();
    say(tr("import.fetching"));
    await attempt(async () => reportAdded(await run("add_identifiers", { text })));
    await reload();
  };
  return (
    <Dialog title={tr("import.identifier")} close={close}>
      <textarea
        ref={ref}
        class="identifiers"
        placeholder={`${tr("import.identifier_placeholder")}\n${tr("import.example")}`}
      />
      <div class="buttons">
        <Button kind="primary" onClick={add}>
          {tr("common.add")}
        </Button>
      </div>
    </Dialog>
  );
}

// ---- 書誌情報の編集 ----

const types = () => [
  ["article-journal", tr("edit.type_journal")],
  ["article", tr("edit.type_preprint")],
  ["paper-conference", tr("edit.type_conference")],
  ["chapter", tr("edit.type_chapter")],
  ["book", tr("edit.type_book")],
  ["thesis", tr("edit.type_thesis")],
];

function Editor({ id }: { id: Id }) {
  const [form, setForm] = useState<Form | null>(null);
  const [message, setMessage] = useState("");
  useEffect(() => {
    run("form", { id }).then(setForm, (e) => {
      close();
      fail(e);
    });
  }, [id]);
  if (!form) return null;
  const set = (key: keyof Form) => (value: string) => setForm({ ...form, [key]: value });
  const field = (key: keyof Form, label: string) => (
    <label class="field">
      <span>{label}</span>
      <TextField value={form[key]} onText={set(key)} />
    </label>
  );
  const area = (key: keyof Form, label: string) => (
    <label class="field">
      <span>{label}</span>
      <textarea value={form[key]} onInput={(e) => set(key)(e.currentTarget.value)} />
    </label>
  );
  const autofill = async (pmid: boolean) => {
    setMessage(tr("import.fetching"));
    try {
      setForm(await run("fetch_form", { form, pmid }));
      setMessage("");
    } catch (e) {
      setMessage(reason(e));
    }
  };
  // 番号が入っているときだけ、自動入力のアイコンを出す
  const identifier = (key: "doi" | "pmid", name: string) => (
    <label class="field">
      <span>{name}</span>
      <TextField
        value={form[key]}
        onText={set(key)}
        suffix={
          // Artifactの中では、書誌情報を取りに行けない
          !inArtifact && form[key].trim() && (
            <IconButton
              icon="search"
              small
              tip={tr("edit.autofill", { name })}
              onClick={() => autofill(key === "pmid")}
            />
          )
        }
      />
    </label>
  );
  const submit = async () => {
    try {
      await run("save_form", { id, form });
    } catch (e) {
      // 直す必要があるときは、画面を開いたままにする
      return setMessage(reason(e));
    }
    close();
    const tab = tabs.value.find((t) => t.paper === id);
    if (tab) tab.title.value = form.title.trim();
    await reload();
  };
  return (
    <Dialog title={tr("edit.title")} width={720} close={close}>
      <div class="fields">
        <div class="wrap">
          {types().map(([type, name]) => (
            <Switch
              key={type}
              label={name}
              on={form.csl_type === type}
              onClick={() => set("csl_type")(type)}
            />
          ))}
        </div>
        {area("title", tr("column.title"))}
        {area("authors", tr("edit.authors"))}
        <div class="field-row">
          {field("container_title", tr("column.journal"))}
          {field("container_title_short", tr("field.journal_short"))}
        </div>
        <div class="field-row">
          {field("issued", tr("edit.issued"))}
          {field("volume", tr("edit.volume"))}
          {field("issue", tr("edit.issue"))}
          {field("page", tr("edit.page"))}
        </div>
        <div class="field-row">
          {identifier("doi", "DOI")}
          {identifier("pmid", "PMID")}
          {field("publisher", tr("edit.publisher"))}
        </div>
        {area("abstract_text", tr("paper.abstract"))}
        {field("keywords", tr("paper.keywords"))}
      </div>
      {message && <div>{message}</div>}
      <div class="buttons">
        <Button kind="primary" onClick={submit}>
          {tr("common.save")}
        </Button>
      </div>
    </Dialog>
  );
}

// ---- マークの編集 ----

/** `original` は開いたときの名前。変えていなければ、言語に合わせて変わる名前のままにする。 */
type EditedMark = Omit<MarkRow, "name"> & { name: string; original: string };

function MarkEditor() {
  const [list, setList] = useState<EditedMark[]>(() =>
    marks.value.map((m) => ({ ...m, original: m.name, deleted: false })),
  );
  const [picking, setPicking] = useState<number | null>(null);
  const edit = (i: number, change: Partial<EditedMark>) =>
    setList(list.map((m, n) => (n === i ? { ...m, ...change } : m)));
  const add = () => {
    // まだ使っていない形と色を選ぶ
    const n = list.filter((m) => !m.deleted).length;
    setPicking(list.length);
    setList([
      ...list,
      {
        id: null,
        name: tr("mark.new"),
        original: "",
        shape: SHAPES[n % SHAPES.length],
        color: COLORS[n % COLORS.length],
        deleted: false,
      },
    ]);
  };
  const submit = () => {
    close();
    const rows = list.map(({ original, ...m }) => {
      const name = m.name.trim();
      // 空にされたら、元の名前のままにする
      return { ...m, name: name && name !== original ? name : null };
    });
    void change("update_marks", { rows });
  };
  return (
    <Dialog title={tr("mark.edit")} close={close}>
      <div class="fields">
        {list.map((m, i) => {
          if (m.deleted) return null;
          const used = m.id ? (counts.value.marks[m.id] ?? 0) : 0;
          return (
            <div key={i}>
              <div class="mark-row">
                <IconButton
                  tip={tr("mark.shape")}
                  onClick={() => setPicking(picking === i ? null : i)}
                >
                  <MarkIcon mark={m} />
                </IconButton>
                <div class="grow">
                  <TextField
                    value={m.name}
                    placeholder={tr("mark.name")}
                    onText={(name) => edit(i, { name })}
                  />
                </div>
                <span class="muted used">{used > 0 && tr("mark.used", { n: used })}</span>
                <IconButton
                  icon="trash"
                  tip={tr("mark.delete")}
                  onClick={() => edit(i, { deleted: true })}
                />
              </div>
              {picking === i && (
                <div class="mark-picker">
                  <div>
                    {SHAPES.map((shape) => (
                      <IconButton
                        key={shape}
                        class={cx("swatch", m.shape === shape && "picked")}
                        tip={tr("mark.shape")}
                        onClick={() => edit(i, { shape })}
                      >
                        <MarkIcon mark={{ shape, color: m.color }} />
                      </IconButton>
                    ))}
                  </div>
                  <div>
                    {COLORS.map((color) => (
                      <Swatch
                        key={color}
                        color={color}
                        tip={tr("mark.shape")}
                        on={m.color.toLowerCase() === color.toLowerCase()}
                        onClick={() => edit(i, { color })}
                      />
                    ))}
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div class="buttons">
        <Button onClick={add}>{tr("mark.add")}</Button>
        <div class="grow" />
        <Button kind="primary" onClick={submit}>
          {tr("common.save")}
        </Button>
      </div>
    </Dialog>
  );
}

// ---- 設定 ----

/** 書式を読みやすい言葉にする。 */
function describe(template: string): string {
  const fields = ["title_full", "title", "year", "journal_short", "journal", "author"];
  return fields.reduce(
    (s, f) => s.replaceAll(`{${f}}`, tr(`field.${f}`)),
    template.replace(/[[\]]/g, ""),
  );
}

export function Languages() {
  const choose = (id: string | null) => {
    chosenLanguage.value = id;
    save({ language: id });
  };
  return (
    <div class="wrap">
      <Switch
        label={tr("settings.language_auto")}
        on={chosenLanguage.value === null}
        onClick={() => choose(null)}
      />
      {languages.map((l) => (
        <Switch
          key={l.id}
          label={l.name}
          on={chosenLanguage.value === l.id}
          onClick={() => choose(l.id)}
        />
      ))}
    </div>
  );
}

const DriveSettingsField = ({ library }: { library: Library | null }) => (
  <>
    <FieldTitle>{tr("drive.title")}</FieldTitle>
    <div class="wrap">
      {library?.type === "drive" && (
        <>
          <Button onClick={() => void exportDriveSettings(library.settings)}>
            {tr("drive.export")}
          </Button>
          <Button onClick={() => void signOutDrive()}>{tr("drive.sign_out")}</Button>
        </>
      )}
      <Button onClick={() => (modal.value = { type: "drive" })}>{tr("drive.connect")}</Button>
    </div>
  </>
);

const THEMES = [
  [null, "settings.theme_auto"],
  ["light", "settings.theme_light"],
  ["dark", "settings.theme_dark"],
] as const;

const Themes = () => (
  <div class="wrap">
    {THEMES.map(([theme, name]) => (
      <Switch
        key={name}
        label={tr(name)}
        on={chosenTheme.value === theme}
        onClick={() => chooseTheme(theme)}
      />
    ))}
  </div>
);

function Settings({ form }: { form: SettingsForm }) {
  const library = folder.value;
  const [template, setTemplate] = useState(form.template);
  const [check, setCheck] = useState<{ error?: string; name?: string | null }>({});
  // 選んでいる論文を例にする
  const paper = detail.value?.paper.id ?? null;
  useEffect(() => {
    let current = true;
    run("check_template", { template, paper }).then((r) => current && setCheck(r), fail);
    return () => void (current = false);
  }, [template, paper]);
  const apply = async (rename: boolean) => {
    close();
    await attempt(async () => {
      const r = await run("set_template", { template, rename });
      if (!r) say(tr("settings.template_saved"));
      else if (!r.error) say(tr("settings.renamed", { n: r.done }));
      else fail(tr("settings.rename_failed", { n: r.failed, detail: r.error }));
    });
    await reload();
  };
  return (
    <Dialog title={tr("settings.title")} close={close}>
      <FieldTitle>{tr("settings.language")}</FieldTitle>
      <Languages />
      <FieldTitle>{tr("settings.theme")}</FieldTitle>
      <Themes />
      {inArtifact ? (
        <>
          <FieldTitle>{tr("artifact.library")}</FieldTitle>
          <div class="small muted">{tr("artifact.about")}</div>
          <div class="wrap">
            <Button onClick={() => void readFolder()}>{tr("artifact.read_folder")}</Button>
            <Button onClick={() => void writeZip()}>{tr("artifact.write_zip")}</Button>
          </div>
        </>
      ) : (
        <DriveSettingsField library={library} />
      )}
      <FieldTitle>{tr("settings.pdf_name")}</FieldTitle>
      <div>
        {form.presets.map((p) => (
          <Choice key={p} on={p === template} onClick={() => setTemplate(p)}>
            {describe(p)}
          </Choice>
        ))}
      </div>
      <TextField value={template} onText={setTemplate} />
      <div class={cx("small", "example", check.error ? "danger" : "muted")}>
        {check.error ?? (check.name && tr("settings.template_example", { name: check.name }))}
      </div>
      <div class="buttons">
        <Button
          disabled={Boolean(check.error) || template === form.template}
          onClick={() => apply(false)}
        >
          {tr("settings.template_new")}
        </Button>
        <Button kind="primary" disabled={Boolean(check.error)} onClick={() => apply(true)}>
          {tr("settings.template_all")}
        </Button>
      </div>
    </Dialog>
  );
}
