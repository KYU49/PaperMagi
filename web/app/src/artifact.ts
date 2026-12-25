// ClaudeのArtifactの中で動かすときの、保存先とファイルの受け渡し（`docs/decisions/0019-artifact.md`）。
//
// Artifactの中では、外部との通信と、手元のフォルダを開くことができない。ライブラリはブラウザの中
// （OPFS）に置き、手元のフォルダからの読み込みと、ZIPでの書き出しで受け渡す。

import { zip } from "./zip";

export const inArtifact = import.meta.env.MODE === "artifact";

const NAME = "PaperLibrary";

export async function browserLibrary(): Promise<FileSystemDirectoryHandle> {
  // 容量が足りなくなったときに、ブラウザが勝手に消さないようにする。断られても使える
  void navigator.storage.persist().catch(() => {});
  return (await navigator.storage.getDirectory()).getDirectoryHandle(NAME, { create: true });
}

const hidden = (path: string) => path.split("/").some((p) => p.startsWith("."));

/** 手元のフォルダを選んでもらう。選ばなければ `null`。 */
function pickFolder(): Promise<File[] | null> {
  const input = document.createElement("input");
  input.type = "file";
  input.webkitdirectory = true;
  return new Promise((done) => {
    input.onchange = () => done([...(input.files ?? [])]);
    input.oncancel = () => done(null);
    input.click();
  });
}

/**
 * 手元のライブラリを読み込む。すでにあるファイルは、新しい方を残す。
 * 選ばなければ `null`、ライブラリでなければ `false`、読み込んだら写した数。
 */
export async function importLibrary(
  root: FileSystemDirectoryHandle,
  progress: (done: number, all: number) => void,
): Promise<number | false | null> {
  const picked = await pickFolder();
  if (!picked) return null;
  // 先頭は、選んだフォルダの名前
  const files = picked
    .map((file) => ({ file, path: file.webkitRelativePath.split("/").slice(1).join("/") }))
    .filter(({ path }) => path && !hidden(path));
  if (!files.some(({ path }) => path === "library.json")) return false;
  let copied = 0;
  for (const [i, { file, path }] of files.entries()) {
    progress(i, files.length);
    const parts = path.split("/");
    const name = parts.pop()!;
    let dir = root;
    for (const p of parts) dir = await dir.getDirectoryHandle(p, { create: true });
    const old = await dir.getFileHandle(name).then((h) => h.getFile(), () => null);
    if (old && old.lastModified >= file.lastModified) continue;
    const out = await (await dir.getFileHandle(name, { create: true })).createWritable();
    await out.write(file);
    await out.close();
    copied++;
  }
  return copied;
}

/** ライブラリの全体を、1つのZIPにする。 */
export async function exportLibrary(root: FileSystemDirectoryHandle): Promise<Blob> {
  const files: { path: string; file: File }[] = [];
  const walk = async (dir: FileSystemDirectoryHandle, prefix: string) => {
    for await (const e of dir.values()) {
      if (hidden(e.name) || e.name.endsWith(".crswap")) continue;
      const path = prefix + e.name;
      if (e.kind === "directory") await walk(e as FileSystemDirectoryHandle, `${path}/`);
      else files.push({ path, file: await (e as FileSystemFileHandle).getFile() });
    }
  };
  await walk(root, `${NAME}/`);
  return zip(files);
}

/** Artifactから保存できる種類。ほかは `.txt` を付ける。 */
const ALLOWED = /\.(zip|json|txt|md|csv)$/;

/** Claudeの画面を通してファイルを保存する。やめたら `null`、保存したら名前。 */
export async function saveFromArtifact(name: string, data: string | Blob): Promise<string | null> {
  const downloads = await window.claude?.use("downloads");
  if (!downloads) throw new Error("downloads");
  const filename = ALLOWED.test(name) ? name : `${name}.txt`;
  try {
    await downloads.save({ filename, data });
    return filename;
  } catch (e) {
    const { code, message } = e as { code?: string; message?: string };
    if (code === "declined") return null;
    throw new Error(message ?? code);
  }
}
