// クライアントシークレットとリフレッシュトークンの保管。暗号化して、このブラウザの中だけに置く。
//
// 鍵は、中身を取り出せない形（`extractable: false`）で作る。ほかのサイトからは読めない。
// 同じブラウザを操作できるソフトまでは防げない（ほかのサイトのログインと同じ）。

import { store } from "../idb";

interface Sealed {
  key: CryptoKey;
  iv: Uint8Array<ArrayBuffer>;
  data: ArrayBuffer;
}

const secrets = store("papermagi-login", "secrets");
const AES = "AES-GCM";

async function seal(name: string, text: string) {
  const key = await crypto.subtle.generateKey({ name: AES, length: 256 }, false, [
    "encrypt",
    "decrypt",
  ]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const data = await crypto.subtle.encrypt({ name: AES, iv }, key, new TextEncoder().encode(text));
  await secrets("readwrite", (s) => s.put({ key, iv, data } satisfies Sealed, name));
}

/** 保存していないか、読めなければ `null`。入力かログインをし直せば直る。 */
async function unseal(name: string): Promise<string | null> {
  try {
    const saved: Sealed | undefined = await secrets("readonly", (s) => s.get(name));
    if (!saved) return null;
    const { key, iv, data } = saved;
    return new TextDecoder().decode(await crypto.subtle.decrypt({ name: AES, iv }, key, data));
  } catch {
    return null;
  }
}

export const saveSecret = (clientId: string, secret: string) => seal(clientId, secret);
export const loadSecret = (clientId: string) => unseal(clientId);

const login = (clientId: string) => `${clientId}:login`;

export const saveLogin = (clientId: string, refresh: string) => seal(login(clientId), refresh);
export const loadLogin = (clientId: string) => unseal(login(clientId));
export const forgetLogin = (clientId: string) =>
  secrets("readwrite", (s) => s.delete(login(clientId)));
