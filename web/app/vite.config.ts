import { parse } from "smol-toml";
import { readFile } from "node:fs/promises";
import { defineConfig, transformWithOxc, type Plugin } from "vite";

/** デスクトップ版と同じ文言（`locales/*.toml`）を読み込む。 */
const toml: Plugin = {
  name: "toml",
  transform(code, id) {
    if (id.endsWith(".toml")) return { code: `export default ${JSON.stringify(parse(code))}`, map: null };
  },
};

/** Cloudflareの画面に貼り付けるための、Workerのコード（型を除いたJavaScript）。 */
const proxy: Plugin = {
  name: "oauth-proxy",
  resolveId: (id) => (id === "virtual:oauth-proxy" ? `\0${id}` : undefined),
  async load(id) {
    if (id !== "\0virtual:oauth-proxy") return;
    const file = new URL("../../workers/oauth-proxy/src/index.ts", import.meta.url);
    const { code } = await transformWithOxc(await readFile(file, "utf8"), "index.ts");
    return `export default ${JSON.stringify(code)}`;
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
  apply: "build",
  transformIndexHtml: () => [
    {
      tag: "meta",
      attrs: { "http-equiv": "Content-Security-Policy", content: policy },
      injectTo: "head-prepend",
    },
  ],
};

export default defineConfig({
  // どの場所に置いても動くようにする
  base: "./",
  plugins: [toml, proxy, fonts, csp],
  worker: { format: "es" },
  build: { target: "es2023", chunkSizeWarningLimit: 1500 },
  server: { host: "127.0.0.1", port: 5180, strictPort: true, fs: { allow: ["../.."] } },
});
