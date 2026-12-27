import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('compiler-update.mjs',import.meta.url));
test('a compiler update gets one IDE release, including across batched and repeated pushes', t => {
  const cwd = mkdtempSync(join(tmpdir(),'ember-release-'));
  t.after(() => rmSync(cwd,{force:true, recursive:true}));
  const run = (cmd, ...args) => execFileSync(cmd,args,{cwd,encoding:'utf8'}).trim();
  const git = (...args) => run('git',...args);
  const prepare = () => run(process.execPath, script);
  const write = (path,text) => writeFileSync(join(cwd, path), text);
  const read = path => readFileSync(join(cwd,path),'utf8');
  const commit = () => {
    git('add','.');
    git('-c','user.name=Ember','-c','user.email=ember@example.invalid','commit','-qm','test');
  };
  git('init','-q','-b','main');
  for (const d of ['compiler/src','ide','next']) mkdirSync(join(cwd,d),{recursive:true});
  const pkg = (name,version) => 'name = "' + name + '"\nversion = "' + version + '"\n';
  const compiler = pkg('ember-compiler','0.1.2');
  const ide = pkg('ember-ide','0.1.9');
  write('compiler/Cargo.toml','[package]\n'+compiler);
  write('ide/Cargo.toml','[package]\n'+ide);
  write('ide/CHANGELOG.md','# Releases\n\n## 0.1.9\n\n- Initial\n');
  for (const file of ['Cargo.lock','next/Cargo.lock','ide/Cargo.lock'])
    write(file,'[[package]]\n'+compiler+(file.startsWith('ide/') ? '\n[[package]]\n'+ide : ''));
  commit();
  write('compiler/tests.md','No runtime changes');
  commit();
  assert.equal(prepare(),'0.1.9');
  write('compiler/Cargo.toml','[package]\n'+pkg('ember-compiler','0.1.3'));
  commit();
  write('README.md','later push');
  commit();
  assert.equal(prepare(),'0.1.10');
  assert.match(read('ide/CHANGELOG.md'), /## 0.1.10\n\n- .*emberc 0.1.3/);
  for (const file of ['Cargo.lock','next/Cargo.lock','ide/Cargo.lock'])
    assert.ok(read(file).includes(pkg('ember-compiler','0.1.3')));
  assert.ok(read('ide/Cargo.lock').includes(pkg('ember-ide','0.1.10')));
  commit();
  assert.equal(prepare(),'0.1.10');
  assert.equal(git('status','--porcelain'),'');
  write('compiler/src/lib.rs','// improved compiler');
  commit();
  assert.equal(prepare(),'0.1.11');
  commit();
  write('compiler/src/lib.rs','// another change');
  write('ide/Cargo.toml','[package]\n'+pkg('ember-ide','0.2.0'));
  commit();
  assert.equal(prepare(),'0.2.0');
  assert.equal(git('status','--porcelain'),'');
});
