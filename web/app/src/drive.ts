// Google Driveへのログイン。別の窓で行い、開いている論文はそのまま残す。
//
// Googleの画面からは、このページのアドレスに戻ってくる。戻った窓は、結果を元の窓に渡して閉じる。

import type { DriveSettings } from "./config";

const CHANNEL = "papermagi-login";
const SCOPE = "https://www.googleapis.com/auth/drive";
const WINDOW = "popup,width=520,height=720";

/** このページのアドレス。Googleに登録するものと、1文字も違ってはいけない。 */
export const HERE = location.origin + location.pathname.replace(/index\.html$/, "");

export const redirectUri = (s: DriveSettings) =>
  s.worker_url ? `${s.worker_url}/auth/callback` : HERE;

type Result =
  | { type: "ok" }
  | { type: "token"; token: string; seconds: number; state: string }
  | { type: "error"; code: string };

/** ログインの窓が戻ってきたところなら、その結果。 */
function returned(): Result | null {
  const hash = new URLSearchParams(location.hash.slice(1));
  const get = (name: string) => hash.get(name);
  if (get("drive") === "ok") return { type: "ok" };
  const code = get("drive_error") ?? (get("state") && get("error"));
  if (code) return { type: "error", code };
  const [token, state] = [get("access_token"), get("state")];
  if (!token || !state) return null;
  // ログインの画面では、Driveの許可だけを外して進められる。`scope` は、付いていないこともある
  const scope = get("scope");
  if (scope && !scope.split(" ").includes(SCOPE)) return { type: "error", code: "scope" };
  return { type: "token", token, state, seconds: Number(get("expires_in")) || 3600 };
}

/** ログインの窓として開かれたなら、結果を渡して閉じる。アプリは始めない。 */
export function finishLogin(): boolean {
  const result = returned();
  if (!result) return false;
  // トークンを、アドレスにも履歴にも残さない
  history.replaceState(null, "", HERE);
  const channel = new BroadcastChannel(CHANNEL);
  channel.postMessage(result);
  channel.close();
  setTimeout(() => window.close(), 100);
  return true;
}

export interface SignIn {
  /** Workerを使わないときだけ、トークンが入る。失敗したらエラーの種類を投げる。 */
  done: Promise<{ token: string; seconds: number } | null>;
  cancel(): void;
}

/** ボタンを押したときの処理の中で呼ぶ。そうでないと、ブラウザが窓を開かせない。 */
export function signIn(settings: DriveSettings): SignIn {
  const state = crypto.randomUUID();
  let url: string;
  if (settings.worker_url) {
    url = `${settings.worker_url}/auth/login?return=${encodeURIComponent(HERE)}`;
  } else {
    const query = new URLSearchParams({
      client_id: settings.client_id ?? "",
      redirect_uri: HERE,
      response_type: "token",
      scope: SCOPE,
      state,
    });
    const google = (import.meta.env.DEV && import.meta.env.VITE_GOOGLE) || "https://accounts.google.com";
    url = `${google}/o/oauth2/v2/auth?${query}`;
  }
  const channel = new BroadcastChannel(CHANNEL);
  let cancel = () => {};
  const done = new Promise<{ token: string; seconds: number } | null>((resolve, reject) => {
    cancel = () => reject("cancelled");
    channel.onmessage = ({ data }: MessageEvent<Result>) => {
      if (data.type === "error") return reject(data.code);
      if (data.type === "ok") return resolve(null);
      // 別のログインの結果は使わない
      if (data.state === state) resolve({ token: data.token, seconds: data.seconds });
    };
    if (!window.open(url, "papermagi-login", WINDOW)) reject("popup");
  }).finally(() => channel.close());
  return { done, cancel: () => cancel() };
}
