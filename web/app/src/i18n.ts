// 表示する言語と文言。文言は `locales/` にあり、デスクトップ版と共通。

import { computed, signal } from "@preact/signals";
import { stored } from "./config";

type Messages = Record<string, Record<string, string>>;

const files = import.meta.glob<Messages>("../../../locales/*.toml", {
  eager: true,
  import: "default",
});
const messages: Record<string, Messages> = Object.fromEntries(
  Object.entries(files).map(([path, m]) => [path.replace(/^.*\/|\.toml$/g, ""), m]),
);

/** 選べる言語と、その言語での名前。 */
export const languages = Object.entries(messages).map(([id, m]) => ({ id, name: m.language.name }));

/** 設定した言語。`null` はブラウザに合わせる。 */
export const chosenLanguage = signal<string | null>(stored.language ?? null);

export const language = computed(() => {
  const chosen = chosenLanguage.value;
  if (chosen && messages[chosen]) return chosen;
  const own = navigator.language.toLowerCase();
  if (own.startsWith("ja")) return "ja";
  if (own.startsWith("ko")) return "ko";
  // 繁体字の地域では、簡体字より英語のほうが読みやすいことが多い
  if (own.startsWith("zh") && !/hant|tw|hk|mo/.test(own)) return "zh-CN";
  return "en";
});

/** 画面に出す文言。`key` は「区分.名前」。 */
export function tr(key: string, values: Record<string, unknown> = {}): string {
  const [section, name] = key.split(".");
  const text = messages[language.value]?.[section]?.[name] ?? messages.en[section]?.[name] ?? key;
  return text.replace(/%\{(\w+)\}/g, (_, k: string) => String(values[k] ?? ""));
}

/** 今日なら、時刻も出す。 */
export function shortTime(at: string | null | undefined): string {
  const d = new Date(at ?? "");
  if (d.toDateString() !== new Date().toDateString()) return shortDate(at);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${tr("date.today")} ${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** 一覧に出す短い日付。 */
export function shortDate(at: string | null | undefined): string {
  const d = new Date(at ?? "");
  if (Number.isNaN(d.getTime())) return "";
  const now = new Date();
  if (d.toDateString() === now.toDateString()) return tr("date.today");
  const same = d.getFullYear() === now.getFullYear();
  return (same ? tr("date.this_year") : tr("date.other_year"))
    .replace("%Y", String(d.getFullYear()))
    .replace("%-m", String(d.getMonth() + 1))
    .replace("%-d", String(d.getDate()));
}
