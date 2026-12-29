import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { createHistoryStore } from './history-db.js';

function storage(t: TestContext) {
  const markers = new Map<string, string>();
  const rows = new Map<string, unknown>();
  let disabled = false;
  const database = {
    transaction() {
      if (disabled) throw Error('No space');
      const tx = {
        objectStore: () => ({
          get: (key: string) => ({result: rows.get(key)}),
          put: (value: unknown, key: string) => rows.set(key, value),
          delete: (key: string) => rows.delete(key),
        }),
        oncomplete: () => {},
      };
      queueMicrotask(() => tx.oncomplete());
      return tx;
    },
    close() {},
  };
  const globals = {
    indexedDB: {
      open() {
        const request = {result: database, onsuccess: () => {}};
        queueMicrotask(() => request.onsuccess());
        return request;
      },
    },
    localStorage: {
      getItem: (k: string) => markers.get(k) ?? null,
      setItem: (k: string, v: string) => markers.set(k, v),
    },
  };
  for (const [key, value] of Object.entries(globals)) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis,key,{value,configurable:true});
    t.after(() => {
      if (previous) Object.defineProperty(globalThis,key,previous);
      else Reflect.deleteProperty(globalThis,key);
    });
  }
  return {markers, rows, disable() {disabled = true;}, enable() {disabled = false;}};
}

test('history survives refresh, keeps fork data separate and never persists guests', async t => {
  const {markers, rows} = storage(t);
  for (const key of ['#share='+'a'.repeat(64), '#local=invalid']) {
    const guest = createHistoryStore(key);
    assert.equal(await guest.load(), '');
    await guest.write('ignored');
    await guest.reset();
  }
  assert.equal(markers.size,0);
  assert.equal(rows.size,0);
  for (const [key, text] of [['','default'],['#local='+'b'.repeat(32),'fork']] as const) {
    const store = createHistoryStore(key);
    assert.equal(await store.load(),'');
    await store.write(text);
    assert.equal(await createHistoryStore(key).load(), text);
  }
  assert.equal(await createHistoryStore('').load(),'default');
});

test('reset isolates the replacement workspace from stale tabs and failed deletes', async t => {
  const db = storage(t);
  const warnings: string[] = [];
  const active = createHistoryStore('', msg => warnings.push(msg));
  await active.load();
  await active.write('workspace 1');
  const stale = createHistoryStore('');
  assert.equal(await stale.load(),'workspace 1');
  await active.reset();
  await active.write('workspace 2');
  await stale.write('obsolete');
  await stale.reset();
  assert.equal(await createHistoryStore('').load(),'workspace 2');
  db.disable();
  await active.reset();
  await active.write('more edits');
  assert.equal(warnings.length,1);
  db.enable();
  assert.equal(await createHistoryStore('').load(),'');
});
