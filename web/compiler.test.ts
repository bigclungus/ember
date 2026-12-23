import { upgradeDeclarations } from './language.js';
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
const factorial = `fn factorial(n: uint): uint {
  if n <= 1 { 1 } else { n * factorial(n - 1) }
}
fn main(): () {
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
  load(`fn foo(a:uint,b:uint,c:uint,d:uint,e:uint): uint {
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
    *(p+3) = (20 % 7) + ((false && (1/0 == 1)) as uint);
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
    ['fn main() { let n = if true { 1 } else { () }; }', /Expected uint/],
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

test('function declarations use colon, saved drafts migrate without changing signatures or strings', () => {
  const old = 'fn pass(f: (int) -> int) -> (int) -> int { f } // fn f() -> int';
  const next = 'fn pass(f: (int) -> int): (int) -> int { f } // fn f() -> int';
  assert.equal(upgradeDeclarations(old),next);
  assert.equal(upgradeDeclarations(next),next);
  assert.match(compile('fn main() -> () {}',cpu.encode).error!.message,/return type/);
});

test('signed arithmetic, comparison, shifts and canonical casts', () => {
  load(`fn main(): () {
    let p = 3000 as *int;
    let n: int = -7;
    *p = n / 2;
    *(p+1) = n % 2;
    *(p+2) = n >> 1;
    *(p+3) = (n < 1 && 0 > n) as int;
    *(p+4) = -2147483648 / -1;
    *(p+5) = ((256 as bool) as int);
    *(p+6) = (193 as char) as int;
  }`);
  run();
  assert.deepEqual(Array.from({length:7},(_,i)=>cpu.memory_read(3000+i)|0),[-3,-1,-4,1,-2147483648,1,65]);
});

test('statics, ASCII literals, arrays, implicit slice conversion, slicing and string arguments', () => {
  const b=load(String.raw`static buf: [char; 256] = ['\0'; 256];
    static cursor: uint = 0;
    fn append(s: *[char]): () {
      let i = 0;
      while i < s.len {
        buf[cursor] = s[i];
        cursor = cursor + 1;
        i = i + 1;
      }
    }
    fn main() {
      let a: [char; 2] = ['A','B'];
      let b: [char; 3] = "CDE";
      append(&a);
      append(&b);
      append(&b[1..]);
      append("!\n");
    }`);
  run();
  const base=b.program!.symbols.get('__VAR_BUF')!;
  assert.equal(String.fromCharCode(...Array.from({length:10},(_,i)=>cpu.memory_read(base+i))),'ABCDEDE!\n\0');
});

test('function pointers in arrays, callbacks across register boundary, slices and arrays returned by value', () => {
  load(`fn add(n: int): int { n + 2 }
    fn sub(n: int): int { n - 3 }
    fn pick(): (int) -> int { add }
    fn pair(x: int): [int; 2] { [x, x + 1] }
    fn apply(a: int, b: int, s: *[int], f: (int) -> int): *[int] {
      s[0] = f(a + b + s[1]);
      s
    }
    fn main() {
      let ops: [(int) -> int; 2] = [sub,pick()];
      let data = pair(9);
      let copy = data;
      let view = apply(2, 4, &data, ops[1]);
      *(3000 as *int) = ops[0](view[0]);
      *(3001 as *int) = copy[0];
      *(3002 as *int) = data[0];
    }`);
  run();
  assert.deepEqual([3000,3001,3002].map(i=>cpu.memory_read(i)),[15,9,18]);
});

test('local repeat array and pointer to array', () => {
  load(`fn set(a: *[uint; 256]) { (*a)[255] = 42; }
    fn main() { let a = [9; 256]; set(&a); *(3000 as *uint) = a[0] + a[255]; }`);
  run();
  assert.equal(cpu.memory_read(3000),51);
});
test('heap allocation splits, frees, coalesces in either order, returns null on exhaustion', () => {
  for(const order of ['free(b); free(a); free(c);','free(c); free(a); free(b);']){
    const result=load(`io light: lamp;
      static counter: uint = 88;
      fn main() {
        let a = alloc(4); let b = alloc(6); let c = alloc(8);
        *a = 5; *b = 6; *c = 7;
        counter = counter + *a + *b + *c;
        ${order}
        let d = alloc(20);
        *light = d == a && d != null && alloc(0) == null && alloc(31744) == null;
        free(d); free(null);
      }`);
    run();
    assert.equal(cpu.memory_read(result.program!.symbols.get('__VAR_COUNTER')!),106);
    assert.equal(cpu.device_state(31743),1);
  }
});
test('bad frees and dynamic bounds stop on the compiler fault, not the program exit', () => {
  for(const stmt of ['let p = alloc(5); free(p); free(p);','free(555 as *uint);','let a = [0; 3]; let i = 3; a[i] = 1;','let a = [0; 3]; let i = 3; let s = &a[i..1];']){
    const b=load('fn main() { '+stmt+' }');
    for(let i=0;i<1000;i++) if(cpu.step()!==1) break;
    assert.match(b.faults.get(cpu.pc()) ?? '',/free|bounds/);
  }
});
test('array lengths, invalid literals, missing returns and callback types are checked', () => {
  for(const stmt of ['let v: bool = 1;', 'let v: int = 2147483648;', "let c = 'é';", "let c = 'ab';",
    'let a: [uint; 2] = [1,2,3];', 'let a = [1,2]; a[2] = 9;', 'let f: (int) -> int = main;', 'if 1 {}']){
    assert.ok(compile('fn main(){ '+stmt+' }',cpu.encode).error,stmt);
  }
  assert.ok(compile('fn bad(): ! {} fn main() {}',cpu.encode).error);
  assert.ok(compile('fn wait(): ! {loop {}} fn main(){ wait() }',cpu.encode).program);
});

test('arrays crossing all argument registers are contiguous, passed by value, and can be returned indirectly', () => {
  load(`fn transform(a: [uint; 5]): [uint; 5] {
    a[1] = a[0] + a[2] + a[3] + a[4];
    a
  }
  fn main() {
    let f: ([uint; 5]) -> [uint; 5] = transform;
    let a = [10, 3, 20, 30, 40];
    let b = f(a);
    *(3000 as *uint) = b[1];
    *(3001 as *uint) = a[1];
  }`);
  run();
  assert.equal(cpu.memory_read(3000),100);
  assert.equal(cpu.memory_read(3001),3);
});

test('interrupt handler shares a static buffer and heap with a diverging main', () => {
  const b=load(String.raw`io key: textin = textin(on_key);
    static buf: [char; 16] = ['\0'; 16];
    fn on_key(): () {
      let p = alloc(2) as *char;
      if p != null { *p = *key; buf[1] = *p; free(p); }
    }
    fn main(): ! {
      loop {
        let p = alloc(4);
        if p != null { free(p); }
      }
    }`);
  const addr=b.program!.symbols.get('__VAR_BUF')!;
  for(let i=0;i<6;i++) {
    for(let j=0;j<13;j++) assert.equal(cpu.step(),1);
    cpu.text_stage_clear(); cpu.text_stage_push(65+i);
    assert.equal(cpu.text_submit(31743),1);
    for(let j=0;j<500;j++) assert.equal(cpu.step(),1);
    assert.equal(cpu.memory_read(addr+1),65+i);
  }
});
