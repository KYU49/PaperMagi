// 論文全体のメモの入力欄。保存のボタンはなく、書くと自動で保存する。

import { useEffect, useRef, useState } from "preact/hooks";
import { run, type Id } from "./api";
import { tr } from "./i18n";
import { detail, fail } from "./state";
import { FieldTitle } from "./ui";

/** 入力が止まってから保存するまでの時間。 */
const DELAY = 1500;

/** `key` に論文の番号を付けて使う。論文が変わるときに、書きかけの文章を保存する。 */
export function Memo({ id, text }: { id: Id; text: string }) {
  const [value, setValue] = useState(text);
  const state = useRef({ value: text, saved: text, timer: 0 }).current;

  const save = () => {
    clearTimeout(state.timer);
    const next = state.value.trim();
    if (next === state.saved) return;
    const before = state.saved;
    state.saved = next;
    // 同じ欄は、注釈の横と書誌情報の両方にある
    const d = detail.value;
    if (d?.paper.id === id) {
      detail.value = { ...d, paper: { ...d.paper, memo: { ...d.paper.memo, text: next } } };
    }
    run("set_memo", { id, text: next }).catch((e) => {
      state.saved = before;
      fail(e);
    });
  };
  useEffect(() => save, []);
  // 他の端末での変更。書きかけの文章は置き換えない
  useEffect(() => {
    if (text === state.saved || state.value.trim() !== state.saved) return;
    state.saved = state.value = text;
    setValue(text);
  }, [text]);
  return (
    <>
      <FieldTitle>{tr("paper.memo")}</FieldTitle>
      <textarea
        rows={2}
        value={value}
        onInput={(e) => {
          state.value = e.currentTarget.value;
          setValue(state.value);
          clearTimeout(state.timer);
          state.timer = window.setTimeout(save, DELAY);
        }}
        onBlur={save}
      />
    </>
  );
}
