import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { chatDefaults, endpoint, completion, readScope, searchDocs, replacement, workspaceContext, runChat, type Message } from './ide-relay.js';
import { compile, sourceSpan } from './compiler.js';
import { metadata } from './toolchain.js';
import { check } from "./ide-check.js";

test('RelayPool allows secure endpoints and local loopback only, with no URL credentials', () => {
  assert.equal(endpoint('https://relay.example/'), 'https://relay.example/v1');
  assert.equal(endpoint('http://127.0.0.1:11458/v1/'), 'http://127.0.0.1:11458/v1');
  for (const url of [
    'https://person:hi@relay.example',
    'https://relay.example/?token=x',
    'http://relay.example',
    'javascript:alert(1)',
  ])
    assert.throws(() => endpoint(url));
});
test('Agent reads only the shared excerpt with original numbering and proposes exact unique edits', () => {
  const a = { path: '/math.mbr', line: 19, editable: true, code: 'fn answer() = 42\nfn call() = answer()' };
  assert.match(readScope([a], 'search', { query: 'call' }), /math.mbr:20/);
  assert.doesNotMatch(readScope([a], 'read', { path: '/private', line: '1' }), /42/);
  assert.throws(() => replacement(a, 'fn', 'func'));
  assert.throws(() => replacement({ ...a, editable: false }, '42', '1'));
  assert.equal(replacement(a, '42', '0').offset, a.code.indexOf('42'));
});
test('RelayPool streaming reconstructs fragmented tools, outputs only visible content and rejects truncation', async () => {
  const data = (delta: object) => 'data: ' + JSON.stringify({ choices: [{ delta }] }) + '\r\n\r\n';
  const stream = (s: string) => new Response(s, { headers: { 'content-type': 'text/event-stream' } });
  const text =
    data({ content: 'done', reasoning_content: 'hidden' }) +
    data({ tool_calls: [{ index: 0, id: 'a', function: { name: 'read', arguments: '{"line":' } }] }) +
    data({ tool_calls: [{ index: 0, function: { arguments: '"7"}' } }] });
  let out = '';
  const result = await completion(stream(text + 'data: [DONE]'), (s) => (out += s));
  assert.equal(out, 'done');
  assert.equal(result.tool_calls![0].function.arguments, '{"line":"7"}');
  await assert.rejects(
    completion(stream(text), () => {}),
    /interrupted/,
  );
});
test('Packaged reference, worker and language metadata belong to this build', async () => {
  const parts = JSON.parse(await readFile('dist/ide-reference.json', 'utf8'));
  for (const title of ['Functions and values', 'Project dependencies', 'Accessing a static from EmberASM',
    'Instructions', 'EmberCPU encoding', 'Keyboard driver', 'Live collaboration']) {
    assert.ok(parts.some((part: string) => part.startsWith(title + '\n')), title);
  }
  assert.match(searchDocs(parts, 'slice pointer', 6000), /slice/i);
  assert.match(searchDocs(parts, '@conf:noStack', 6000), /@conf:noStack/);
  assert.ok(metadata.ops.includes('MOV') && metadata.keywords.includes('fn'));
  const js = await readFile('dist/ide-chat.js', 'utf8');
  const version = js.match(/ide-check.js\?v=(\w+)/)![1];
  for (const file of ['ide-check', 'ide-chat'])
    assert.ok((await readFile('dist/' + file + '.js', 'utf8')).includes('?v=' + version));
});
test('Generated ASM instruction maps back across module files', () => {
  const build = compile(
    'mod math\nfn main(){ *(1000 as *Uint) = math::answer() }',
    new Map([['/math.mbr', '\nfn answer() = 317']]),
  );
  const idx = build.assembly!.split('\n').findIndex((line) => line.includes('317'));
  const span = sourceSpan(build, build.lines[idx]);
  assert.equal(span.file, '/math.mbr');
  assert.equal(span.line, 2);
});

test('chat prefers the advertised Sol 6.2 ID with medium effort, else auto without an effort override', () => {
  for (const model of ['sol-6.2', 'Sol 6.2', 'provider/sol-6.2', 'sol6.2']) {
    assert.deepEqual(chatDefaults(['auto', 'unrelated', model]), { model, effort: 'medium' });
  }
  for (const ids of [[], ['other'], ['sol-6.20', 'sol-6.2-mini', 'not-sol-6.2']]) {
    assert.deepEqual(chatDefaults(ids), { model: 'auto', effort: '' });
  }
});

const cfg = { model: 'auto', token: '', effort: '', base: 'https://example.test' };
const toolCall = (id: string) => ({ id, type: 'function' as const, function: { name: 'read', arguments: '{}' } });
test('agent streams interim messages and public summaries through long runs, keeping complete tool batches', async () => {
  const events: string[] = [];
  const input: Message[] = [{ role: 'system', content: 'rules' }, { role: 'user', content: 'request' }];
  let n = 0;
  const output = await runChat(cfg, new AbortController().signal, input, true, {
    start() {},
    text: text => events.push(text),
    message() {},
    summary: text => events.push(text),
    async tool(call) { events.push(call.id); return '𝜋'.repeat(4000); },
  }, async (_cfg, _signal, body) => {
    const { messages, tools } = body as { messages: Message[]; tools: object[] };
    assert.ok(tools.length);
    assert.equal(messages[1].content, 'request');
    assert.ok(messages.length <= 80 && Buffer.byteLength(JSON.stringify(body)) <= 140000);
    for (let i = 2; i < messages.length; i += 2)
      assert.equal(messages[i].tool_calls![0].id, messages[i + 1].tool_call_id);
    if (n) assert.equal(messages.at(-1)?.tool_call_id, String(n));
    const delta = n++ < 45 ? {
      content: 'checking', reasoning_summary: 'plan', reasoning_content: 'hidden', reasoning: 'hidden',
      reasoning_details: [{ type: 'reasoning.encrypted', data: 'hidden' }], tool_calls: [toolCall(String(n))],
    } : { content: 'finished' };
    return new Response('data: ' + JSON.stringify({ choices: [{delta}] }) + '\n\ndata: [DONE]',
      { headers: { 'content-type': 'text/event-stream' } });
  });
  assert.equal(output, 'finished');
  assert.equal(n, 46);
  assert.deepEqual(events.slice(0, 3), ['plan', 'checking', '1']);
  assert.equal(events.at(-1), 'finished');
  assert.ok(!events.includes('hidden'));
});

test('Stop interrupts a tool batch and Ask never invokes tools', async () => {
  for (const agent of [true, false]) {
    const ctrl = new AbortController();
    let calls = 0;
    await assert.rejects(runChat(cfg, ctrl.signal, [{ role: 'user', content: 'test' }], agent, {
      start() {}, text() {}, summary() {}, message() {},
      async tool() { calls++; ctrl.abort(); return 'stop'; },
    }, async () => Response.json({choices:[{message:{tool_calls:[toolCall('one'),toolCall('two')]}}]})),
    agent ? /abort/i : /Ask mode/);
    assert.equal(calls, Number(agent));
  }
});

test('workspace agent initially sees names, and can discover and read later files without exposing outside tabs', () => {
  const files = Array.from({length:125}, (_, i) => ({path:'/'+i+'.mbr', line:1, code:'source '+i, editable:true}));
  const data = workspaceContext(files, '/0.mbr', ['/1.mbr','outside'], '/1.mbr');
  assert.deepEqual(data.openTabs, ['/1.mbr']);
  assert.ok(data.nextFile);
  assert.doesNotMatch(JSON.stringify(data), /source|outside/);
  assert.match(readScope(files, 'read', {path:'',line:'125'}), /125 \/124.mbr/);
  assert.match(readScope(files, 'read', {path:'/124.mbr',line:'1'}), /source 124/);
});

test('check builds and runs scoped code in a fresh simulator, ignoring hardware scripts', () => {
  const files: [string,string][] = [['/main.mbr','mod math\nfn main(){assert(math::value() == 5, "wrong")}'],
    ['/math.mbr','fn value() = 5'], ['/board.toml','invalid board'], ['/dev.ts','throw Error()'],
    ['/program.s','mov a, 42\nhalt']];
  const run = (entry:string, language = 'run') => check({entry,language,files,source:''});
  assert.match(run('/main.mbr','build'), /Compiled/);
  assert.match(run('/main.mbr'), /Program halted|Program finished/);
  assert.match(run('/program.s'), /A=42/);
  assert.match(run('/outside.mbr'), /shared/);
  files[1][1] = 'fn value() = 6';
  assert.match(run('/main.mbr'), /wrong/);
});
