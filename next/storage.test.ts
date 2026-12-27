import { test } from 'node:test';
import assert from 'node:assert/strict';
import { zipSync } from 'fflate';
import { archive, load, readFolder, save, unpack, type Workspace } from './storage.js';

const sample: Workspace = {
  files: {
    'app/main.mbr': '\uFEFFfn main() {}\r\n',
    'app/board.toml': 'hz = 27_000_000',
    'app/écran.ts': '// 🖥️',
    'std/lib.mbr': '',
    'ember.workspace.toml': '[workspace]\nmembers=["app","std"]',
  },
  active: 'app/main.mbr', entry: 'app/main.mbr', tabs: ['app/main.mbr'],
  dirs: ['app', 'empty', 'std'],
};

test('isolated storage preserves the original IDE and protects edits made in another tab', t => {
  const data = new Map([['ember.ide.project.v1', 'old']]);
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: {
      getItem: (key: string) => data.get(key) ?? null,
      setItem: (key: string, value: string) => data.set(key, value),
    },
  });
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous);
    else Reflect.deleteProperty(globalThis, 'localStorage');
  });
  assert.equal(load(), null);
  save(sample);
  assert.equal(data.get('ember.ide.project.v1'), 'old');
  assert.deepEqual(JSON.parse(JSON.stringify(load())), sample);
  data.set('ember.ide.next.v1', 'other draft');
  assert.throws(() => save(sample), /Another tab/);
  assert.equal(data.get('ember.ide.next.v1'), 'other draft');
});

test('ZIP exports preserve empty directories, UTF-8, BOM, CRLF and nested workspaces', () => {
  const restored = unpack(archive(sample));
  assert.deepEqual({ ...restored.files }, sample.files);
  assert.deepEqual(restored.dirs, sample.dirs);
  assert.equal(restored.entry, 'app/main.mbr');
  assert.equal(restored.active, restored.entry);
  assert.deepEqual(restored.tabs, [restored.active]);
});

test('ZIP import rejects collisions, unsafe or oversized paths and non-UTF-8 source', () => {
  const empty = new Uint8Array();
  for (const path of ['../main.mbr', '/main.mbr', 'a//b.ts', 'p/../bad/', 'c:/lib.mbr', 'con.ts', 'a\\b.ts'])
    assert.throws(() => unpack(zipSync({ [path]: empty })), /Invalid workspace path/);
  for (const path of ['File.ts', 'file.ts/nested.mbr', 'file.ts/'])
    assert.throws(() => unpack(zipSync({ 'file.ts': empty, [path]: empty })), /Conflicting/);
  assert.throws(() => unpack(zipSync({ 'lib.mbr': new Uint8Array([0xff]) })), /encoded|utf-8/i);
  assert.throws(() => unpack(zipSync({ 'lib.mbr': new Uint8Array(1_000_001) })), /smaller/);
  assert.throws(() => archive({ ...sample, dirs: ['app/main.mbr'] }), /Conflicting/);
});

test('folder imports read supported files only, preserve empty folders and never request writes', async () => {
  const todo = new Set(['src/main.mbr', 'src/lib.mbr']);
  function file(name: string) {
    return {
      kind: 'file', name,
      async getFile() {
        assert.ok(todo.delete('src/' + name));
        return new File(['// ' + name], name);
      },
    };
  }
  function folder(name: string, ...entries: unknown[]) {
    return { kind: 'directory', name, async *values() { yield* entries; } };
  }
  const root = folder('project', folder('empty'),
    folder('src', file('lib.mbr'), file('main.mbr'), file('ignored.bin')),
    folder('.git', file('secret.ts')), folder('target', file('generated.ts')));
  const result = await readFolder(root as unknown as FileSystemDirectoryHandle);
  assert.deepEqual([...todo], []);
  assert.deepEqual(result.dirs, ['empty', 'src']);
  assert.equal(result.entry, 'src/main.mbr');
  assert.equal(result.files[result.active], '// main.mbr');
  assert.equal(Object.keys(result.files).length, 2);
});
