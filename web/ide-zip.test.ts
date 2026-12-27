import { test } from 'node:test';
import assert from 'node:assert/strict';
import { unzipSync } from 'fflate';
import { workspaceZip } from './ide-zip.js';

test('workspace ZIP retains relative paths, empty files, UTF-8, BOM and line endings', () => {
  const files = new Map([
    ['/src/main.mbr', '\uFEFFfn main() {}\r\n'],
    ['/examples/main.mbr', ''],
    ['/src/ember.toml', '[dependencies]\n'],
    ['/src/ember.lock', 'version = 1\n'],
    ['/board.toml', '# hand-edited\nhz = 27_000_000\n'],
    ['/devices/écran.ts', '// 🖥️'],
  ]);
  const saved = unzipSync(workspaceZip(files));
  assert.equal(Object.keys(saved).length, files.size);
  for (const [path, text] of files)
    assert.deepEqual(saved[path.slice(1)], new TextEncoder().encode(text));
});

test('ZIP rejects paths that could escape the extraction folder or overwrite a directory', () => {
  for (const p of ['//tmp/test.mbr', '/../test.ts', '/src/../test.mbr', '/C:/test.ts', '/a\\b.ts', 'foo.mbr'])
    assert.throws(() => workspaceZip(new Map([[p, '']])), /path/);
  assert.throws(() => workspaceZip(new Map([['/test.ts', ''], ['/test.ts/main.mbr', '']])), /file and a folder/);
  assert.throws(() => workspaceZip(new Map()), /no workspace files/);
});
