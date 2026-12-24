// File System Access APIによる、同期フォルダの読み書き。Rustの `web/src/fs.rs` から呼ばれる。

type FileInfo = [name: string, size: number, modified: number];

const missing = (e: unknown) => e instanceof DOMException && e.name === "NotFoundError";

function split(path: string): [dir: string, name: string] {
  const i = path.lastIndexOf("/");
  return i < 0 ? ["", path] : [path.slice(0, i), path.slice(i + 1)];
}

/** 隠しファイルと、ブラウザが書き込みの途中で作るファイルは、ないものとして扱う。 */
const visible = (name: string) => !name.startsWith(".") && !name.endsWith(".crswap");

export class Folder {
  /** 開いたことのあるフォルダ。毎回上からたどると遅い。 */
  private known = new Map<string, FileSystemDirectoryHandle>();

  constructor(private root: FileSystemDirectoryHandle) {}

  private async dir(path: string, create = false): Promise<FileSystemDirectoryHandle> {
    if (!path) return this.root;
    const known = this.known.get(path);
    if (known) return known;
    const [parent, name] = split(path);
    const handle = await (await this.dir(parent, create)).getDirectoryHandle(name, { create });
    this.known.set(path, handle);
    return handle;
  }

  /** `f` をフォルダに対して行う。フォルダが作り直されていたら、たどり直す。 */
  private async within<T>(
    path: string,
    f: (dir: FileSystemDirectoryHandle) => Promise<T>,
    create = false,
  ): Promise<T> {
    try {
      return await f(await this.dir(path, create));
    } catch (e) {
      if (!missing(e) || !this.known.has(path)) throw e;
      this.known.clear();
      return await f(await this.dir(path, create));
    }
  }

  private file(path: string): Promise<File> {
    const [dir, name] = split(path);
    return this.within(dir, async (d) => (await d.getFileHandle(name)).getFile());
  }

  async read(path: string): Promise<Uint8Array> {
    return new Uint8Array(await (await this.file(path)).arrayBuffer());
  }

  /** 別のファイルに書いてから置き換わるので、途中で止まっても元の内容が残る。 */
  async write(path: string, data: Uint8Array<ArrayBuffer>): Promise<[number, number]> {
    const [dir, name] = split(path);
    const save = async (d: FileSystemDirectoryHandle) => {
      const handle = await d.getFileHandle(name, { create: true });
      const out = await handle.createWritable();
      try {
        await out.write(data);
      } catch (e) {
        await out.abort().catch(() => {});
        throw e;
      }
      await out.close();
      const file = await handle.getFile();
      return [file.size, file.lastModified] as [number, number];
    };
    return this.within(dir, save, true);
  }

  private async entries(dir: string): Promise<FileSystemHandle[]> {
    try {
      return await this.within(dir, async (d) => {
        const out: FileSystemHandle[] = [];
        for await (const e of d.values()) if (visible(e.name)) out.push(e);
        return out;
      });
    } catch (e) {
      if (missing(e)) return [];
      throw e;
    }
  }

  async files(dir: string): Promise<FileInfo[]> {
    const info = async (e: FileSystemHandle): Promise<FileInfo | undefined> => {
      if (e.kind !== "file") return undefined;
      try {
        const file = await (e as FileSystemFileHandle).getFile();
        return [e.name, file.size, file.lastModified];
      } catch (error) {
        // 一覧を取った後に消えた
        if (missing(error)) return undefined;
        throw error;
      }
    };
    const all = await Promise.all((await this.entries(dir)).map(info));
    return all.filter((f) => f !== undefined);
  }

  async dirs(dir: string): Promise<string[]> {
    return (await this.entries(dir)).filter((e) => e.kind === "directory").map((e) => e.name);
  }

  async stat(path: string): Promise<[number, number] | undefined> {
    try {
      const file = await this.file(path);
      return [file.size, file.lastModified];
    } catch (e) {
      if (missing(e)) return undefined;
      throw e;
    }
  }

  async rename(from: string, to: string): Promise<boolean> {
    if (from === to) return true;
    // 大文字と小文字だけの違いは、同じファイルが見つかることがある
    const same = from.toLowerCase() === to.toLowerCase();
    if (!same && (await this.stat(to))) return false;
    const [fromDir, fromName] = split(from);
    const [toDir, toName] = split(to);
    const target = await this.within(toDir, async (d) => d, true);
    const source = await this.within(fromDir, (d) => d.getFileHandle(fromName));
    const movable = source as FileSystemFileHandle & {
      move?: (dir: FileSystemDirectoryHandle, name: string) => Promise<void>;
    };
    if (movable.move) {
      try {
        await movable.move(target, toName);
        return true;
      } catch {
        // 移動に対応していないフォルダでは、写してから消す
        if (!(await this.stat(from))) throw new Error(`move: ${from}`);
      }
    }
    // 途中で止まっても、必ずどれか1つは残る順にする
    const data = (await this.read(from)) as Uint8Array<ArrayBuffer>;
    const spare = same ? `${to}.renaming` : undefined;
    if (spare) {
      await this.write(spare, data);
      await this.remove(from);
    }
    const [size] = await this.write(to, data);
    if (size !== data.length) throw new Error(`copy: ${to}`);
    await this.remove(spare ?? from);
    return true;
  }

  async remove(path: string): Promise<void> {
    const [dir, name] = split(path);
    try {
      await this.within(dir, (d) => d.removeEntry(name));
    } catch (e) {
      if (!missing(e)) throw e;
    }
  }
}
