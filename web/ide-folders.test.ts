import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { primaryEntry, readFolder } from './ide-files.js';
import { compile, sourceSpan } from './compiler.js';
import type { StdLibrary } from './ide-stdlib.js';

test('opening a parent folder finds std/lib.mbr even if another file is listed first', async () => {
  const lib: StdLibrary = JSON.parse(await readFile('dist/ide-stdlib.json', 'utf8'));
  function dir(name: string, children: unknown[]) {
    return { name, kind: 'directory', async *values() { yield* children; } };
  }
  function tree(prefix: string): unknown[] {
    const children = new Map<string, unknown>();
    for (const { path, source } of lib.files) {
      if (!path.startsWith(prefix)) continue;
      const [name, sub] = path.slice(prefix.length).split('/');
      if (!children.has(name)) children.set(name, sub ? dir(name, tree(prefix + name + '/')) :
        { name, kind: 'file', getFile: async () => new Blob([source]) });
    }
    return [...children.values()];
  }
  const root = dir('ember', [dir('std', tree('')), dir('drivers', [])]);
  const files = await readFolder(root as unknown as FileSystemDirectoryHandle);
  const entry = primaryEntry(files.keys());
  assert.equal(entry, '/std/lib.mbr');
  const main = files.get(entry)!;
  files.delete(entry);
  const b = compile(main, files, undefined, entry);
  assert.equal(b.error, undefined);
  assert.equal(b.library, entry);
  assert.ok(!b.program);
  assert.ok(b.included.has('/std/mem/mod.mbr'));
  assert.ok(b.included.has('/std/mem/allocator.mbr'));
  assert.ok(b.origins.every(r => r.file.startsWith('/std/')));
});

test('nested entry selects only its siblings, preserves repo paths and maps diagnostics', () => {
  const repo = 'https://github.com/example/docs.git';
  const files = new Map([
    ['/std/lib.mbr', 'mod mem;'], ['/std/mem/mod.mbr', 'fn read() = 1;'],
    ['/drivers/main.ember', ''], ['/drivers/mem.ember', 'fn read() = 2;'],
    ['/drivers/lib.mbr', 'fn get() = 3;'], [repo + '#/lib.mbr', 'fn remote() = 4;'],
    ['/mem.mbr', 'invalid'],
  ]);
  const entry = primaryEntry(files.keys());
  assert.equal(entry, '/drivers/main.ember');
  assert.equal(primaryEntry([...files.keys()].reverse()), entry);
  assert.equal(primaryEntry([...files.keys(), '/lib.mbr']), '/lib.mbr');
  files.delete(entry);
  const src = '@!repo(pkg, ' + repo + ')\nmod mem;\nfn main() { let x = mem::read() + lib::get() + pkg::remote() }';
  const b = compile(src, files, undefined, entry);
  assert.equal(b.error, undefined);
  assert.ok(b.program);
  assert.ok(b.included.has('/drivers/mem.ember'));
  assert.ok(b.included.has('/drivers/lib.mbr'));
  assert.ok(b.included.has(repo + '#/lib.mbr'));
  assert.equal(sourceSpan(b, b.definitions['mem::read']).file, '/drivers/mem.ember');
  files.set('/drivers/mem.ember', 'fn read() { missing() }');
  assert.equal(compile(src, files, undefined, entry).error?.at.file, '/drivers/mem.ember');
  files.delete('/drivers/mem.ember');
  assert.equal(compile(src, files, undefined, entry).error?.at.file, entry);
});
