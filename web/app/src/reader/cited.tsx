// 引用文献を押したときに出す、文献情報。本文は動かさない。

import { useSignal } from "@preact/signals";
import { useEffect } from "preact/hooks";
import { type Cited, type Reference, run } from "../api";
import { AbstractTitle, authorNames, journalLine } from "../detail";
import { tr } from "../i18n";
import { abstractOriginal, openPaper, showInList } from "../state";
import { saveAbstract } from "../translate";
import { Button, MenuAt } from "../ui";
import type { Reader } from "./reader";

export function CitedPopup({
  reader,
  reference: r,
  x,
  y,
  close,
}: {
  reader: Reader;
  reference: Reference;
  x: number;
  y: number;
  close: () => void;
}) {
  const found = useSignal<Cited | undefined>(reader.cited.get(r));
  const error = useSignal<string | null>(null);
  const show = (c: Cited) => {
    reader.cited.set(r, c);
    found.value = c;
  };
  useEffect(() => {
    const before = found.value;
    run("cited", { text: r.text, known: before?.biblio }).then(
      (c) => show({ ...c, abstract_ja: c.abstract_ja ?? before?.abstract_ja ?? null }),
      (e: Error) => (error.value = e.message),
    );
  }, []);
  const c = found.value;
  const b = c?.biblio;
  const browse = () => {
    window.open(c?.url ?? r.search_url, "_blank", "noopener");
  };
  const open = (id: string) => {
    close();
    void (c?.has_pdf ? openPaper(id) : showInList(id));
  };
  return (
    <MenuAt x={x} y={y} close={close} class="cited">
      <div class={b?.title ? "cited-title" : undefined}>{b?.title || r.text}</div>
      {b ? (
        <>
          <div class="three-lines">{authorNames(b)}</div>
          <div class="muted">
            {journalLine(b)}
            {b.issued && ` (${b.issued.year})`}
          </div>
          {b.abstract && (
            <>
              <AbstractTitle
                source={b.abstract}
                translated={c.abstract_ja}
                onText={async (text) => {
                  // 取り込んでいない論文の訳文は、保存する場所がない
                  if (c.paper) await saveAbstract(c.paper, b.abstract!, text);
                  show({ ...c, abstract_ja: text });
                }}
              />
              <div class="cited-abstract">
                {(!abstractOriginal.value && c.abstract_ja) || b.abstract}
              </div>
            </>
          )}
        </>
      ) : (
        <div class="muted">{error.value ?? tr(c ? "reader.cited_none" : "reader.cited_loading")}</div>
      )}
      <div class="buttons">
        <Button kind={c?.paper ? "quiet" : "outlined"} onClick={browse}>
          {tr(c?.url ? "reader.open_in_browser" : "reader.search_scholar")}
        </Button>
        {c?.paper && (
          <Button kind="primary" onClick={() => open(c.paper!)}>
            {tr("reader.open_in_app")}
          </Button>
        )}
      </div>
    </MenuAt>
  );
}
