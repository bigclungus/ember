import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { browserProject, storageKey, saveLocal } from './ide-files.js';
import { compile } from './compiler.js';
import { assemble } from './assembler.js';
import { loadImage } from './runtime.js';
import { cpuExports } from './cpu.js';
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

test('IDE seeds both runnable starter programs, with devices and different stack settings', () => {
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
  loadImage(cpu, build.program!, build);
  run();
  assert.equal(cpu.memory_read(1000), 120);
  assert.equal(cpu.device_state(build.analysis!.ports.get('success')!.address), 1);
  loadImage(cpu, assemble(files.get('/sum.asm')!));
  run();
  assert.equal(cpu.memory_read(100), 15);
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
});

test('IDE page, editor assets and runtime are staged locally with matching release keys', async () => {
  const dir = new URL('../../dist/', import.meta.url);
  const home = await readFile(new URL('index.html', dir), 'utf8');
  assert.match(home, /href="\.\/ide"/);
  const html = await readFile(new URL('ide.html', dir), 'utf8');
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
