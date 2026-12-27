import { test } from 'node:test';
import assert from 'node:assert/strict';
import { compile, projectInput } from './compiler.js';
import { Op, request } from './toolchain.js';
import { configPaths, projectBoard, readLock, writeLock, browserProject, storageKey, supported } from './ide-files.js';
import { boardPath, boardText, emptyBoard, starter, legacyBoardKey } from './board.js';
import { Libraries } from './github.js';
import type { TestReport } from './test-worker.js';

test('only the welcome project ships with a board and TOML supersedes legacy JSON', () => {
  const storage = new Map<string,string>();
  const s = { getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string,v: string) => { storage.set(k,v); } };
  const welcome = browserProject(s);
  assert.equal(new Map(welcome.files).get(boardPath), boardText(starter()));
  const empty = {version: 2, files: [], tabs: [], breakpoints: [], active: ''} as const;
  s.setItem(storageKey, JSON.stringify(empty));
  s.setItem(legacyBoardKey, JSON.stringify(starter()));
  const project = browserProject(s);
  assert.deepEqual(projectBoard(project, s), { board: undefined, text: undefined });
  project.files.push(['/board.json', JSON.stringify(starter())]);
  assert.equal(projectBoard(project).text, boardText(starter()));
  project.files.push([boardPath, boardText(emptyBoard())]);
  assert.deepEqual(projectBoard(project).board, emptyBoard());
  project.files[1][1] = 'invalid';
  assert.deepEqual(projectBoard(project), { text: 'invalid', board: undefined });
  const source = '# keep this comment\n' + boardText(emptyBoard()).replace('50000', '27_000_000');
  project.files[1][1] = source;
  assert.equal(projectBoard(project).text, source);
  assert.equal(projectBoard(project).board?.hz, 27000000);
});

test('manifest paths follow the selected entry and local modules keep physical locations and test scope', () => {
  assert.equal(configPaths('').manifest, '/ember.toml');
  assert.equal(configPaths('/app/lib.mbr').lock, '/app/ember.lock');
  assert.ok(supported('/app/ember.toml') && supported('/app/ember.lock') && !supported('/other.toml'));
  const files = new Map([
    ['/ember.toml', 'invalid'],
    ['/app/ember.toml', '[dependencies]\ndrivers = { path = "./drivers" }'],
    ['/app/drivers/lib.ember', 'mod sub; export sub::read;\n@test fn hidden(){ assert(false, "not a project test"); }'],
    ['/app/drivers/sub/mod.mbr', 'fn read() = 17;'],
    ['/app/drivers/init.mbr', 'fn init() {}'],
  ]);
  const entry = '/app/main.mbr';
  const src = '@!include(drivers/init)\nuse drivers::read; fn main(){init();}\n@test fn check(){ assert(read()==17, "read failed"); }';
  const out = compile(src, files, undefined, entry);
  assert.ok(out.program, out.error?.message);
  for (const path of ['/app/drivers/lib.ember', '/app/drivers/sub/mod.mbr', '/app/drivers/init.mbr']) {
    assert.ok(out.included.has(path));
    assert.ok(out.origins.some(row => row.file === path));
  }
  const report = request<TestReport>(Op.Test, JSON.stringify(projectInput(src, files, entry).input));
  assert.deepEqual(report.diagnostics, []);
  assert.deepEqual(report.cases.map(c => c.name), ['check']);
  assert.equal(report.cases[0].failure, null);
  files.set('/app/drivers/sub/mod.mbr','fn read() = missing();');
  assert.equal(compile(src, files, undefined, entry).error?.at.file, '/app/drivers/sub/mod.mbr');
});

test('manifest errors point at the manifest, and existing aliases cannot silently change revisions', () => {
  const files = new Map<string,string>();
  const url = 'https://github.com/example/driver.git';
  for (const dep of ['{path="../sibling"}', '{path="/absolute"}', '{git="file:///tmp/a"}', '{path="a", rev="dev"}', '{']) {
    files.set('/ember.toml', '[dependencies]\nkit = ' + dep);
    assert.equal(compile('fn main(){}', files).error?.at.file, '/ember.toml');
  }
  files.set('/ember.toml', '[dependencies]\nkit = {git="https://github.com/Example/Driver", rev="release/v1"}');
  assert.equal(compile('fn main(){kit::read();}', files).missing, url+'@release/v1#/lib.mbr');
  assert.match(compile('@!repo(kit, '+url+')\nfn main(){}', files).error!.message, /alias kit/);
});

test('lock round trip pins requests to the commit even when the branch moves', async t => {
  const url='https://github.com/example/driver.git@HEAD', commit='b'.repeat(40);
  const lock = new Map([[url,commit]]);
  assert.deepEqual(readLock(writeLock(lock)),lock);
  assert.throws(() => readLock(writeLock(new Map([[url, 'main']]))), /SHA/);
  assert.throws(() => readLock(writeLock(new Map([[url.replace('HEAD','a'.repeat(40)),commit]]))), /mismatch/);
  const calls:string[]=[];
  t.mock.method(globalThis, 'fetch', async (endpoint: string) => {
    calls.push(endpoint);
    return Response.json({sha: 'a'.repeat(40), commit:{tree:{sha:commit}}});
  });
  const libs = new Libraries(new Map(),readLock(writeLock(lock)));
  await assert.rejects(libs.load(url+'#/lib.mbr'), /mismatch/);
  assert.deepEqual(calls, ['https://api.github.com/repos/example/driver/commits/'+commit]);
});
