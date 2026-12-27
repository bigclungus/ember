import {test} from 'node:test';
import assert from 'node:assert/strict';
import {compile, projectInput, projectPath, workspaceManifest, workspaceMembers} from './compiler.js';
import {memberEntries, primaryEntry, supported, workspaceTemplate} from './ide-files.js';
import {Op, request} from './toolchain.js';
import type {TestReport} from './test-worker.js';

const entry = '/sandbox/main.mbr';
const url = 'https://github.com/example/std.git';
const workspace = `[workspace]
members = ["sandbox", "./std/", "drivers"]
[[dependency-overrides]]
git = "https://github.com/Example/Std"
rev = "master"
path = "./std"
[[dependency-overrides]]
git = "https://github.com/example/drivers"
path = "./drivers"`;
const std = `struct Vector { n: Uint }
fn vector() = Vector { n: 7 }
fn get(v: Vector) = v.n`;
const main = `fn main() { let n = current::get(drivers::read()) }
@test fn works(){ assert(current::get(drivers::read()) == 7, "bad") }`;

function fixture() {
  return new Map([
    [workspaceManifest, workspace],
    ['/sandbox/ember.toml', `[dependencies]
current = {git="${url}"}
old = {git="${url}", rev="v0.1"}
drivers = {git="https://github.com/example/drivers", rev="v2"}`],
    ['/std/lib.ember', 'mod vec; export vec::*;'],
    ['/std/vec.mbr', std],
    ['/drivers/lib.mbr', `@!repo(base, ${url}, master)
fn read() = base::vector()
@test fn skipped(){ assert(false, "dependency test") }`],
    ['/unlisted/private.mbr', 'must stay out of the build'],
  ]);
}

test('opening the parent chooses member targets in order, templates round trip and unrelated projects stay isolated', () => {
  const paths = [...fixture().keys(), entry, '/main.mbr'];
  assert.ok(supported(workspaceManifest));
  const members = workspaceMembers(workspace);
  assert.deepEqual(members, ['sandbox', 'std', 'drivers']);
  assert.deepEqual(memberEntries(paths, members), [entry, '/std/lib.ember', '/drivers/lib.mbr']);
  assert.equal(primaryEntry(paths, members), entry);
  assert.equal(primaryEntry(paths), '/main.mbr');
  assert.deepEqual(workspaceMembers(workspaceTemplate(paths)), ['sandbox', 'drivers', 'std']);
  const files = fixture();
  assert.doesNotMatch(JSON.stringify(projectInput(main, files, entry).input), /private\.mbr/);
  const old = `@!repo(std, ${url})\nfn main(){ let n = std::vector() }`;
  assert.equal(compile(old, files, undefined, '/unlisted/main.mbr').missing, url+'#/lib.mbr');
  files.delete(workspaceManifest);
  assert.equal(compile(old, files, undefined, entry).missing, url+'#/lib.mbr');
});

test('manifest and legacy aliases share a local package, including in tests, expressions and diagnostics', () => {
  const files = fixture();
  const b = compile(main, files, undefined, entry);
  assert.ok(b.program, b.error?.message);
  assert.deepEqual([...b.included].sort(), ['/drivers/lib.mbr', '/std/lib.ember', '/std/vec.mbr']);
  assert.ok(b.origins.some(row => row.file === '/std/vec.mbr'));
  const {input} = projectInput(main, files, entry);
  const report = request<TestReport>(Op.Test, JSON.stringify(input));
  assert.deepEqual(report.diagnostics, []);
  assert.deepEqual(report.cases.map(c => c.name), ['works']);
  assert.equal(report.cases[0].failure, null);
  const probe = compile(main, files, 'current::get(drivers::read())', entry);
  assert.ok(probe.program, probe.error?.message);
  files.set('/std/vec.mbr', std.replace('v.n','v.unknown'));
  assert.equal(compile(main, files, undefined, entry).error?.at.file, '/std/vec.mbr');
  const test = request<TestReport>(Op.Test, JSON.stringify(projectInput(main, files, entry).input));
  assert.equal(projectPath(test.diagnostics[0].file!, '/sandbox'), '/std/vec.mbr');
});

test('a selective override leaves another revision remote with its own nominal type', () => {
  const files = fixture();
  const both = 'fn main(){ let n = current::get(old::vector()) }';
  assert.equal(compile(both, files, undefined, entry).missing, url+'@v0.1#/lib.mbr');
  files.set(url+'@v0.1#/lib.mbr', std);
  const bad = compile(both, files, undefined, entry);
  assert.match(bad.error!.message, /Vector/);
  assert.ok(!bad.missing);
  const ok = compile('fn main(){ let a = current::vector(); let b = old::vector() }', files, undefined, entry);
  assert.ok(ok.program, ok.error?.message);
  files.set(workspaceManifest, workspace.replace('rev = "master"', ''));
  const shared = compile(both, files, undefined, entry);
  assert.ok(shared.program, shared.error?.message);
  assert.ok(!shared.included.has(url+'@v0.1#/lib.mbr'));
});

test('Git identity uses resolved commit and repository, independent of alias or selector', () => {
  const files = fixture();
  files.delete(workspaceManifest);
  files.set(url+'#/lib.mbr', std);
  files.set(url+'@v0.1#/lib.mbr', std);
  const commits = new Map([[url, {commit: 'a'.repeat(40)}], [url+'@v0.1', {commit: 'a'.repeat(40)}]]);
  const build = () => compile('fn main(){ let n = current::get(old::vector()) }', files, undefined, entry, commits);
  const shared = build();
  assert.ok(shared.program, shared.error?.message);
  assert.equal(shared.included.size, 1);
  commits.set(url+'@v0.1', {commit: 'b'.repeat(40)});
  assert.match(build().error!.message, /Vector/);
  const fork = 'https://github.com/other/std.git';
  commits.set(fork, {commit: 'a'.repeat(40)});
  files.set(fork+'#/lib.mbr', std);
  files.set('/sandbox/ember.toml', `[dependencies]\ncurrent={git="${url}"}\nold={git="${fork}"}`);
  assert.match(build().error!.message, /Vector/);
});

test('a Git dependency can reach another overridden package and textual includes keep their guard', () => {
  const files = fixture();
  files.set(url+'@v0.1#/lib.mbr','fn useNew() = base::vector()');
  files.set(url+'@v0.1#/ember.toml', `[dependencies]\nbase={git="${url}"}`);
  files.set('/std/init.mbr', 'fn init() {}');
  const src = `@!repo(again, ${url})
@!include(again/init)
@!include(current/init)
fn main(){ init(); let n = current::get(old::useNew()) }`;
  const b = compile(src, files, undefined, entry);
  assert.ok(b.program, b.error?.message);
  assert.ok(b.included.has('/std/init.mbr'));
});

test('ambiguous, malformed and out-of-scope overrides point to ember.workspace.toml before fetching', () => {
  const files = fixture();
  for (const text of [
    workspace.replace('["sandbox"', '[bad'),
    workspace.replace('"./std/"', '"../std"'),
    workspace.replace('path = "./std"', 'path = "/std"'),
    workspace.replace('path = "./std"', 'path = "unlisted"'),
    workspace.replace('example/drivers', 'example/std'),
    workspace.replace('example/drivers', 'example/std').replace('path = "./drivers"', 'rev="master"\npath="./drivers"'),
    workspace.replace('dependency-overrides', 'overrides'),
  ]) {
    files.set(workspaceManifest, text);
    const b = compile(main, files, undefined, entry);
    assert.equal(b.error?.at.file, workspaceManifest, text);
    assert.equal(b.missing, undefined);
  }
});
