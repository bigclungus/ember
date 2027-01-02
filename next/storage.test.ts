import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { zipSync } from 'fflate';
import { archive, fork, readFolder, unpack, validated, workspaceStorage, type Workspace } from './storage.js';

const sample: Workspace = {
  files: {
    'app/main.mbr': '\uFEFFfn main() {}\r\n',
    'app/board.toml': 'hz = 27_000_000',
    'fpga.toml': '[firmware]\nentry = "app/main.mbr"\nwidth = 16',
    'app/écran.ts': '// 🖥️',
    'std/lib.mbr': '',
    'ember.workspace.toml': '[workspace]\nmembers=["app","std"]',
  },
  active: 'app/main.mbr', entry: 'app/main.mbr', tabs: ['app/main.mbr'],
  dirs: ['app', 'empty', 'std'],
};

function browser(t: TestContext) {
  const data = new Map<string,string>();
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: {
      get length() { return data.size; },
      key: (i: number) => [...data.keys()][i] ?? null,
      getItem: (key: string) => data.get(key) ?? null,
      setItem: (key: string, value: string) => data.set(key, value),
    },
  });
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous);
    else Reflect.deleteProperty(globalThis, 'localStorage');
  });
  return data;
}

const old = {
  version: 2, active: '/lib.mbr', entry: '/app/main.mbr',
  tabs: ['/app/main.mbr', '/lib.mbr', '/missing.mbr'],
  files: [['/app/main.mbr', 'fn main() {}'], ['/lib.mbr', ''], ['/board.toml', '# board'], ['/devices/test.ts', '// test']],
  breakpoints: [['/app/main.mbr', [1, 7]], ['/missing.mbr', [4]]],
};

test('migrates browser files on first open and keeps the original available for explicit recovery', t => {
  const data = browser(t);
  const { load, save, loadLegacy } = workspaceStorage('');
  data.set('ember.ide.project.v1', JSON.stringify(old));
  const migrated = load()!;
  assert.deepEqual({...migrated.files}, {
    'app/main.mbr': 'fn main() {}', 'lib.mbr': '', 'board.toml': '# board', 'devices/test.ts': '// test',
  });
  assert.deepEqual(migrated.dirs, ['app','devices']);
  assert.equal(migrated.entry, 'app/main.mbr');
  assert.equal(migrated.active, 'lib.mbr');
  assert.deepEqual(migrated.tabs, ['app/main.mbr', 'lib.mbr']);
  assert.deepEqual(migrated.breaks, [['app/main.mbr', 1], ['app/main.mbr', 7]]);
  assert.equal(data.size, 1);
  save(sample);
  assert.equal(data.get('ember.ide.project.v1'), JSON.stringify(old));
  assert.deepEqual(loadLegacy(), migrated);
  assert.deepEqual(JSON.parse(JSON.stringify(load())), sample);
  data.set('ember.ide.next.v1', 'other draft');
  assert.throws(() => save(sample), /Another tab/);
  assert.equal(data.get('ember.ide.next.v1'), 'other draft');
});

test('old and new forks use separate slots, guests cannot access local data, and old names remain discoverable', t => {
  const data = browser(t);
  const id = 'a'.repeat(32);
  const local = workspaceStorage('');
  const guest = workspaceStorage('#share=' + 'f'.repeat(64));
  const previous = workspaceStorage('#local=' + id);
  data.set('ember.ide.next.v1', JSON.stringify(sample));
  const original = JSON.stringify({...old, name: 'Device test'});
  data.set('ember.ide.project.v1.fork.' + id, original);
  assert.equal(previous.load()!.active, 'lib.mbr');
  previous.save({...sample, entry:'std/lib.mbr'});
  assert.equal(previous.load()!.entry, 'std/lib.mbr');
  assert.equal(data.get('ember.ide.project.v1.fork.' + id), original);
  const hash = fork(previous.load()!);
  assert.match(hash, /^#local=[0-9a-f]{32}$/);
  assert.equal(workspaceStorage(hash).load()!.entry, 'std/lib.mbr');
  assert.deepEqual(local.listLocalWorkspaces().map(w => w.hash).sort(), ['', '#local='+id, hash].sort());
  assert.equal(local.listLocalWorkspaces().find(w => w.hash === '#local='+id)!.name, 'Device test');
  const snapshot = new Map(data);
  assert.equal(guest.load(), null);
  assert.equal(guest.loadLegacy(), null);
  assert.deepEqual(guest.listLocalWorkspaces(), []);
  guest.save(previous.load()!);
  assert.throws(() => workspaceStorage('#local='+'b'.repeat(32)).load(), /not saved/);
  const invalid = workspaceStorage('#local=bad');
  assert.throws(() => invalid.load(), /Invalid/);
  assert.throws(() => invalid.save(sample));
  assert.deepEqual(data, snapshot);
  assert.equal(local.load()!.entry, sample.entry);
});

test('an empty saved workspace stays empty and invalid legacy paths never replace local work', t => {
  const data = browser(t);
  const { load, loadLegacy, save } = workspaceStorage('');
  data.set('ember.source', 'old draft');
  data.set('ember.ide.project.v1', JSON.stringify({...old, files:[]}));
  assert.deepEqual(Object.keys(load()!.files), []);
  save(sample);
  for (const path of ['/../run.ts', '//main.mbr', '/LIB.mbr', '/lib.mbr']) {
    data.set('ember.ide.project.v1', JSON.stringify({...old, files:[...old.files, [path, 'bad']]}));
    assert.throws(() => loadLegacy(), /Invalid|Conflicting/);
    assert.equal(load()!.entry, sample.entry);
  }
});

test('playground-only recovery preserves blank drafts and slot collisions without writing to old storage', t => {
  const data = browser(t);
  data.set('ember.source', '');
  data.set('toy-cpu.source', 'obsolete');
  data.set('ember.files', JSON.stringify([['/sum.asm', 'nop'], ['/std/lib.mbr', 'library']]));
  data.set('toy-cpu.program.draft', 'halt');
  data.set('ember.program.2', '');
  const original = new Map(data);
  const recovered = workspaceStorage('').load()!;
  assert.deepEqual({...recovered.files}, {
    'main.mbr': '', 'sum.asm': 'nop', 'std/lib.mbr': 'library', 'sum-1.asm': 'halt', 'slot-2.asm': '',
  });
  assert.equal(recovered.active, 'main.mbr');
  assert.equal(workspaceStorage('#local='+'a'.repeat(32)).loadLegacy(), null);
  assert.deepEqual(data, original);
});

test('ZIP exports preserve empty directories, UTF-8, BOM, CRLF and nested workspaces', () => {
  const restored = unpack(archive(sample));
  assert.deepEqual({ ...restored.files }, sample.files);
  assert.deepEqual(restored.dirs, sample.dirs);
  assert.equal(restored.entry, 'app/main.mbr');
  assert.equal(restored.active, restored.entry);
  assert.deepEqual(restored.tabs, [restored.active]);
});

test('guest forks and ZIP exports preserve RTL, headers and memory files alongside software', t => {
  browser(t);
  const files = {
    ...sample.files,
    'rtl/core.sv':'module core; endmodule',
    'rtl/peripheral.v':'module peripheral; endmodule',
    'rtl/include/bus.svh':'// svh',
    'rtl/include/defines.vh':'// vh',
    'rom/a.hex':'FF',
    'rom/b.mem':'@0 42',
    'rom/c.binmem':'00101',
  };
  const active = 'rtl/core.sv';
  const state = workspaceStorage(fork({...sample,files,active,entry:active})).load()!;
  assert.equal(state.entry,sample.entry);
  assert.equal(state.active,active);
  assert.deepEqual(state.tabs,[sample.active,active]);
  assert.deepEqual({...unpack(archive(state)).files},files);
  const rtl = unpack(archive({...sample,files:{[active]:files[active],'app/board.toml':''}}));
  assert.equal(rtl.entry,'');
  assert.equal(rtl.active,active);
});

test('RTL uses desktop size limits and excludes generated and deeply nested sources', () => {
  const image = '0'.repeat(4 * 1024 * 1024);
  const files = {'a.mem':image,'b.mem':image,'c.mem':image};
  assert.equal(validated({...sample,files}).files['a.mem'].length,image.length);
  assert.equal(validated({...sample,files:{'main.mbr':image}}).files['main.mbr'].length,image.length);
  const many = Object.fromEntries(Array.from({length:301}, (_,i)=>['f'+i+'.sv','']));
  assert.throws(()=>validated({...sample,files:many}),/300 files/);
  assert.throws(()=>validated({...sample,files:{'a.mem':image+'0'}}),/smaller/);
  assert.throws(()=>validated({...sample,files:{...files,'d.mem':image}}),/smaller/);
  for (const path of ['build/boot.hex','obj_dir/out.v','d/'.repeat(9)+'a.sv'])
    assert.throws(()=>validated({...sample,files:{[path]:''}}),/Unsupported/);
});

test('ZIP import rejects collisions, unsafe or oversized paths and non-UTF-8 source', () => {
  const empty = new Uint8Array();
  for (const path of ['../main.mbr', '/main.mbr', 'a//b.ts', 'p/../bad/', 'c:/lib.mbr', 'con.ts', 'a\\b.ts'])
    assert.throws(() => unpack(zipSync({ [path]: empty })), /Invalid workspace path/);
  for (const path of ['File.ts', 'file.ts/nested.mbr', 'file.ts/'])
    assert.throws(() => unpack(zipSync({ 'file.ts': empty, [path]: empty })), /Conflicting/);
  assert.throws(() => unpack(zipSync({ 'lib.mbr': new Uint8Array([0xff]) })), /encoded|utf-8/i);
  assert.throws(() => unpack(zipSync({ 'lib.mbr': new Uint8Array(16_000_001) })), /smaller/);
  assert.throws(() => archive({ ...sample, dirs: ['app/main.mbr'] }), /Conflicting/);
});

test('folder imports read supported files only, preserve empty folders and never request writes', async () => {
  const todo = new Set(['src/main.mbr', 'src/lib.mbr', 'src/top.sv']);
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
    folder('src', file('lib.mbr'), file('main.mbr'), file('top.sv'), file('ignored.bin')),
    folder('obj_dir', file('ignored.sv')),
    folder('.git', file('secret.ts')), folder('target', file('generated.ts')));
  const result = await readFolder(root as unknown as FileSystemDirectoryHandle);
  assert.deepEqual([...todo], []);
  assert.deepEqual(result.dirs, ['empty', 'src']);
  assert.equal(result.entry, 'src/main.mbr');
  assert.equal(result.files[result.active], '// main.mbr');
  assert.equal(result.files['src/top.sv'], '// top.sv');
  assert.equal(Object.keys(result.files).length, 3);
});
