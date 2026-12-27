import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { chatDefaults, endpoint, completion, readScope, searchDocs, replacement } from './ide-relay.js';
import { compile, sourceSpan } from './compiler.js';
import { metadata } from './toolchain.js';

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
  const js = await readFile('dist/ide.js', 'utf8');
  const version = js.match(/ide-chat.js\?v=(\w+)/)![1];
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
