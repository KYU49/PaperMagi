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
