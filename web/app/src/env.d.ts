declare module "*.toml" {
  const messages: Record<string, Record<string, string>>;
  export default messages;
}

interface ImportMetaEnv {
  /** 開発中だけ使う、Googleの代わりの模擬サーバー。 */
  readonly VITE_GOOGLE?: string;
}

/** ClaudeのArtifactの中だけにある。 */
interface Window {
  claude?: {
    use(name: "downloads"): Promise<{
      save(request: { filename: string; data: string | Blob }): Promise<unknown>;
    } | null>;
  };
}

// ブラウザに内蔵された翻訳。TypeScriptの型定義には、まだ入っていない
type TranslatorAvailability = "unavailable" | "downloadable" | "downloading" | "available";

interface TranslatorPair {
  sourceLanguage: string;
  targetLanguage: string;
}

interface Translator {
  translate(text: string): Promise<string>;
}

declare const Translator: {
  availability(pair: TranslatorPair): Promise<TranslatorAvailability>;
  create(
    options: TranslatorPair & { monitor?: (monitor: EventTarget & {
      addEventListener(type: "downloadprogress", f: (e: ProgressEvent) => void): void;
    }) => void },
  ): Promise<Translator>;
};
