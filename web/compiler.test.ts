import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { instantiateCpu } from './cpu.js';
import { compile } from './compiler.js';

const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
function load(source: string) {
  const result = compile(source, cpu.encode);
  assert.ok(result.program, result.error?.message);
  const p = result.program;
  assert.equal(p.words.length, result.locations.length);
  cpu.reset();
  assert.equal(cpu.enable_stack(), 1);
  for (const word of p.words) assert.equal(cpu.append(word), 1);
  for (const d of p.devices) {
    for (let i = 0; i < (d.width || 1); i++) assert.equal(cpu.device_add(d.address+i, {lamp:1,switch:2,textout:3,textin:4}[d.kind]), 1);
    if (d.handler !== undefined) assert.equal(cpu.device_handler(d.address,d.handler), 1);
  }
  return result;
}
function run() {
  for (let i=0;i<5000;i++) {
    const status = cpu.step();
    if (status === 12) {
      assert.equal(cpu.register_sp(), 32768);
      assert.equal(cpu.register_f(), 0);
      return;
    }
    assert.equal(status, 1, 'PC ' + cpu.pc());
  }
  assert.fail('program did not halt');
}
const factorial = `fn factorial(n: uint) -> uint {
  if n <= 1 { 1 } else { n * factorial(n - 1) }
}
fn main() -> () {
  let result: uint = factorial(5);
  *(1000 as *uint) = result;
}`;
test('recursive expression body, source spans, symbol lifetimes and frame chain', () => {
  const result = load(factorial);
  const fn = result.analysis!.functions.get('factorial')!;
  const n = fn.variables[0];
  assert.equal(n.offset,-1);
  assert.equal(result.locations[n.from].line,2);
  assert.equal(result.tokens[0].text,'fn');
  for (let i=0;i<500 && !(cpu.pc()===n.from && cpu.memory_read(cpu.register_f()-1)===2);i++) assert.equal(cpu.step(),1);
  const parent = cpu.memory_read(cpu.register_f());
  assert.equal(cpu.memory_read(parent-1),3);
  run();
  assert.equal(cpu.memory_read(1000),120);
});
test('explicit returns, mutable variables, pointer arithmetic, large constants and stack arguments', () => {
  load(`fn foo(a:uint,b:uint,c:uint,d:uint,e:uint) -> uint {
    if a == 0 { return e; }
    return a + 2*b + 3*c + 4*d + foo(0,0,0,0,e);
  }
  fn main() {
    let p = 1000 as *uint;
    let i = 0;
    while i < 4 { *(p + i) = i; i = i + 1; }
    *p = foo(1,2,3,4,5);
    *(&i) = 0xffffffff;
    *(p+1) = i;
    loop { if i == 0 { break; } i = i+1; continue; }
    *(p+3) = (20 % 7) + (0 && (1/0));
  }`);
  run();
  assert.deepEqual([1000,1001,1002,1003].map(a=>cpu.memory_read(a)>>>0),[35,4294967295,2,6]);
});
test('automatic IO, ignored switch interrupt and preserving interrupted expression', () => {
  const b = load(`io key: textin = textin(key_int);
io button: switch = switch(_);
io display: textout = textout(32);
fn key_int() { *display = *key; }
fn main() { let a = 0; loop { a = a + 1; *(1000 as *uint) = a; } }`);
  const [key,button,display] = b.program!.devices;
  assert.equal(button.handler,undefined);
  assert.equal(display.address,31710);
  for (let i=0;i<24;i++) assert.equal(cpu.step(),1);
  const state = () => [cpu.pc(),cpu.register_f(),cpu.register_sp(),cpu.register_s(),cpu.register_a(),cpu.register_b(),cpu.register_c()];
  const before = state();
  cpu.text_stage_clear();
  cpu.text_stage_push(75);
  assert.equal(cpu.text_submit(key.address),1);
  assert.equal(cpu.step(),1);
  assert.equal(cpu.pc(),key.handler);
  for (let i=0;i<100 && cpu.pc()!==before[0];i++) assert.equal(cpu.step(),1);
  assert.deepEqual(state(),before);
  assert.equal(cpu.text_byte(display.address,0),75);
});
test('errors retain earlier stages and never return runnable output', () => {
  for (const [source,pattern] of [
    ['io key: textin; fn main() {}', /Expected =/],
    ['io key: switch = switch(_); fn main(){ *key = 1; }', /read only/],
    ['io lamp1: lamp; fn main(){ let n = *lamp1; }', /write only/],
    ['fn main() { let n = if 1 { 1 } else { () }; }', /Expected uint/],
    ['fn main(){ return 42; }', /Expected \(\)/],
    ['fn main(){ foo(); }', /Unknown function/],
    ['fn main(){ let x = 0; { let y = x; } x = y; }', /Unknown variable/],
    ['io key: switch = switch(bad); fn bad(x:uint) {} fn main(){}', /no parameters/],
    ['io out: textout = textout(31744); fn main(){}', /overlap|collid/i],
  ] as const) {
    const build = compile(source, cpu.encode);
    assert.equal(build.program,undefined);
    assert.ok(build.tokens.length);
    assert.match(build.error!.message,pattern);
  }
});
