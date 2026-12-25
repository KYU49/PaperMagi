// IndexedDBの読み書き。画面とWorkerの両方から使う。

type Use = <T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>) => Promise<T>;

/** `database` の中の、1つの保存場所を使う関数を作る。 */
export const store =
  (database: string, name: string): Use =>
  (mode, f) =>
    new Promise((resolve, reject) => {
      const open = indexedDB.open(database, 1);
      open.onupgradeneeded = () => open.result.createObjectStore(name);
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const db = open.result;
        const request = f(db.transaction(name, mode).objectStore(name));
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
        request.transaction!.oncomplete = () => db.close();
      };
    });
