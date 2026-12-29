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

test('GPUI is the only editor, including on older bookmarks', async t => {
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
  assert.equal((await get('/next?from=ide')).headers.location, './next/?from=ide');
  assert.equal((await get('/classic?from=ide')).headers.location, './?from=ide');
  const mount = 'https://example.org/ember/';
  const root = (await get('/')).body.toString();
  const key = root.match(/app\.js\?v=([\da-f]{16})/)?.[1];
  assert.ok(key);
  for (const path of ['/','/next/']) {
    const html=(await get(path)).body.toString();
    assert.doesNotMatch(html,/preview|classic|monaco|ide\.js/i);
    // Safari can tint the status area from the page or the declared theme.
    const tint = html.match(/<meta name="theme-color" content="(#[a-f0-9]{6})">/)?.[1];
    assert.ok(tint);
    assert.ok(html.includes('--shell:' + tint));
    assert.match(html, /body,html\s*\{\s*background:var\(--shell\)/);
    assert.match(html, /main\s*\{[^}]*background:var\(--shell\)/);
    const base = new URL(html.match(/<base href="([^"]+)"/)![1], mount + path.slice(1));
    assert.equal(base.href, mount + 'next/');
    const script = html.match(/<script type="module" src="([^"]+)"/)![1];
    assert.equal(new URL(script,base).href,mount+'next/app.js?v='+key);
  }
  assert.equal((await get('/classic/?from=ide')).headers.location, '../?from=ide');
  for (const file of ['/ide.js','/ide-frames.js','/vs/loader.js','/vs/editor/editor.main.js','/next/chat.html','/next/chat.js','/ide-chat.js','/ide-relay.js','/next/hardware.css','/hardware.js','/ide.css']) {
    assert.equal((await get(file)).status,404,file);
  }
  assert.equal((await get('/next/signal')).status,403);
  assert.equal((await get('/classic/signal')).status,403); // Signaling requires JSON POST.
  assert.equal((await get('/signal')).status,403);
  assert.equal((await get('/relay/models')).status,401);
  assert.equal((await get('/relay/responses')).status,401);
  assert.equal((await get('/connected')).status,200);
  for (const file of ['app.js','worker.js','ember_next.js','ember.png','font-license.txt']) {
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
