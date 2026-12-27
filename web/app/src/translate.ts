// ブラウザに内蔵された翻訳（Translator API）。端末の中で訳すので、論文は外に送られない。
//
// 速いが、専門用語の訳は粗い。訳文には仮のものと記録し、デスクトップ版で開いたときに訳し直す。

import { computed, effect, signal, untracked } from "@preact/signals";
import { type Id, run, type Row } from "./api";
import { save, stored } from "./config";
import { tr } from "./i18n";
import { fail, folder, refresh, rows, scope, titlesTranslated } from "./state";

const PAIR = { sourceLanguage: "en", targetLanguage: "ja" };
/** 一度に保存する題名の数。1件ずつ保存すると、ディスクと同期の負担が大きい。 */
const TITLES_AT_ONCE = 100;

const availability = signal<TranslatorAvailability>("unavailable");
/** このブラウザで翻訳できるか。 */
export const canTranslate = computed(() => availability.value !== "unavailable");
/** 初めて使うときに、ブラウザが翻訳のデータをダウンロードした割合（0〜1）。 */
export const preparing = signal<number | null>(null);

if ("Translator" in self) {
  Translator.availability(PAIR).then(
    (a) => (availability.value = a),
    () => {},
  );
}

/** 訳せる文か。日本語と中国語の文は除く。 */
export const isEnglish = (text: string) =>
  /[A-Za-z]/.test(text) && !/[\u3041-\u30ff\u4e00-\u9fff]/.test(text);

let made: Promise<Translator> | null = null;

async function create() {
  if (availability.value !== "available") preparing.value = 0;
  try {
    const t = await Translator.create({
      ...PAIR,
      monitor(m) {
        m.addEventListener("downloadprogress", (e) => {
          if (preparing.value !== null) preparing.value = e.loaded;
        });
      },
    });
    availability.value = "available";
    return t;
  } catch (e) {
    made = null;
    console.error(e);
    throw new Error(tr("translate.failed"));
  } finally {
    preparing.value = null;
  }
}

/** 翻訳の用意をする。初めて使うときは、押したときの処理の中で呼ぶ。 */
export const translator = () => (made ??= create());

/** 題名か抄録を訳す。 */
export async function translateText(source: string): Promise<string> {
  const t = await translator();
  const lines = [];
  for (const line of source.split("\n").map((l) => l.trim())) {
    if (line) lines.push((await t.translate(line)).trim());
  }
  if (lines.length === 0 || lines.includes("")) throw new Error(tr("translate.failed"));
  return lines.join("\n");
}

export const saveAbstract = (id: Id, source: string, text: string) =>
  run("save_translated", { field: "abstract", items: [{ id, source, text }] });

// ---- 論文リストの題名 ----

/** 訳している題名の、終わった数と全部の数。 */
export const titlesProgress = signal<{ i: number; n: number } | null>(null);
/** 論文リストの題名を訳すように頼んだか。 */
const wanted = signal(stored.translateTitles ?? false);
/** 一度訳した題名。訳せなかったものを、何度も訳し直さないようにする。 */
const asked = new Set<string>();

const key = (r: Row) => `${r.id}\n${r.title}`;
export const untranslated = (r: Row) => !r.title_ja && isEnglish(r.title);

function want(on: boolean) {
  wanted.value = on;
  save({ translateTitles: on });
}

/** 論文リストの題名を、訳文と原文で切り替える。 */
export function showTitles(on: boolean) {
  titlesTranslated.value = on;
  if (!on || !canTranslate.value) return;
  asked.clear();
  want(true);
  void translateTitles();
}

async function translateTitles() {
  if (titlesProgress.value) return;
  const opened = folder.value;
  const going = () => titlesTranslated.value && folder.value === opened;
  const left = () => rows.value.filter((r) => untranslated(r) && !asked.has(key(r)));
  if (left().length === 0) return;
  let i = 0;
  titlesProgress.value = { i, n: left().length };
  try {
    await translator();
    while (going() && left().length > 0) {
      const items = [];
      const n = i + left().length;
      for (const r of left().slice(0, TITLES_AT_ONCE)) {
        asked.add(key(r));
        // 訳せなかったものは、原文のままにする
        const text = await translateText(r.title).catch(() => "");
        if (text) items.push({ id: r.id, source: r.title, text });
        titlesProgress.value = { i: ++i, n };
      }
      if (folder.value !== opened) return;
      await run("save_translated", { field: "title", items });
      await refresh();
    }
  } catch (e) {
    want(false);
    fail(e);
  } finally {
    titlesProgress.value = null;
  }
}

/** 題名を訳すように頼んだ後は、一覧に増えた論文の題名も訳す。始めに1回だけ呼ぶ。 */
export const watchTitles = () =>
  effect(() => {
    const ready = wanted.value && titlesTranslated.value && availability.value === "available";
    if (ready && scope.value.type !== "trash" && rows.value.length > 0) {
      untracked(() => void translateTitles());
    }
  });
