// 明るい配色と暗い配色。色は `styles.css` の先頭にある。

import { effect, signal } from "@preact/signals";
import { save, stored } from "./config";

export type Theme = "light" | "dark";

/** 選んだ配色。`null` はOSに合わせる。 */
export const chosenTheme = signal<Theme | null>(stored.theme ?? null);

const dark = matchMedia("(prefers-color-scheme: dark)");
const system = signal(dark.matches);
dark.addEventListener("change", (e) => (system.value = e.matches));

effect(() => {
  document.documentElement.dataset.theme =
    chosenTheme.value ?? (system.value ? "dark" : "light");
});

export function chooseTheme(theme: Theme | null) {
  chosenTheme.value = theme;
  save({ theme: theme ?? undefined });
}
