// Keep the bounded edit log outside the workspace's localStorage quota, ZIP,
// and share protocol. A small generation marker fences out stale tabs and
// invalidates the old log synchronously even if a reset never reaches disk.
export function createHistoryStore(hash: string, warn?: (message: string) => void) {
  const fork = /^#local=([0-9a-f]{32})$/.exec(hash)?.[1];
  const remote = hash.startsWith('#share=') || (hash.startsWith('#local=') && !fork);
  const slot = 'ember.ide.history.' + (fork ?? 'browser');
  const table = 'workspaces';
  let db: IDBDatabase | undefined;
  let generation = '';
  let warned = false;

  function unavailable() {
    if (!warned) warn?.('Could not store local history. New revisions are available in this tab only.');
    warned = true;
  }

  async function load(): Promise<string> {
    if (remote) return '';
    try {
      const saved = localStorage.getItem(slot);
      generation = saved ?? crypto.randomUUID();
      if (!saved) localStorage.setItem(slot, generation);
      return await new Promise<string>((resolve, reject) => {
        // A blocked database must never hold up the editor indefinitely.
        const open = indexedDB.open('ember.ide.history',1);
        let failed = false;
        const timeout = setTimeout(fail, 2000);
        function fail() {
          failed = true;
          if (open.readyState === 'done' && !open.error) open.result?.close();
          clearTimeout(timeout);
          reject();
        }
        open.onerror = open.onblocked = fail;
        open.onupgradeneeded = () => open.result.createObjectStore(table);
        open.onsuccess = () => {
          const connection = open.result;
          if (failed) return connection.close();
          connection.onversionchange = () => connection.close();
          try {
            const tx = connection.transaction(table, 'readonly');
            const read = tx.objectStore(table).get(slot);
            tx.onabort = fail;
            tx.oncomplete = () => {
              if (failed) return;
              clearTimeout(timeout);
              db = connection;
              const row = read.result;
              resolve(row?.generation === generation && typeof row.json === 'string' ? row.json : '');
            };
          } catch { fail(); }
        };
      });
    } catch {
      unavailable();
      return '';
    }
  }

  // Submit immediately, including on pagehide. IndexedDB executes readwrite
  // transactions on this store in order, including a reset between two writes.
  async function save(json?: string): Promise<void> {
    if (remote || !generation) return;
    try {
      if (generation !== localStorage.getItem(slot)) return;
      if (json === undefined) {
        generation = crypto.randomUUID();
        localStorage.setItem(slot, generation);
      }
      if (!db) return;
      const tx = db.transaction(table,'readwrite');
      const store = tx.objectStore(table);
      if (json === undefined) store.delete(slot);
      else store.put({generation, json},slot);
      await new Promise<void>((resolve,reject) => {
        tx.oncomplete = () => resolve();
        tx.onabort = () => reject();
      });
    } catch { unavailable(); }
  }

  return {load, write: (json: string) => save(json), reset: () => save()};
}
