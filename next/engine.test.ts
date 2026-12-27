// Run with Node 24 after bundling next/worker.ts and staging the toolchain WASM.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import type { EngineRequest, EngineResult } from './engine.js';

const responses: (EngineResult | null)[] = [];
const worker = {
  postMessage: (result: EngineResult | null) => responses.push(result),
  onmessage: undefined as undefined | ((event: {data: EngineRequest}) => Promise<void>),
};
Object.assign(globalThis, {self: worker});
await import(new URL('../dist/next/worker.js', import.meta.url).href);
assert.equal(responses.shift(), null);

let id = 0;
async function send(action: EngineRequest['action'], entry: string, files: Record<string, string>, breakpoints?: EngineRequest['breakpoints']) {
  await worker.onmessage!({data: {action, files, entry, breakpoints, id: ++id}});
  const result = responses.shift();
  assert.ok(result);
  assert.equal(result.id, id);
  return result;
}

test('nested Ember entries compile, expose definitions and locate source errors', async () => {
  const files = {
    'app/main.mbr': 'mod values\nfn main() { let n = values::answer() }',
    'app/values.mbr': 'fn answer() = 42',
  };
  const build = await send('build', 'app/main.mbr', files);
  assert.ok(build.ok, build.output);
  assert.match(build.assembly!, /call fn_main/);
  assert.deepEqual(build.definitions?.['values::answer'], {path: 'app/values.mbr', line: 1, col: 4});
  const run = await send('run', 'app/main.mbr', files);
  assert.ok(run.ok, run.output);
  assert.equal(run.registers?.a, 42);
  files['app/values.mbr'] = 'fn answer() = missing';
  const bad = await send('check', 'app/main.mbr', files);
  assert.equal(bad.ok, false);
  assert.equal(bad.diagnostics?.[0].path, 'app/values.mbr');
  assert.match(bad.output, /missing/);
});

test('runtime panics and failed tests reach the workspace source', async () => {
  const panic = await send('run', 'main.mbr', {'main.mbr': 'fn main() {\n assert(false, "too high")\n}'});
  assert.equal(panic.ok, false);
  assert.equal(panic.diagnostics?.[0].line, 2);
  assert.match(panic.output, /too high/);
  const report = await send('test', 'pkg/lib.mbr', {
    'pkg/lib.mbr': 'mod calc',
    'pkg/calc.mbr': '@test fn one() {}\n@test fn two() { assert(false, "bad value") }',
  });
  assert.equal(report.ok, false);
  assert.match(report.output, /1 passed · 1 failed/);
  assert.equal(report.diagnostics?.[0].path, 'pkg/calc.mbr');
  assert.equal(report.diagnostics?.[0].line, 2);
});

test('assembly returns registers and reports the correct line for syntax and execution errors', async () => {
  const run = await send('run', 'main.asm', {'main.asm': 'mov a, 23\nhalt'});
  assert.ok(run.ok, run.output);
  assert.equal(run.registers?.a, 23);
  for (const source of ['mov a, 1\ninvalid', 'enableint\nwfi']) {
    const result = await send('run', 'main.s', {'main.s': source});
    assert.equal(result.ok, false);
    assert.equal(result.diagnostics?.[0].line, 2);
  }
});

test('debug pauses before execution and can single step, change breakpoints and continue', async () => {
  const files = {'demo.asm': 'mov a, 1\nadd a, 2\nadd a, 4\nhalt'};
  const start = await send('debug', 'demo.asm', files);
  assert.equal(start.paused, true);
  assert.equal(start.instructions, 0);
  assert.equal(start.location?.line, 1);
  assert.equal(start.registers?.a, 0);
  const step = await send('step', 'demo.asm', files);
  assert.equal(step.paused, true);
  assert.equal(step.registers?.a, 1);
  assert.equal(step.asm_line, 2);
  assert.equal(step.instructions, 1);
  const bp = [{path: 'demo.asm', line: 3}];
  const hit = await send('continue', 'demo.asm', files, bp);
  assert.match(hit.output, /Breakpoint/);
  assert.equal(hit.location?.line, 3);
  assert.equal(hit.registers?.a, 3);
  const done = await send('continue', 'demo.asm', files, bp);
  assert.ok(done.ok, done.output);
  assert.equal(done.paused, false);
  assert.equal(done.registers?.a, 7);
  assert.equal((await send('step', 'demo.asm', files)).ok, false);
});

test('source breakpoints in modules survive an intervening check and stop once per line', async () => {
  const files = {
    'app/main.mbr': 'mod values\nfn main() { let n = values::answer() }',
    'app/values.mbr': 'fn answer() = 42',
  };
  const bp = [{path: 'app/values.mbr', line: 1}];
  const hit = await send('run', 'app/main.mbr', files, bp);
  assert.match(hit.output, /Breakpoint/);
  assert.equal(hit.location?.path, 'app/values.mbr');
  assert.equal(hit.paused, true);
  assert.equal((await send('check', 'app/main.mbr', files)).ok, true);
  const done = await send('continue', 'app/main.mbr', files, bp);
  assert.ok(done.ok && !done.paused, done.output);
  assert.equal(done.registers?.a, 42);
});

test('assembly breakpoints re-arm on each loop and edits invalidate the CPU snapshot', async () => {
  const files = {'loop.s': 'loop: add a, 1\njmp loop'};
  const bp = [{path: 'loop.s', line: 1}];
  const start = await send('run', 'loop.s', files, bp);
  assert.equal(start.registers?.a, 0);
  const next = await send('continue', 'loop.s', files, bp);
  assert.equal(next.paused, true);
  assert.equal(next.registers?.a, 1);
  const changed = await send('continue', 'loop.s', {'loop.s': 'halt'}, bp);
  assert.equal(changed.ok, false);
  assert.match(changed.output, /changed/);
});
