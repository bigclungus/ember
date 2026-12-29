import assert from 'node:assert/strict';
import test, {type TestContext} from 'node:test';
import {setImmediate as tick} from 'node:timers/promises';
import {createDock} from './chat.js';
import type {Message} from '../web/ide-relay.js';

type Dock = ReturnType<typeof createDock>;
type Edit = Parameters<Parameters<typeof createDock>[0]>[0]['edit'];
const connect = {action: 'connect', base: 'http://localhost:1234', token: 'test-token'} as const;
const ask = () => ({
  action: 'ask' as const, agent: true, model: 'sol-6.2', effort: 'medium',
  system: 'IDE instructions', question: 'Change the code', user: 'Change the code\nShared context (data): {}',
  history: [['old question', 'old reply']] as [string, string][],
  entry: 'main.mbr', files: [{path: 'main.mbr', code: '🍓 one', editable: true, line: 1}],
});
const call = (name: string, args: object) => ({
  id: name, type: 'function', function: {name, arguments: JSON.stringify(args)},
});
const proposal = call('propose', {path: '/main.mbr', before: 'one', after: 'two'});

async function replies(dock: Dock, id: number) {
  const events = [];
  for (let attempt = 0; attempt < 100; attempt++) {
    const raw = dock.poll(id);
    if (!raw) { await tick(); continue; }
    const event = JSON.parse(raw);
    events.push(event);
    if (event.Connected || event.Answer || event.Failure) return events;
  }
  assert.fail('missing final chat event');
}

async function setup(t: TestContext, turns: object[], receive: (edit: Edit) => void) {
  const posts: {messages: Message[]; tools?: object[]; model: string; reasoning_effort?: string}[] = [];
  t.mock.method(globalThis, 'fetch', async (input: URL | string, init: RequestInit) => {
    if (String(input).includes('ide-reference.json')) return Response.json(['Ember functions']);
    assert.equal(new Headers(init.headers).get('Authorization'), 'Bearer test-token');
    if (String(input).endsWith('/v1/models'))
      return Response.json({data: [{id: 'sol-6.2'}, {id: 'bad\nid'}, {id: ''}]});
    assert.equal(input, 'http://localhost:1234/v1/chat/completions');
    posts.push(JSON.parse(String(init.body)));
    return Response.json({choices: [{message: turns.shift()}]});
  });
  const dock = createDock(({edit}) => receive(edit));
  const connected = await replies(dock, Number(dock.request(connect)));
  assert.deepEqual(connected, [{Connected: [{base: 'http://localhost:1234/v1', hosted: false}, ['sol-6.2']]}]);
  t.after(() => dock.reset());
  return {dock, posts};
}

test('agent uses the GPUI prompt, streams activity and waits for acknowledged UTF-16 edits', async t => {
  const edits: Edit[] = [];
  const {dock, posts} = await setup(t, [
    {content: 'Reading', reasoning_summary: 'Checking', tool_calls: [
      call('read', {path: '/main.mbr', line: '1'}), proposal,
      call('search', {query: 'two'}), call('reference', {query: 'functions'}),
    ]},
    {content: 'Finished'},
  ], edit => edits.push(edit));
  const id = Number(dock.request(ask()));
  await tick();
  assert.equal(posts.length, 1);
  assert.equal(posts[0].model, 'sol-6.2');
  assert.equal(posts[0].reasoning_effort, 'medium');
  assert.ok(posts[0].tools?.length);
  assert.deepEqual(posts[0].messages.map(m => m.content),
    ['IDE instructions', 'old question', 'old reply', ask().user]);
  assert.equal(edits.length, 1);
  const edit = edits[0];
  assert.ok(dock.valid(edit.id));
  assert.deepEqual(edit, {
    id: edit.id, path: 'main.mbr', original: '🍓 one', changed: '🍓 two', start: 3, end: 6, after: 'two',
  });
  dock.result({id: edit.id, error: ''});
  assert.equal(dock.valid(edit.id), false);
  const events = await replies(dock, id);
  assert.deepEqual(events.slice(0, 4), [
    'Turn', {Progress: 'Waiting for RelayPool…'}, {Summary: 'Checking'}, {Text: 'Reading'},
  ]);
  assert.ok(events.some(e => e.ToolStart === 'Write main.mbr'));
  assert.ok(events.some(e => e.ToolEnd?.[0] === 'Applied'));
  assert.deepEqual(events.at(-1), {Answer: ['Change the code', 'Finished']});
  assert.deepEqual(posts[1].messages.filter(m => m.role === 'tool').map(m => m.content), [
    'main.mbr:1 🍓 one', 'Edited main.mbr in the editor.', 'main.mbr:1 🍓 two', 'Ember functions\n\n',
  ]);
});

test('failed writes leave tool reads unchanged and pending writes cannot outlive cancellation', async t => {
  const edits: Edit[] = [];
  const {dock, posts} = await setup(t, [
    {tool_calls: [proposal, call('read', {path: 'main.mbr', line: '1'})]},
    {content: 'No changes'},
    {tool_calls: [proposal]},
    {tool_calls: [proposal]},
  ], edit => edits.push(edit));
  const failed = Number(dock.request(ask()));
  await tick();
  dock.result({id: edits[0].id, error: 'File changed'});
  assert.ok((await replies(dock, failed)).some(e => e.ToolEnd?.[1] === false));
  assert.equal(posts[1].messages.at(-1)?.content, 'main.mbr:1 🍓 one');
  for (const reset of [false, true]) {
    const id = Number(dock.request(ask()));
    await tick();
    const edit = edits.at(-1)!;
    assert.ok(dock.valid(edit.id));
    if (reset) dock.reset();
    else dock.request({action: 'cancel', id});
    assert.equal(dock.valid(edit.id), false);
    dock.result({id: edit.id, error: ''});
    await tick();
  }
  assert.equal(posts.length, 4);
  assert.ok((await replies(dock, Number(dock.request(ask())))).at(-1).Failure);
});

test('Ask sends reference material without tools and rejects unsolicited model writes', async t => {
  const edits: Edit[] = [];
  const {dock, posts} = await setup(t, [{tool_calls: [proposal]}], edit => edits.push(edit));
  const events = await replies(dock, Number(dock.request({...ask(), agent: false, files: []})));
  assert.equal(posts[0].tools, undefined);
  assert.match(posts[0].messages[0].content, /Ember functions/);
  assert.ok(events.at(-1).Failure);
  assert.equal(edits.length, 0);
  dock.request({action: 'disconnect'});
  assert.ok((await replies(dock, Number(dock.request(ask())))).at(-1).Failure);
});

test('agent runs a relative workspace entry in the isolated compiler worker', async t => {
  let payload: unknown;
  let workerPath = '';
  class FakeWorker {
    onmessage?: (message: object) => void;
    constructor(url: URL) {
      workerPath = url.pathname;
      queueMicrotask(() => this.onmessage?.({data: null}));
    }
    postMessage(message: unknown) {
      payload = message;
      this.onmessage?.({data: 'Isolated CPU (no peripherals) · Program halted. Load / reset to run again.'});
    }
    terminate() {}
  }
  const original = Object.getOwnPropertyDescriptor(globalThis, 'Worker');
  Object.defineProperty(globalThis, 'Worker', {configurable: true, value: FakeWorker});
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'Worker', original);
    else Reflect.deleteProperty(globalThis, 'Worker');
  });
  const {dock, posts} = await setup(t, [
    {tool_calls: [call('check', {language: 'run', source: ''})]}, {content: 'Done'},
  ], () => assert.fail('unexpected edit'));
  const events = await replies(dock, Number(dock.request(ask())));
  assert.match(workerPath, /\/ide-check\.js$/);
  assert.deepEqual(payload, {
    files: [['/main.mbr', '🍓 one']], entry: '/main.mbr', language: 'run', source: '',
  });
  assert.ok(events.some(e => e.ToolStart === 'Run on isolated CPU'));
  assert.ok(events.some(e => e.ToolEnd?.[0] === 'Passed'));
  assert.match(posts[1].messages.at(-1)!.content, /Program halted/);
});
