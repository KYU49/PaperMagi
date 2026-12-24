declare module "*.toml" {
  const messages: Record<string, Record<string, string>>;
  export default messages;
}

declare module "virtual:oauth-proxy" {
  const code: string;
  export default code;
}

interface ImportMetaEnv {
  /** 開発中だけ使う、Googleの代わりの模擬サーバー。 */
  readonly VITE_GOOGLE?: string;
}
