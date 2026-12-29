import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { matchesGlob } from 'node:path';
import { createHash } from 'node:crypto';
import { watch } from './retry-mac.mjs';
import { attachMac } from './attach-mac.mjs';

test('browser changes skip native builds but embedded web sources still build', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/ide.yml', import.meta.url), 'utf8');
  const rules = [...yaml.matchAll(/^      - '(.+)'$/gm)].map(m => m[1]);
  const native = path => rules.reduce((enabled, rule) =>
    matchesGlob(path,rule.replace(/^!/,'')) ? !rule.startsWith('!') : enabled,false);
  for (const p of ['next/index.html','next/preview.test.ts','next/smoke.mjs','next/src/browser.rs',
                   'web/app.ts','web/peer-net.ts','deploy/rooms.mts'])
    assert.equal(native(p),false,p);
  for (const p of ['ide/src/ui.rs','next/src/shell.rs','web/sdk.ts','web/board-example.ts','web/templates/counter.ts',
                   'web/ide-toml-schema.json','web/ide-files.ts','deploy/template-sources.mts',
                   'compiler/src/lib.rs','src/lib.rs','ide/Cargo.lock','.github/workflows/ide.yml'])
    assert.equal(native(p),true,p);
});

const lost = {id:42, name:'macos-arm64', conclusion:'cancelled', runner_id:0, steps:[]};
const unavailable = 'The job was not acquired by Runner of type hosted even after multiple attempts';
function simulate(job = lost, message = unavailable, next = () => job) {
  let attempt = 1;
  const actions = [];
  const api = (path, method) => {
    if (path === 'actions/runs/17') return {status:'completed',run_attempt:attempt};
    if (path === 'actions/runs/17/attempts/'+attempt+'/jobs')
      return {jobs:[attempt === 1 ? job : next(attempt)]};
    if (path === 'check-runs/42/annotations') return [{message}];
    if (path === 'actions/jobs/42/rerun' && method === 'POST') {
      actions.push('retry'); attempt++; return;
    }
    throw Error('Unexpected request '+path);
  };
  return watch(17, api, async seconds => actions.push(seconds)).then(() => actions);
}

test('reruns only the unassigned Mac job and caps backoff', async () => {
  assert.deepEqual(await simulate(),[60,'retry',240,'retry',600,'retry']);
  assert.deepEqual(await simulate(lost,unavailable,()=>({...lost,runner_id:123,conclusion:'success'})),[60,'retry']);
  for (const patch of [{name:'linux-x64'},{runner_id:34},{steps:[{}]},{conclusion:'failure'}])
    assert.deepEqual(await simulate({...lost,...patch}),[]);
  assert.deepEqual(await simulate(lost,'The run was canceled by a user.'),[]);
});

test('late Mac assets only attach to the same commit, once, without replacing binaries', () => {
  const sha = '1'.repeat(40), tag = 'ide-v0.1.22', zip = 'Ember-macos-arm64.zip';
  const files = new Map([['Ember-linux-x64.tar.gz','a'],['Ember-windows-x64.exe','b'],['SHA256SUMS','original']]);
  const writes = [];
  const client = {
    commit: () => sha,
    assets: () => [...files].map(([name,digest]) => ({name,digest:'sha256:'+createHash('sha256').update(digest).digest('hex')})),
    upload(name, data) {
      writes.push(name);
      if (name === zip) assert.ok(!files.has(name));
      files.set(name, data ?? 'c');
    },
  };
  assert.throws(()=>attachMac(client,tag,'2'.repeat(40)), /commit/);
  assert.deepEqual(writes,[]);
  attachMac(client,tag,sha);
  assert.deepEqual(writes,[zip,'SHA256SUMS']);
  assert.ok(files.get('SHA256SUMS').includes(createHash('sha256').update('c').digest('hex')+'  '+zip));
  attachMac(client,tag,sha);
  assert.deepEqual(writes,[zip,'SHA256SUMS']);
  files.delete('SHA256SUMS');
  attachMac(client,tag,sha);
  assert.deepEqual(writes,[zip,'SHA256SUMS','SHA256SUMS']);
});
