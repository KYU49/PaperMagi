// クライアントシークレットの保管。暗号化して、このブラウザの中だけに置く。
//
// これだけではGoogle Driveは開けない。開けるのはログインしてもらうトークンで、保存しない。
// 鍵は、中身を取り出せない形（`extractable: false`）で作る。

import { store } from "../idb";

interface Sealed {
  key: CryptoKey;
  iv: Uint8Array<ArrayBuffer>;
  data: ArrayBuffer;
}

const secrets = store("papermagi-login", "secrets");
const AES = "AES-GCM";

export async function saveSecret(clientId: string, secret: string) {
  const key = await crypto.subtle.generateKey({ name: AES, length: 256 }, false, [
    "encrypt",
    "decrypt",
  ]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const data = await crypto.subtle.encrypt({ name: AES, iv }, key, new TextEncoder().encode(secret));
  await secrets("readwrite", (s) => s.put({ key, iv, data } satisfies Sealed, clientId));
}

/** 保存していないか、読めなければ `null`。もう一度入力すれば直る。 */
export async function loadSecret(clientId: string): Promise<string | null> {
  try {
    const saved: Sealed | undefined = await secrets("readonly", (s) => s.get(clientId));
    if (!saved) return null;
    const { key, iv, data } = saved;
    return new TextDecoder().decode(await crypto.subtle.decrypt({ name: AES, iv }, key, data));
  } catch {
    return null;
  }
}
