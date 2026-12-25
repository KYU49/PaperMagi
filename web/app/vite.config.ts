import { parse } from "smol-toml";
import { defineConfig, type Plugin } from "vite";

/** デスクトップ版と同じ文言（`locales/*.toml`）を読み込む。 */
const toml: Plugin = {
  name: "toml",
  transform(code, id) {
    if (id.endsWith(".toml")) return { code: `export default ${JSON.stringify(parse(code))}`, map: null };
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
  "文献管理ソフト。論文はブラウザの中に保存される。";

const artifact: Plugin = {
  name: "artifact",
  apply: (_, { command, mode }) => command === "build" && mode === "artifact",
  enforce: "pre",
  transformIndexHtml: () => [
    { tag: "meta", attrs: { name: "claude:search", content: about }, injectTo: "head" },
  ],
};

export default defineConfig({
  // どの場所に置いても動くようにする
  base: "./",
  plugins: [toml, csp, artifact],
  worker: { format: "es" },
  build: { target: "es2023", chunkSizeWarningLimit: 1500 },
  server: { host: "127.0.0.1", port: 5180, strictPort: true, fs: { allow: ["../.."] } },
});
