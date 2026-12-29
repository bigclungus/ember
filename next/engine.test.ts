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
  const dynamic = await send('run', 'main.mbr', {'main.mbr': 'fn main() { let text = "a message"; assert(false, text[2..]) }'});
  assert.equal(dynamic.ok, false);
  assert.match(dynamic.output, /Panic: message/);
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

test('breakpoints re-arm and stepping keeps the loaded image until explicitly restarted', async () => {
  const files = {'loop.s': 'loop: add a, 1\njmp loop'};
  const bp = [{path: 'loop.s', line: 1}];
  const start = await send('run', 'loop.s', files, bp);
  assert.equal(start.registers?.a, 0);
  const next = await send('continue', 'loop.s', files, bp);
  assert.equal(next.paused, true);
  assert.equal(next.registers?.a, 1);
  const changed = await send('continue', 'loop.s', {'loop.s': 'halt'}, bp);
  assert.ok(changed.ok && changed.paused);
  assert.equal(changed.registers?.a, 2);
  const fresh = await send('run', 'loop.s', {'loop.s': 'halt'});
  assert.ok(fresh.ok && !fresh.paused);
  assert.equal(fresh.registers?.a, 0);
});

test('source stepping inspects caller frames, pointers, arrays and statics at each stop', async () => {
  const entry = 'main.mbr';
  const files = {[entry]: `struct Player { name: &Char, hp: Uint, scores: &3 Uint }
static lives: Uint = 3
fn update(player: *Player, damage: Uint): Uint {
    let remaining = player.hp - damage
    let alive = remaining > 0
    player.hp = remaining
    remaining
}
fn turn(p: *Player): Uint {
    let amount = 8
    update(p, amount)
}
fn main() {
    let hero = Player { name: "Alma", hp: 50, scores: [1, 2, 3] }
    let score = turn(&hero)
}`};
  const start = await send('run', entry, files, [{path: entry, line: 15}]);
  assert.equal(start.stack?.[0].name, 'main');
  assert.equal(start.labels?.LIVES, start.statics?.[0].address);
  const into = await send('into', entry, files);
  assert.equal(into.stack?.[0].name, 'turn');
  const hit = await send('continue', entry, files, [{path: entry, line: 6}]);
  assert.deepEqual(hit.stack?.map(f => [f.name, f.location?.line]), [['update', 6], ['turn', 11], ['main', 15]]);
  assert.equal(hit.statics?.[0].value, '3');
  const hero = hit.stack![0].locals[0].children![0];
  assert.equal(hero.address, hit.stack![2].locals[0].address);
  assert.match(hero.children![0].value, /Alma/);
  assert.equal(hero.children![2].children![2].value, '3');
  const over = await send('over', entry, files);
  assert.equal(over.location?.line, 7);
  assert.equal(over.stack![2].locals[0].children![1].value, '42');
  assert.equal(hero.children![1].value, '50');
  const out = await send('out', entry, files);
  assert.equal(out.stack?.[0].name, 'turn');
  assert.ok(out.cycles! > over.cycles!);
});

test('assembly exposes its actual layout and source steps execute one instruction', async () => {
  const files = {'main.s': '@conf:memory 256, 32\nmov a, 1\nadd a, 3\nhalt'};
  const start = await send('debug', 'main.s', files);
  assert.equal(start.top, 256);
  assert.equal(start.stack_bottom, 224);
  assert.equal(start.cycles, 0);
  assert.deepEqual(start.stack, []);
  const first = await send('into', 'main.s', files);
  assert.equal(first.registers?.a, 1);
  assert.equal(first.instructions, 1);
  const second = await send('over', 'main.s', files);
  assert.equal(second.registers?.a, 4);
  assert.equal(second.cycles, 2);
});

test('the inspector can pause a running CPU and page memory after a separate build', async () => {
  const request = worker.onmessage as unknown as (message:{data:unknown})=>Promise<void>;
  const files = {'a.asm':'@conf:memory 256, 32\nmov a, 1\nadd a, 2\nhalt'};
  const run = request({data:{action:'run',speed:1,entry:'a.asm',files,id:++id}});
  await request({data:{action:'pause'}});
  await run;
  const events=responses.splice(0) as unknown as ({progress?:EngineResult} & EngineResult)[];
  const paused=events.at(-1)!;
  assert.ok(paused.paused && paused.instructions===1);
  assert.equal(paused.registers?.a,1);
  await send('build','a.asm',files);
  await request({data:{action:'read',id:paused.id,base:248}});
  const {page}=responses.shift() as unknown as {page:{id:number,bytes:number[]}};
  assert.equal(page.id,paused.id);
  assert.equal(page.bytes.length,8);
  const done=await send('continue','a.asm',files);
  assert.equal(done.registers?.a,3);
  assert.equal(done.paused,false);
});

test('only the interactive engine can launch a board, and frame data drives stepping and memory', async () => {
  const entry = 'main.s';
  const files = {
    [entry]: 'mov a, [0xE0000]\nhalt',
    'board.toml': `version = 1
base = 0xE0000
hz = 50000
parts = []
[[nodes]]
source = "/device.ts"
base = 0xE0000
bytes = 4
irq = 256
ports = {}`,
    'device.ts': 'throw Error("must never execute in the compiler worker")',
  };
  const build = await send('build', entry, files);
  assert.equal(build.ok, true);
  const denied = await send('run', entry, files);
  assert.equal(denied.ok, false);
  assert.match(denied.output, /interactive/i);

  const request = worker.onmessage as unknown as (message:{data:unknown})=>Promise<void>;
  const run = (action: string) => request({data:{action,entry,id:++id,files,interactive:true,
    breakpoints:[{path:entry,line:2}]}});
  const push = (pc:number, reason?:string, code?:number) => request({data:{action:'boardFrame',id,frame:{
    registers:[pc,0,0,0,pc ? 42 : 0,0,0,0,0,0,0,0],
    changes:pc ? [] : [0xE0000,42], banks:[], cycles:pc/4, instructions:pc/4, reason, code,
  }}});
  const launch = run('debug');
  const start = responses.shift() as unknown as {board:import('./engine.js').BoardRun};
  assert.equal(start.board.image?.board.nodes?.[0].source, '/device.ts');
  assert.deepEqual(start.board.stops, [4]);
  await push(0);
  await launch;
  assert.equal(responses.shift()?.paused, true);

  const step = run('step');
  assert.ok('board' in responses.shift()!);
  await push(4,'Paused');
  await step;
  const state = responses.shift()!;
  assert.equal(state.registers?.a, 42);
  assert.equal(state.location?.line, 2);
  await request({data:{action:'read', id,base:0xE0000}});
  assert.equal((responses.shift() as unknown as {page:{bytes:number[]}}).page.bytes[0],42);
  await request({data:{action:'boardFrame',id,frame:{
    registers:[4,0,0,0,42,0,0,0,0,0,0,0],changes:[0xE0000,7],banks:[],cycles:1,instructions:1,
  }}});
  await request({data:{action:'read', id,base:0xE0000}});
  assert.equal((responses.shift() as unknown as {page:{bytes:number[]}}).page.bytes[0],7);

  const resume = run('continue');
  assert.ok('board' in responses.shift()!);
  await push(4,'Stopped',12);
  await resume;
  const result = responses.shift()!;
  assert.ok(result.ok && !result.paused);
  assert.match(result.output,/halted/);
});

test('library checks and builds show test compilation errors without running tests', async () => {
  const files = {
    'pkg/lib.mbr': 'mod m',
    'pkg/m.mbr': 'struct S {}\nmod tests { @test fn check() { S::new() } }',
  };
  const run = await send('test', 'pkg/lib.mbr', files);
  assert.equal(run.ok, false);
  assert.equal(run.diagnostics?.[0].path, 'pkg/m.mbr');
  assert.equal(run.diagnostics?.[0].line, 2);
  for (const action of ['check', 'build'] as const) {
    const checked = await send(action, 'pkg/lib.mbr', files);
    assert.equal(checked.ok, false);
    assert.deepEqual(checked.diagnostics, run.diagnostics);
  }
  files['pkg/m.mbr'] = '@test fn fails() { panic("runtime only") }';
  const build = await send('build', 'pkg/lib.mbr', files);
  assert.ok(build.ok, build.output);
  assert.equal((await send('test', 'pkg/lib.mbr', files)).ok, false);
});

test('stack relocation lets int and iret switch between two stacks below the boot reservation', async () => {
  const source = `@conf:memory 1024, 128
jmp start
@asm:data handler
start:
  mov sp, 576
  int 0
  halt
handler:
  mov b, sp
  mov sp, 696
  mov c, resumed
  mov [sp + 4], c
  mov c, 0
  mov [sp], c
  iret
resumed:
  mov d, 42
  halt`;
  const run = await send('run', 'main.asm', {'main.asm': source});
  assert.ok(run.ok, run.output);
  assert.equal(run.registers?.b, 568);
  assert.equal(run.registers?.d, 42);
  assert.equal(run.registers?.sp, 704);
});
