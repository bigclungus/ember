// Exercise the deployment server and the actual staged UI, including its Wasm MIME type.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { request } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { brotliDecompressSync } from 'node:zlib';

test('the native preview and original IDE coexist under the same app prefix', async t => {
  const dir = await mkdtemp(path.join(tmpdir(), 'ember-next-'));
  const socketPath = path.join(dir, 'test.sock');
  const server = spawn(process.execPath, ['dist/server.mjs'], { env: { SOCKET_PATH: socketPath } });
  t.after(async () => { server.kill(); await rm(dir, { recursive: true, force: true }); });
  const get = (pathname: string, br = false) =>
    new Promise<{status: number, headers: import('node:http').IncomingHttpHeaders, body: Buffer}>((resolve,reject) => {
      const headers = {'accept-encoding':br ? 'br, gzip' : 'identity'};
      request({ socketPath, path: pathname, headers }, res => {
        const chunks: Buffer[]=[];
        res.on('data',chunk => chunks.push(chunk));
        res.on('error',reject);
        res.on('end',() => resolve({status: res.statusCode!, headers:res.headers, body:Buffer.concat(chunks)}));
      }).on('error',reject).end();
    });
  for(let i=0;i<100;i++) {
    if(await get('/healthz').catch(()=>null)) break;
    await sleep(50);
  }
  assert.match((await get('/')).body.toString(),/ide\.js/);
  assert.equal((await get('/next?from=ide')).headers.location, './next/?from=ide');
  const preview = (await get('/next/')).body.toString();
  assert.match(preview,/app\.js\?v=[\da-f]{16}/);
  assert.doesNotMatch(preview,/monaco|ide\.js/);
  for (const file of ['app.js','worker.js','chat.html','chat.js','ember_next.js','ember.png','font-license.txt']) {
    assert.equal((await get('/next/'+file)).status,200,file);
  }
  assert.equal((await get('/next/Cargo.toml')).status,404);
  const wasm = await get('/next/ember_next_bg.wasm');
  assert.equal(wasm.headers['content-type'],'application/wasm');
  assert.equal(wasm.body.readUInt32BE(),0x0061736d);
  const compressed = await get('/next/ember_next_bg.wasm',true);
  assert.equal(compressed.headers['content-encoding'],'br');
  assert.ok(brotliDecompressSync(compressed.body).equals(wasm.body));
  assert.ok((await get('/next/ember_cpu_web.wasm')).body.equals((await get('/ember_cpu_web.wasm')).body));
});
