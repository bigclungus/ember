import assert from 'node:assert/strict';
import test, {type TestContext} from 'node:test';
import {setImmediate as tick} from 'node:timers/promises';
import {createDock} from './chat.js';

type Dock = ReturnType<typeof createDock>;
const connect = {action: 'connect', base: 'http://localhost:1234', token: 'test-token'} as const;
const body = {model: 'sol-6.2', stream: true, input: [{role: 'user', content: 'Read main.mbr'}]};
const post = JSON.stringify({action: 'responses', body});
const line = JSON.stringify({action: 'line'});
const sse = (stream: ReadableStream<Uint8Array>) =>
  new Response(stream, {headers: {'Content-Type': 'text/event-stream; charset=utf-8'}});

async function reply(dock: Dock, id: number) {
  for (let i = 0; i < 100; i++) {
    const raw = dock.poll(id);
    if (raw) return JSON.parse(raw);
    await tick();
  }
  assert.fail('Missing connection result');
}

async function setup(t: TestContext, ...responses: Response[]) {
  const posts: unknown[] = [];
  t.mock.method(globalThis, 'fetch', async (input: URL | string, init: RequestInit) => {
    assert.equal(init.redirect, 'error');
    const authorization = new Headers(init.headers).get('Authorization');
    if (String(input).includes('ide-reference.json')) {
      assert.equal(authorization, null);
      return Response.json(['Ember functions', 'CPU registers']);
    }
    assert.equal(authorization, 'Bearer test-token');
    assert.equal(init.credentials, 'omit');
    assert.equal(init.referrerPolicy, 'no-referrer');
    assert.equal(init.cache, 'no-store');
    if (String(input).endsWith('/v1/models'))
      return Response.json({data: [{id: 'sol-6.2'}, {id: 'bad\nid'}, {id: ''}]});
    assert.equal(input, 'http://localhost:1234/v1/responses');
    assert.equal(init.method, 'POST');
    posts.push(JSON.parse(String(init.body)));
    return responses.shift() ?? assert.fail('Unexpected request');
  });
  const dock = createDock();
  t.after(() => dock.reset());
  const connected = await reply(dock, Number(dock.request(connect)));
  assert.deepEqual(connected, {Connected: [{base: 'http://localhost:1234/v1', hosted: false}, ['sol-6.2']]});
  const id = Number(dock.request({action: 'begin'}));
  assert.ok(id);
  assert.equal(posts.length, 0);
  return {dock, posts, id};
}

test('begin is idle and Responses passes the Rust payload and raw JSON through once', async t => {
  const raw = ' { "status": "completed", "output": [{"type": "function_call"}] }\n';
  const {dock, posts, id} = await setup(t, new Response(raw));
  assert.equal(dock.poll(id), '');
  assert.equal(await dock.io(id, post), raw);
  assert.deepEqual(posts, [body]);
  await assert.rejects(dock.io(id, line), /No active relay stream/);
  dock.request({action: 'disconnect'});
  await assert.rejects(dock.io(id, post), /stopped/);
  const next = Number(dock.request({action: 'begin'}));
  await assert.rejects(dock.io(next, post), /Connect/);
  assert.equal(posts.length, 1);
});

test('HTTP 400 is typed for Pi without echoing error bodies or retrying in fetch', async t => {
  const {dock, posts, id} = await setup(t,
    new Response(null, {status: 400}),
    Response.json({error:{param:'input[2]', code:'invalid_encrypted_content', message:'private data'}}, {status:400}),
    new Response('x'.repeat(16_385), {status:400}));
  for (const param of [undefined, 'input[2]', undefined]) {
    await assert.rejects(dock.io(id, post), err => {
      assert.equal((err as Error).name, 'RelayBadRequest');
      assert.equal((err as Error).message, 'RelayPool HTTP 400');
      assert.equal((err as {param?:string}).param, param);
      assert.equal((err as {code?:string}).code, param && 'invalid_encrypted_content');
      return true;
    });
  }
  assert.equal(posts.length, 3);
});

test('SSE pulls preserve split UTF-8, skip metadata and empty data, and flush the last line', async t => {
  const bytes = new TextEncoder().encode(': keepalive\r\nevent: delta\ndata:  \r\ndata: {"delta":"🍓"}\r\ndata:[DONE]');
  const split = bytes.indexOf(0xf0) + 1;
  const response = sse(new ReadableStream({
    start(c) {
      c.enqueue(bytes.slice(0, split));
      c.enqueue(bytes.slice(split));
      c.close();
    },
  }));
  const {dock, id} = await setup(t, response);
  assert.equal(await dock.io(id, post), 'sse');
  assert.equal(await dock.io(id, line), 'data: {"delta":"🍓"}');
  assert.equal(await dock.io(id, line), 'data:[DONE]');
  assert.equal(await dock.io(id, line), '');
  assert.equal(response.body!.locked, false);
});

test('next turns retire unfinished readers and cancellation releases pending reads without disconnecting', async t => {
  let canceled = 0;
  const open = () => sse(new ReadableStream({
    start(c) { c.enqueue(new TextEncoder().encode('data: {"type":"response.completed"}\n')); },
    cancel() { canceled++; },
  }));
  const first = open(), second = open();
  const {dock, id} = await setup(t, first, second, new Response('{}'));
  assert.equal(await dock.io(id, post), 'sse');
  assert.match(await dock.io(id, line), /response.completed/);
  assert.equal(await dock.io(id, post), 'sse');
  assert.equal(canceled, 1);
  assert.equal(first.body!.locked, false);
  assert.match(await dock.io(id, line), /response.completed/);
  const pending = dock.io(id, line);
  await assert.rejects(dock.io(id, line), /pending/);
  dock.request({action: 'cancel', id});
  await assert.rejects(pending, {name: 'AbortError'});
  assert.equal(canceled, 2);
  assert.equal(second.body!.locked, false);
  await assert.rejects(dock.io(id, post), /stopped/);
  const next = Number(dock.request({action: 'begin'}));
  dock.request({action: 'cancel', id});
  assert.equal(await dock.io(next, post), '{}');
  dock.reset();
  await assert.rejects(dock.io(next, post), /stopped/);
});

test('relay budgets count bytes across events and never echo HTTP error bodies', async t => {
  const huge = new TextEncoder().encode('🍓'.repeat(500_000));
  const stream = sse(new ReadableStream({
    start(c) {
      c.enqueue(new TextEncoder().encode('data: 1\n'));
      c.enqueue(huge);
      c.close();
    },
  }));
  const {dock, id} = await setup(t, stream, new Response('🍓'.repeat(500_001)),
    new Response('private data', {status: 401}), Response.redirect('https://example.org'));
  assert.equal(await dock.io(id, post), 'sse');
  assert.equal(await dock.io(id, line), 'data: 1');
  await assert.rejects(dock.io(id, line), /too large/);
  await assert.rejects(dock.io(id, post), /too large/);
  await assert.rejects(dock.io(id, post), (e: Error) => /401/.test(e.message) && !e.message.includes('private data'));
  await assert.rejects(dock.io(id, post), /302/);
});

test('connection rejects non-loopback HTTP, embedded credentials and invalid tokens before fetch', async t => {
  const network = t.mock.method(globalThis, 'fetch', () => assert.fail('Unexpected network request'));
  const dock = createDock();
  for (const overrides of [{base: 'http://example.org'}, {base: 'https://user@example.org'}, {token: 'bad\ntoken'}]) {
    const result = await reply(dock, Number(dock.request({...connect, ...overrides})));
    assert.ok(result.Failure);
  }
  assert.equal(network.mock.callCount(), 0);
});

test('reference search respects the caller budget and never sends credentials to documentation', async t => {
  const {dock, id, posts} = await setup(t);
  const reference = (query: string) => dock.io(id, JSON.stringify({action: 'reference', query, limit: 10}));
  assert.equal(await reference('functions'), 'Ember func');
  assert.equal(await reference('rhubarb'), '');
  assert.equal(posts.length, 0);
});

test('isolated compiler maps relative entries, reports native status and terminates on cancel', async t => {
  const checks: unknown[] = [];
  const outputs = ['Isolated CPU (no peripherals) · Program halted. Load / reset to run again.',
    'Assembled 12 words', 'Compiled. EmberASM excerpt\nhalt', 'Assembled 1 words',
    'Isolated CPU (no peripherals) · Simulation instruction limit reached.'];
  let terminated = 0;
  class FakeWorker {
    onmessage?: (message: object) => void;
    constructor(url: URL) {
      assert.match(url.pathname, /\/ide-check\.js$/);
      queueMicrotask(() => this.onmessage?.({data: null}));
    }
    postMessage(message: unknown) {
      checks.push(message);
      if (outputs.length) this.onmessage?.({data: outputs.shift()});
    }
    terminate() { terminated++; }
  }
  const original = Object.getOwnPropertyDescriptor(globalThis, 'Worker');
  Object.defineProperty(globalThis, 'Worker', {configurable: true, value: FakeWorker});
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'Worker', original);
    else Reflect.deleteProperty(globalThis, 'Worker');
  });
  const {dock, id} = await setup(t);
  const check = (language: string, source = '') => dock.io(id, JSON.stringify({
    action: 'check', language, source, entry: 'app/main.mbr',
    files: [{path: 'app/main.mbr', code: 'fn main() {}'}, {path: 'boot.s', code: 'halt'}],
  }));
  assert.match(await check('run'), /^Finished app\/main.mbr.*Program halted/);
  assert.match(await check('build', 'boot.s'), /^Built boot.s/);
  assert.equal(await check('ember', 'fn example() {}'), 'Compiled\nhalt');
  assert.equal(await check('asm', 'halt'), 'Assembled 1 words');
  assert.doesNotMatch(await check('run'), /^Finished/);
  assert.deepEqual(checks[0], {
    language: 'run', source: '', entry: '/app/main.mbr',
    files: [['/app/main.mbr', 'fn main() {}'], ['/boot.s', 'halt']],
  });
  assert.deepEqual(checks[2], {
    language: 'ember', source: 'fn example() {}', entry: '/app/main.mbr', files: [['/boot.s', 'halt']],
  });
  await assert.rejects(check('run', 'missing.mbr'), /outside/);
  await assert.rejects(check('asm', 'x'.repeat(50_001)), /too large/);
  const pending = check('run');
  await tick();
  dock.request({action: 'cancel', id});
  await assert.rejects(pending, {name: 'AbortError'});
  assert.equal(terminated, 6);
});
