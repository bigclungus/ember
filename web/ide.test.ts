import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { browserProject, storageKey, saveLocal, availablePath, playgroundFiles, readFolder, projectBoard } from './ide-files.js';
import { compile } from './compiler.js';
import { assemble } from './assembler.js';
import { loadImage } from './runtime.js';
import { cpuExports } from './cpu.js';
import { selectBoard, starter, boardPath, boardText, parseBoard, legacyBoardKey } from './board.js';
import { instance } from './toolchain.js';

function storage() {
  const map = new Map<string, string>();
  return {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => {
      map.set(k, v);
    },
  };
}

test('IDE starter runs factorial, GPIO and display on the starter board', t => {
  Object.defineProperty(globalThis, 'localStorage', {configurable:true, value:{setItem(){}, removeItem(){}}});
  selectBoard(starter());
  t.after(() => { selectBoard(); Reflect.deleteProperty(globalThis, 'localStorage'); });
  const files = new Map(browserProject(storage()).files);
  const build = compile(files.get('/main.mbr')!);
  const cpu = cpuExports(instance);
  function run() {
    for (let n = 0; n < 5000; n++) {
      const code = cpu.step();
      if (code === 12) return;
      assert.equal(code, 1);
    }
    assert.fail('did not halt');
  }
  assert.ok(build.program, build.error?.message);
  loadImage(cpu, build.program, build);
  run();
  assert.equal(cpu.memory_read(0xe2008), 1);
  assert.equal(cpu.memory_read(0xe2004), 1);
  const message = 'Hello, Ember!';
  for (let i=0; i<message.length; i++) assert.equal(cpu.memory_read(0xe1010+4*i), message.charCodeAt(i));
  loadImage(cpu, assemble(files.get('/sum.asm')!));
  run();
  assert.equal(cpu.memory_read(100), 15);
});

test('an explicitly empty workspace stays empty even when old playground drafts exist', () => {
  const s = storage();
  s.setItem('ember.source', 'fn main() {}');
  const empty = { files: [], tabs: [], active: '', entry: '', breakpoints: [] };
  s.setItem(storageKey, JSON.stringify(empty));
  assert.deepEqual(browserProject(s), empty);
  assert.equal(s.getItem('ember.source'), 'fn main() {}');
});

test('IDE snapshots are independent of playground drafts and preserve empty files', () => {
  const s = storage();
  s.setItem('ember.source', 'original');
  s.setItem('ember.program.draft', 'halt');
  s.setItem(
    'ember.files',
    JSON.stringify([
      ['/x.mbr', ''],
      ['/sum.asm', 'nop'],
    ]),
  );
  const project = browserProject(s);
  const files = new Map(project.files);
  assert.equal(files.get('/sum.asm'), 'nop');
  assert.equal(files.get(project.tabs[1]), 'halt');
  assert.equal(files.get('/x.mbr'), '');
  files.set('/main.mbr', 'edited');
  project.files = [...files];
  project.breakpoints = [['/main.mbr', [1]]];
  s.setItem(storageKey, JSON.stringify(project));
  assert.deepEqual(browserProject(s), project);
  assert.equal(s.getItem('ember.source'), 'original');
});

test('playground slots and drafts stay recoverable alongside an existing workspace', () => {
  const s = storage();
  const project = browserProject(s);
  s.setItem(storageKey, JSON.stringify(project));
  s.setItem('ember.source', 'old draft');
  s.setItem('ember.program.1', '');
  s.setItem('toy-cpu.program.4', 'halt');
  s.setItem('ember.files', JSON.stringify([['/slot-4.asm', 'nop']]));
  const recovered = playgroundFiles(s).files;
  assert.equal(recovered.get('/slot-1.asm'), '');
  assert.equal(recovered.get('/slot-4.asm'), 'nop');
  assert.equal(recovered.get('/slot-4-1.asm'), 'halt');
  assert.equal(recovered.get('/main.mbr'), 'old draft');
  assert.equal(availablePath(new Map(project.files), '/main.mbr'), '/main-1.mbr');
  assert.deepEqual(browserProject(s), project);
  const fresh = browserProject({ ...s, getItem: k => k === storageKey ? null : s.getItem(k) });
  assert.equal(new Map(fresh.files).get('/slot-4-1.asm'), 'halt');
});

test('a workspace carries its own clock, devices, memory, wiring and peripheral files', async () => {
  const board = starter();
  board.hz = 27_000_000;
  board.banks = [{
    name: 'vram', base: null, system: false, bytes: 16384, latency: 2, lanes: 1, interval: 1, policy: 'priority',
  }];
  board.nodes = [{
    source: '/devices/counter.ts', base: 0xe3000, bytes: 12, irq: 5, ports: { data: 'vram' },
  }];
  const text = boardText(board);
  const file = (name: string, data: string) => ({
    name, kind: 'file', getFile: async () => new File([data], name),
  });
  const root = {
    async *values() {
      yield file('board.toml', text);
      yield file('package.json', '{}');
      yield {
        name: 'devices', kind: 'directory',
        async *values() {
          yield file('board.json', 'unrelated');
          yield file('counter.ts', '// peripheral');
        },
      };
    },
  } as unknown as FileSystemDirectoryHandle;
  const files = await readFolder(root);
  assert.deepEqual([...files.keys()], [boardPath, '/devices/counter.ts']);
  const project = { ...browserProject(storage()), files: [...files] };
  assert.deepEqual(projectBoard(project), { board, text });
  assert.equal(boardText(parseBoard('\uFEFF' + text)), text);
  assert.throws(() => parseBoard('{'), /Invalid board file/);
  assert.throws(() => parseBoard(text.replace('/devices/', '/../')), /peripheral paths/);
});

test('only legacy browser projects inherit the old browser hardware setting', () => {
  const s = storage();
  const previous = { ...starter(), hz: 27_000_000 };
  s.setItem(legacyBoardKey, JSON.stringify(previous));
  const old = { ...browserProject(s), files: [['/main.mbr', 'fn main() {}']] as [string,string][] };
  assert.deepEqual(projectBoard(old, s).board, previous);
  assert.deepEqual(projectBoard(old), { board: undefined, text: undefined });
  assert.deepEqual(projectBoard({ ...old, version: 2 }, s), { board: undefined, text: undefined });
  old.files.push([boardPath, boardText(starter())]);
  assert.deepEqual(projectBoard(old, s).board, starter());
});

test('IDE local save checks original content and refuses collisions and unsafe paths', async () => {
  let text = 'disk';
  const root = {
    getFileHandle: async () => ({
      getFile: async () => new File([text], 'main.mbr'),
      createWritable: async () => ({
        write: async (v: string) => {
          text = v;
        },
        close: async () => {},
      }),
    }),
  } as unknown as FileSystemDirectoryHandle;
  await assert.rejects(saveLocal(root, '/../other.mbr', 'disk', 'bad'), /Invalid/);
  await assert.rejects(saveLocal(root, '/main.mbr', undefined, 'bad'), /changed/);
  await assert.rejects(saveLocal(root, '/main.mbr', 'older', 'bad'), /changed/);
  assert.equal(text, 'disk');
  await saveLocal(root, '/main.mbr', 'disk', 'new');
  assert.equal(text, 'new');
  await assert.rejects(saveLocal(root, '/other.json', 'new', 'bad'), /Invalid/);
  await assert.rejects(saveLocal(root, '/sub/board.json', 'new', 'bad'), /Invalid/);
  await assert.rejects(saveLocal(root, boardPath, 'older', 'bad'), /changed/);
  await saveLocal(root, boardPath, 'new', boardText(starter()));
  assert.deepEqual(parseBoard(text), starter());
});

test('IDE page, editor assets and runtime are staged locally with matching release keys', async () => {
  const dir = new URL('../../dist/', import.meta.url);
  const html = await readFile(new URL('index.html', dir), 'utf8');
  assert.match(html, /<title>Ember IDE<\/title>/);
  assert.doesNotMatch(html, /Back to playground|src="app\.js/);
  const key = html.match(/ide\.js\?v=(\w+)/)?.[1];
  assert.ok(key);
  const src = await readFile(new URL('ide.js', dir), 'utf8');
  for (const name of ['compiler', 'runtime', 'value', 'debugger', 'ide-language', 'ide-files', 'assembler'])
    assert.ok(src.includes('./' + name + '.js?v=' + key));
  for (const file of [
    'vs/loader.js',
    'vs/editor/editor.main.js',
    'vs/base/worker/workerMain.js',
    'codicon.ttf',
  ])
    assert.ok((await readFile(new URL(file, dir))).length > 0);
});

test('the deployed IDE, debugger and assembler load from the same release', async () => {
  const dist = new URL('../../dist/', import.meta.url);
  const html = await readFile(new URL('index.html', dist), 'utf8');
  const entry = html.match(/src="(ide\.js\?v=[a-f0-9]+)"/)?.[1];
  assert.ok(entry);
  const url = new URL(entry, dist);
  const imports = new Set([url.href]);
  for (const file of imports) {
    const js = await readFile(new URL(file), 'utf8');
    for (const [, path] of js.matchAll(/(?:from |import )['"](\.\/[^'"]+\.js(?:\?[^'"]*)?)['"]/g)) {
      const asset = new URL(path, file);
      assert.equal(asset.search, url.search, asset.pathname);
      imports.add(asset.href);
    }
  }
  for (const name of ['assembler', 'debugger']) {
    assert.ok(imports.has(new URL(name + '.js' + url.search, dist).href));
  }
});
