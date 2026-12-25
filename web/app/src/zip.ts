// 圧縮しないZIPを作る。PDFは、もともと圧縮されている。

const TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? (n >>> 1) ^ 0xedb88320 : n >>> 1;
  return n;
});

function crc32(data: Uint8Array): number {
  let c = 0xffffffff;
  for (const b of data) c = TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** 名前がUTF-8であることを示す印。 */
const UTF8 = 0x800;
/** ZIP64を使わずに入れられる上限。 */
const MAX_FILES = 0xffff;
const MAX_SIZE = 0xffffffff;

/** `[値, バイト数]` を、小さい桁から順に並べる。 */
function pack(...fields: [value: number, size: 2 | 4][]): Uint8Array<ArrayBuffer> {
  const out = new DataView(new ArrayBuffer(fields.reduce((n, [, size]) => n + size, 0)));
  let at = 0;
  for (const [value, size] of fields) {
    if (size === 2) out.setUint16(at, value, true);
    else out.setUint32(at, value, true);
    at += size;
  }
  return new Uint8Array(out.buffer);
}

export async function zip(files: { path: string; file: File }[]): Promise<Blob> {
  const body: BlobPart[] = [];
  const index: BlobPart[] = [];
  let [offset, indexSize] = [0, 0];
  for (const { path, file } of files) {
    const name = new TextEncoder().encode(path);
    const crc = crc32(new Uint8Array(await file.arrayBuffer()));
    const d = new Date(file.lastModified);
    const time = (d.getHours() << 11) | (d.getMinutes() << 5) | (d.getSeconds() >> 1);
    const date = ((d.getFullYear() - 1980) << 9) | ((d.getMonth() + 1) << 5) | d.getDate();
    const common: [number, 2 | 4][] = [
      [20, 2],
      [UTF8, 2],
      [0, 2],
      [time, 2],
      [date, 2],
      [crc, 4],
      [file.size, 4],
      [file.size, 4],
      [name.length, 2],
      [0, 2],
    ];
    const head = pack([0x04034b50, 4], ...common);
    const entry = pack([0x02014b50, 4], [20, 2], ...common, [0, 2], [0, 2], [0, 2], [0, 4], [offset, 4]);
    body.push(head, name, file);
    index.push(entry, name);
    offset += head.length + name.length + file.size;
    indexSize += entry.length + name.length;
  }
  if (files.length > MAX_FILES || offset + indexSize > MAX_SIZE) throw new Error("ZIP: 4 GB");
  const n = files.length;
  const end = pack([0x06054b50, 4], [0, 2], [0, 2], [n, 2], [n, 2], [indexSize, 4], [offset, 4], [0, 2]);
  return new Blob([...body, ...index, end], { type: "application/zip" });
}
