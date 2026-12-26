// 引用のコピーと、文献ファイルへの書き出し。

import { signal } from "@preact/signals";
import { useEffect, useRef, useState } from "preact/hooks";
import { api, run, type Citation, type Copyable, type Id, type Style } from "./api";
import { tr } from "./i18n";
import {
  attempt,
  chooseStyle,
  citationStyle,
  copy,
  fail,
  modal,
  reason,
  saveText,
  say,
} from "./state";
import { Button, Choice, Dialog, FieldTitle, Switch } from "./ui";

const FORMATS = ["BibTeX", "RIS", "CSL-JSON"];

/** Markdownの形でコピーするか。開き直しても、選んだままにする。 */
const markdown = signal(false);

async function copyText(text: Copyable) {
  await (markdown.value ? copy(text.markdown.trimEnd()) : copy(text.plain, text.html));
  say(tr("cite.copied"));
}

async function saveAs(ids: Id[], format: string) {
  await attempt(async () => {
    const { text, extension } = await run("export", { ids, format });
    const path = await saveText(`references.${extension}`, text);
    if (path) say(tr("cite.exported", { path }));
  });
}

export function Cite({ ids }: { ids: Id[] }) {
  const [styles, setStyles] = useState<Style[]>([]);
  const [retracted, setRetracted] = useState(false);
  const [result, setResult] = useState<Citation | { error: string } | null>(null);
  const file = useRef<HTMLInputElement>(null);
  const style = citationStyle.value;

  useEffect(() => void run("styles", {}).then(setStyles, fail), []);
  useEffect(() => {
    const read = ids.map((id) => run("paper", { id }));
    Promise.all(read).then((all) => setRetracted(all.some((p) => p.paper.biblio.retraction)), fail);
  }, [ids]);
  useEffect(() => {
    // 待つ間に別の書式を選んだときは、古い結果を捨てる
    let current = true;
    setResult(null);
    run("cite", { ids, style }).then(
      (r) => current && setResult(r),
      (e) => current && setResult({ error: reason(e) }),
    );
    return () => void (current = false);
  }, [ids, style]);

  const addStyle = async (f: File | undefined) => {
    if (!f) return;
    await attempt(async () => {
      const added = await api.addStyle(await f.arrayBuffer());
      setStyles(await run("styles", {}));
      chooseStyle(added.id);
      say(tr("cite.style_added", { name: added.title }));
    });
  };

  const ready = result && "numeric" in result ? result : null;
  const numeric = ready?.numeric ?? true;
  return (
    <Dialog
      title={tr("cite.title")}
      width={900}
      close={() => (modal.value = null)}
      cancel={() => (modal.value = null)}
    >
      <div class="cite">
        <div class="cite-styles">
          <div class="grow scroll">
            {styles.map((s) => (
              <Choice key={s.id} on={s.id === style} title={s.title} onClick={() => chooseStyle(s.id)}>
                <span class="truncate">{s.title}</span>
              </Choice>
            ))}
          </div>
          <div>
            <Button onClick={() => file.current?.click()}>{tr("cite.add_style")}</Button>
            <input
              ref={file}
              type="file"
              accept=".csl"
              hidden
              onChange={(e) => {
                void addStyle(e.currentTarget.files?.[0]);
                e.currentTarget.value = "";
              }}
            />
          </div>
        </div>
        <div class="grow scroll cite-preview">
          {retracted && <div class="danger">{tr("retraction.cite")}</div>}
          {!result && <div class="muted">{tr("common.working")}</div>}
          {result && "error" in result && <div class="danger">{result.error}</div>}
          {ready && (
            <>
              <FieldTitle>{numeric ? tr("cite.number") : tr("cite.author_year")}</FieldTitle>
              {/* HTMLはcoreが作ったもので、書誌情報の中の記号は置き換えてある */}
              <div class="citation" dangerouslySetInnerHTML={{ __html: ready.citation.html }} />
              <FieldTitle>{tr("cite.references")}</FieldTitle>
              <div dangerouslySetInnerHTML={{ __html: ready.references.html }} />
            </>
          )}
        </div>
      </div>
      <div class="buttons">
        <span class="muted">{tr("cite.export")}</span>
        {FORMATS.map((f) => (
          <Button key={f} onClick={() => void saveAs(ids, f)}>
            {f}
          </Button>
        ))}
        <div class="grow" />
        <Switch
          label={tr("cite.rich")}
          on={!markdown.value}
          onClick={() => (markdown.value = false)}
        />
        <Switch
          label={tr("cite.markdown")}
          on={markdown.value}
          onClick={() => (markdown.value = true)}
        />
        <Button disabled={!ready} onClick={() => ready && copyText(ready.citation)}>
          {numeric ? tr("cite.copy_number") : tr("cite.copy_author_year")}
        </Button>
        <Button
          kind="primary"
          disabled={!ready}
          onClick={() => ready && copyText(ready.references)}
        >
          {tr("note.copy")}
        </Button>
      </div>
    </Dialog>
  );
}
