import { parse } from "smol-toml";
import { defineConfig, type Plugin } from "vite";

/** デスクトップ版と同じ文言（`locales/*.toml`）を読み込む。 */
const toml: Plugin = {
  name: "toml",
  transform(code, id) {
    if (id.endsWith(".toml")) return { code: `export default ${JSON.stringify(parse(code))}`, map: null };
  },
};

/** 対応するブラウザは全てwoff2を読めるので、古い形式のフォントは入れない。 */
const fonts: Plugin = {
  name: "fonts",
  enforce: "pre",
  transform(code, id) {
    if (!id.includes("@fontsource")) return;
    return { code: code.replace(/,\s*url\([^)]*\.woff\)\s*format\([^)]*\)/g, ""), map: null };
  },
};

/** 配布用のページでは、このサイト以外のスクリプトを動かさない。 */
const policy = [
  "default-src 'self'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self' data:",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
].join("; ");

const csp: Plugin = {
  name: "csp",
  // Artifactでは、Claudeの側が別に制限をかける
  apply: (_, { command, mode }) => command === "build" && mode !== "artifact",
  transformIndexHtml: () => [
    {
      tag: "meta",
      attrs: { "http-equiv": "Content-Security-Policy", content: policy },
      injectTo: "head-prepend",
    },
  ],
};

/** Artifactの一覧や検索で使われる説明。 */
const about =
  "論文のPDFを整理して読むアプリ。PDFやBibTeXを追加し、ラベルやマークで分け、検索し、" +
  "本文にハイライトとメモを付け、引用文献の一覧を作る。左に分類、中央に論文の一覧、右に詳細を置いた、" +
  "白い画面の文献管理ソフト。論文はブラウザの中に保存される。";

const artifact: Plugin = {
  name: "artifact",
  apply: (_, { command, mode }) => command === "build" && mode === "artifact",
  enforce: "pre",
  // フォントは300個以上に分かれているので、同じものをGoogle Fontsから読む
  transform: (_, id) => (/@fontsource.*\.css/.test(id) ? { code: "", map: null } : undefined),
  transformIndexHtml: () => [
    { tag: "meta", attrs: { name: "claude:search", content: about }, injectTo: "head" },
    {
      tag: "link",
      attrs: {
        rel: "stylesheet",
        href: "https://fonts.googleapis.com/css2?family=Zen+Kaku+Gothic+New:wght@400;500;700&display=swap",
      },
      injectTo: "head",
    },
  ],
};

export default defineConfig({
  // どの場所に置いても動くようにする
  base: "./",
  plugins: [toml, fonts, csp, artifact],
  worker: { format: "es" },
  build: { target: "es2023", chunkSizeWarningLimit: 1500 },
  server: { host: "127.0.0.1", port: 5180, strictPort: true, fs: { allow: ["../.."] } },
});
