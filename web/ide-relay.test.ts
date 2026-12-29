import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { endpoint, searchDocs } from './ide-relay.js';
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
test('Packaged reference, worker and language metadata belong to this build', async () => {
  const parts = JSON.parse(await readFile('dist/ide-reference.json', 'utf8'));
  for (const title of ['Functions and values', 'Project dependencies', 'Accessing a static from EmberASM',
    'Instructions', 'EmberCPU encoding', 'Keyboard driver', 'Live collaboration']) {
    assert.ok(parts.some((part: string) => part.startsWith(title + '\n')), title);
  }
  assert.match(searchDocs(parts, 'slice pointer', 6000), /slice/i);
  assert.match(searchDocs(parts, '@conf:noStack', 6000), /@conf:noStack/);
  assert.ok(metadata.ops.includes('MOV') && metadata.keywords.includes('fn'));
  const js = await readFile('dist/ide-check.js', 'utf8');
  const version = js.match(/compiler.js\?v=(\w+)/)![1];
  for (const file of ['ide-check', 'compiler'])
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
