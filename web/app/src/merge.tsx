// 重複した論文を、1組ずつ確かめて統合する画面。

import { useEffect, useState } from "preact/hooks";
import { run, type DuplicateChoices, type DuplicateGroup, type Id } from "./api";
import { tr } from "./i18n";
import { closePapers, fail, modal, reload, say, selected } from "./state";
import { Button, cx, Dialog, IconButton } from "./ui";

const close = () => (modal.value = null);

const reasons = () => ({
  doi: tr("merge.doi"),
  pmid: tr("merge.pmid"),
  same_file: tr("merge.same_file"),
  same_content: tr("merge.same_content"),
  title: tr("merge.same_title"),
});

/** `ids` が2件以上ならその論文、そうでなければ重複していそうな組を、`ids` を含むものから順に出す。 */
export function Merge({ ids: given }: { ids: Id[] }) {
  const chosen = given.length > 1;
  /** 先頭が、今出している組。 */
  const [groups, setGroups] = useState<DuplicateGroup[]>([]);
  const [choices, setChoices] = useState<DuplicateChoices | null>(null);
  const [keep, setKeep] = useState<Id>("");
  const [busy, setBusy] = useState(false);

  const show = async (next: DuplicateGroup[]) => {
    if (next.length === 0) return close();
    const c = await run("duplicate_choices", { ids: next[0].ids });
    setGroups(next);
    setChoices(c);
    setKeep(c.keep);
  };
  /** 失敗したら、知らせて閉じる。処理の間は、もう一度押せないようにする。 */
  const attempt = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      close();
      fail(e);
    }
    setBusy(false);
  };
  useEffect(() => {
    void attempt(async () => {
      if (chosen) return show([{ ids: given, reasons: [], certain: false }]);
      const found = await run("duplicates", {});
      const i = Math.max(
        found.findIndex((g) => g.ids.some((id) => given.includes(id))),
        0,
      );
      await show([...found.slice(i), ...found.slice(0, i)]);
    });
  }, []);
  if (!choices) return null;

  const [group, ...rest] = groups;
  const certain = groups.filter((g) => g.certain);
  const step = (f: () => Promise<DuplicateGroup[]>) => () =>
    void attempt(async () => {
      try {
        await show(await f());
      } finally {
        await reload();
      }
    });
  const merge = step(async () => {
    // 開いていたPDFは、統合で中身や組み合わせが変わる
    await closePapers(group.ids);
    await run("merge", { keep, others: group.ids.filter((id) => id !== keep) });
    selected.value = [];
    return rest;
  });
  const mergeCertain = step(async () => {
    await closePapers(certain.flatMap((g) => g.ids));
    const { n, error } = await run("merge_certain", {});
    selected.value = [];
    if (error) fail(error);
    else say(tr("merge.done", { n }));
    return run("duplicates", {});
  });
  const apart = step(async () => {
    await run("keep_apart", { ids: group.ids, others: group.ids });
    return rest;
  });
  const takeOut = (id: Id) =>
    step(async () => {
      const ids = group.ids.filter((x) => x !== id);
      await run("keep_apart", { ids: [id], others: ids });
      return [{ ...group, ids }, ...rest];
    });
  return (
    <Dialog title={tr("merge.title")} width={720} close={close}>
      <div class="merge-reasons">
        <span class="grow">{tr("merge.keep")}</span>
        {group.reasons.map((r) => (
          <span key={r} class="muted">
            {reasons()[r]}
          </span>
        ))}
      </div>
      <div class="merge-papers">
        {choices.papers.map((p) => (
          <label key={p.id} class={cx("merge-paper", p.id === keep && "on")}>
            <input
              type="radio"
              name="keep"
              checked={p.id === keep}
              onChange={() => setKeep(p.id)}
            />
            <div class="grow">
              <b>{p.title}</b>
              <div class="truncate">{p.authors}</div>
              <div class="muted">{p.source}</div>
              <div class="muted merge-facts">
                {p.doi && <span>DOI {p.doi}</span>}
                {p.pdfs > 0 && <span>{tr("merge.pdfs", { n: p.pdfs })}</span>}
                {p.notes > 0 && <span>{tr("merge.notes", { n: p.notes })}</span>}
                {p.labels.map((l) => (
                  <span key={l}>{l.replaceAll("/", " / ")}</span>
                ))}
              </div>
              {p.memo && <div class="merge-memo">{p.memo}</div>}
            </div>
            {choices.papers.length > 2 && !chosen && (
              <IconButton
                icon="x"
                tip={tr("merge.apart")}
                disabled={busy}
                onClick={(e) => {
                  e.preventDefault();
                  takeOut(p.id)();
                }}
              />
            )}
          </label>
        ))}
      </div>
      <div class="buttons">
        {rest.length > 0 && (
          <span class="muted">{tr("merge.remaining", { n: groups.length })}</span>
        )}
        {certain.length > 1 && (
          <Button disabled={busy} onClick={mergeCertain}>
            {tr("merge.certain", { n: certain.length })}
          </Button>
        )}
        <div class="grow" />
        {!chosen && (
          <Button disabled={busy} onClick={apart}>
            {tr("merge.apart")}
          </Button>
        )}
        <Button kind="primary" disabled={busy} onClick={merge}>
          {tr("merge.merge")}
        </Button>
      </div>
    </Dialog>
  );
}
