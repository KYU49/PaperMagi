// Google Driveへのログイン。別の窓で行い、開いている論文はそのまま残す。
//
// Googleの画面からは、このページのアドレスに戻ってくる。戻った窓は、結果を元の窓に渡して閉じる。
// トークンのやり取りはWorker（`worker/drive.ts`）で行い、画面側では扱わない。

const CHANNEL = "papermagi-login";
const WINDOW = "popup,width=520,height=720";

/** このページのアドレス。Googleに登録するものと、1文字も違ってはいけない。 */
export const HERE = location.origin + location.pathname.replace(/index\.html$/, "");

const param = (query: string, name: string) => new URLSearchParams(query).get(name);

/** ログインの窓として開かれたなら、結果を渡して閉じる。アプリは始めない。 */
export function finishLogin(): boolean {
  const query = location.search.slice(1);
  if (!param(query, "state") || !(param(query, "code") || param(query, "error"))) return false;
  history.replaceState(null, "", HERE);
  const channel = new BroadcastChannel(CHANNEL);
  channel.postMessage(query);
  channel.close();
  setTimeout(() => window.close(), 100);
  return true;
}

export interface SignIn {
  /** 戻ってきたアドレスの `?` より後ろ。進められないときは `cancelled` か `popup` を投げる。 */
  done: Promise<string>;
  cancel(): void;
}

/**
 * ログインの窓を開いて、戻ってくるのを待つ。`begin` は、開くアドレスを用意する。
 * ボタンを押した直後に呼ぶ。時間がたつと、ブラウザが窓を開かせない。
 */
export function signIn(begin: () => Promise<string>): SignIn {
  const channel = new BroadcastChannel(CHANNEL);
  let cancelled = false;
  let cancel = () => {};
  const done = new Promise<string>((resolve, reject) => {
    cancel = () => {
      cancelled = true;
      reject("cancelled");
    };
    begin().then((url) => {
      if (cancelled) return;
      const state = new URL(url).searchParams.get("state");
      channel.onmessage = ({ data }: MessageEvent<string>) => {
        // 別のログインの結果は使わない
        if (param(data, "state") === state) resolve(data);
      };
      if (!window.open(url, "papermagi-login", WINDOW)) reject("popup");
    }, reject);
  }).finally(() => channel.close());
  return { done, cancel: () => cancel() };
}
