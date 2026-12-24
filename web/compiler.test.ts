import { stepDestination, type StepMode } from './debugger.js';
import { upgradeDeclarations } from './language.js';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { instantiateCpu } from './cpu.js';
import { compile, stopReason, sourceSpan } from './compiler.js';

const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
function load(source: string, files?: Map<string,string>) {
  const result = compile(source, files);
  assert.ok(result.program, result.error?.message);
  const p = result.program;
  assert.equal(p.words.length, Math.ceil(result.locations.length / 4));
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
      assert.equal(cpu.register_sp(), 131072);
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
  assert.equal(n.offset,-4);
  assert.equal(result.locations[n.from].line,2);
  assert.equal(result.tokens[0].text,'fn');
  for (let i=0;i<500 && !(cpu.pc()===n.from && cpu.memory_read(cpu.register_f()-4)===2);i++) assert.equal(cpu.step(),1);
  const parent = cpu.memory_read(cpu.register_f());
  assert.equal(cpu.memory_read(parent-4),3);
  run();
  assert.equal(cpu.memory_read(1000),120);
});
test('explicit returns, mutable variables, pointer arithmetic, large constants and stack arguments', () => {
  load(`fn foo(a:uint,b:uint,c:uint,d:uint,e:uint): uint {
    if a == 0 { return e; }
    return a + 2*b + 3*c + 4*d + foo(0,0,0,0,e);
  }
  fn main() {
    let p = 4000 as *uint;
    let i = 0;
    while i < 4 { *(p + i) = i; i = i + 1; }
    *p = foo(1,2,3,4,5);
    *(&i) = 0xffffffff;
    *(p+1) = i;
    loop { if i == 0 { break; } i = i+1; continue; }
    *(p+3) = (20 % 7) + ((false && (1/0 == 1)) as uint);
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)>>>0),[35,4294967295,2,6]);
});
test('automatic IO, ignored switch interrupt and preserving interrupted expression', () => {
  const b = load(`io key: textin = textin(key_int);
io button: switch = switch(_);
io display: textout = textout(32);
fn key_int() { display[0] = *key; }
fn main() { let a = 0; loop { a = a + 1; *(1000 as *uint) = a; } }`);
  const [key,button,display] = b.program!.devices;
  assert.equal(button.handler,undefined);
  assert.equal(display.address,126942);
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
    ['io out: textout = textout(126976); fn main(){}', /overlap|collid/i],
  ] as const) {
    const build = compile(source);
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
  assert.match(compile('fn main() -> () {}').error!.message,/return type/);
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
  assert.deepEqual(Array.from({length:7},(_,i)=>cpu.memory_read(3000+i*4)|0),[-3,-1,-4,1,-2147483648,1,65]);
});

test('statics, ASCII literals, arrays, implicit slice conversion, slicing and string arguments', () => {
  const b=load(String.raw`static buf: &256 char = ['\0'; 256];
    static cursor: uint = 0;
    fn append(s: &char): () {
      let i = 0;
      while i < s.size {
        buf[cursor] = s[i];
        cursor = cursor + 1;
        i = i + 1;
      }
    }
    fn main() {
      let a: &2 char = ['A','B'];
      let b: &3 char = "CDE";
      append(&a);
      append(&b);
      append(b[1..]);
      append("!\n");
    }`);
  run();
  const base=b.program!.symbols.get('__VAR_BUF')!;
  assert.equal(String.fromCharCode(...Array.from({length:10},(_,i)=>cpu.memory_byte(base+i))),'ABCDEDE!\n\0');
});

test('function pointers in arrays, callbacks across register boundary, slices and arrays returned by value', () => {
  load(`fn add(n: int): int { n + 2 }
    fn sub(n: int): int { n - 3 }
    fn pick(): (int) -> int { add }
    fn pair(x: int): &2 int { [x, x + 1] }
    fn apply(a: int, b: int, s: &int, f: (int) -> int): &int {
      s[0] = f(a + b + s[1]);
      s
    }
    fn main() {
      let ops: &2 (int) -> int = [sub,pick()];
      let data = pair(9);
      let copy = data;
      let view = apply(2, 4, &data, ops[1]);
      *(3000 as *int) = ops[0](view[0]);
      *(3004 as *int) = copy[0];
      *(3008 as *int) = data[0];
    }`);
  run();
  assert.deepEqual([3000,3004,3008].map(i=>cpu.memory_read(i)),[15,9,18]);
});

test('local repeat array and pointer to array', () => {
  load(`fn set(a: *&256 uint) { (*a)[255] = 42; }
    fn main() { let a = [9; 256]; set(&a); *(3000 as *uint) = a[0] + a[255]; }`);
  run();
  assert.equal(cpu.memory_read(3000),51);
});
test('heap allocation splits, frees, coalesces in either order, preserves requested lengths', () => {
  for(const order of ['free(b); free(a); free(c);','free(c); free(a); free(b);']){
    const result=load(`io light: lamp;
      static counter: uint = 88;
      fn main() {
        let a = alloc(4); let b = alloc(6); let c = alloc(8);
        a[0] = 5; b[0] = 6; c[0] = 7;
        counter = counter + (a[0] as uint) + (b[0] as uint) + (c[0] as uint);
        let start = a.ptr;
        ${order}
        let d = alloc(20);
        *light = d.ptr == start && d.size == 20;
        free(d);
      }`);
    run();
    assert.equal(cpu.memory_read(result.program!.symbols.get('__VAR_COUNTER')!),106);
    assert.equal(cpu.device_state(126975),1);
  }
});
test('bad frees and dynamic bounds stop on the compiler fault, not the program exit', () => {
  for(const stmt of ['let p = alloc(5); free(p); free(p);','free(555 as *uint);','let a = [0; 3]; let i = 3; a[i] = 1;','let a = [0; 3]; let i = 3; let s = a[i..1];']){
    const b=load('fn main() { '+stmt+' }');
    for(let i=0;i<1000;i++) if(cpu.step()!==1) break;
    assert.match(b.faults.get(cpu.pc()) ?? '',/free|bounds/);
  }
});
test('array lengths, invalid literals, missing returns and callback types are checked', () => {
  for(const stmt of ['let v: bool = 1;', 'let v: int = 2147483648;', "let c = 'é';", "let c = 'ab';",
    'let a: &2 uint = [1,2,3];', 'let a = [1,2]; a[2] = 9;', 'let f: (int) -> int = main;', 'if 1 {}']){
    assert.ok(compile('fn main(){ '+stmt+' }').error,stmt);
  }
  assert.ok(compile('fn bad(): ! {} fn main() {}').error);
  assert.ok(compile('fn wait(): ! {loop {}} fn main(){ wait() }').program);
});

test('arrays crossing all argument registers are contiguous, passed by value, and can be returned indirectly', () => {
  load(`fn transform(a: &5 uint): &5 uint {
    a[1] = a[0] + a[2] + a[3] + a[4];
    a
  }
  fn main() {
    let f: (&5 uint) -> &5 uint = transform;
    let a = [10, 3, 20, 30, 40];
    let b = f(a);
    *(3000 as *uint) = b[1];
    *(3004 as *uint) = a[1];
  }`);
  run();
  assert.equal(cpu.memory_read(3000),100);
  assert.equal(cpu.memory_read(3004),3);
});

test('interrupt handler shares a static buffer and heap with a diverging main', () => {
  const b=load(String.raw`io key: textin = textin(on_key);
    static buf: &16 char = ['\0'; 16];
    fn on_key(): () {
      let p = alloc(2).ptr as *char;
      p[0] = *key; buf[1] = p[0]; free(p);
    }
    fn main(): ! {
      loop {
        let p = alloc(4);
        free(p);
      }
    }`);
  const addr=b.program!.symbols.get('__VAR_BUF')!;
  for(let i=0;i<6;i++) {
    for(let j=0;j<13;j++) assert.equal(cpu.step(),1);
    cpu.text_stage_clear(); cpu.text_stage_push(65+i);
    assert.equal(cpu.text_submit(126975),1);
    for(let j=0;j<500;j++) assert.equal(cpu.step(),1);
    assert.equal(cpu.memory_byte(addr+1),65+i);
  }
});

test('little-endian byte packing, sizeof, truncation and scaled pointers', () => {
  load(`fn main() {
    let buf = alloc(4);
    *(buf.ptr + 0) = 0x11;
    *(buf.ptr + 1) = 0x22;
    *(buf.ptr + 2) = 0x33;
    *(buf.ptr + 3) = 0x44;
    let word = *(buf.ptr as *uint);
    let p = 4000 as *uint;
    *p = word;
    *(p+1) = sizeof(&5 byte) + sizeof(char) + sizeof(bool) + sizeof(uint) + sizeof(*byte) + sizeof(&byte);
    *(p+2) = ((word >> 8) as byte) as uint;
    let x: byte = 255;
    *(p+3) = (x + 2) as uint;
    free(buf);
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[0x44332211,23,34,1]);
  assert.match(compile('fn main(){ let x: byte = 256; }').error!.message,/out of range/);
});

test('a pointer cast does not realign an unaligned heap address', () => {
  load('fn main(){ let buf = alloc(16); let p = (buf.ptr + 1) as *uint; *p = 42; }');
  for (let i=0;i<500;i++) {
    const pc = cpu.pc();
    const status = cpu.step();
    if (status === 1) continue;
    assert.equal(status,13);
    assert.equal(cpu.pc(),pc);
    assert.equal(cpu.register_c()%4,1);
    assert.equal(cpu.memory_byte(cpu.register_c()),0);
    return;
  }
  assert.fail('expected an alignment fault');
});

test('packed nested arrays, byte arguments, slice length and aligned heap blocks', () => {
  const b = load(`static values: &2 &3 byte = [[0,1,2],[3,4,5]];
    static flags: &3 bool = [true,false,true];
    static n: uint = sizeof(&5 char);
    fn copy(a: &3 byte, x: byte, y: byte, z: byte): &3 byte {
      a[2] = x+y+z;
      a
    }
    fn main() {
      let a = alloc(1);
      let b = alloc(5);
      *(b.ptr as *uint) = n;
      values[1] = copy(values[1], 1, 2, 6);
      let s = values[1][1..];
      *(4000 as *uint) = s.size + (s[1] as uint) + *(b.ptr as *uint);
      free(a);
      free(b);
    }`);
  run();
  const addr = b.program!.symbols.get('__VAR_VALUES')!;
  assert.deepEqual(Array.from({length:6},(_,i)=>cpu.memory_byte(addr+i)),[0,1,2,3,4,9]);
  assert.equal(cpu.memory_read(b.program!.symbols.get('__VAR_FLAGS')!),0x10001);
  assert.equal(cpu.memory_read(4000),16);
});

test('inline asm expressions, ordered inputs, nested evaluations and statement blocks', () => {
  const build = load(`static order: uint = 0;
fn tick(n: uint): uint { order = order * 10 + n; n }
fn rotate_left(value: uint, count: uint): uint {
  asm(a = value, b = count) -> a {
    rol a, b
  }
}
fn write_byte(ptr: *byte, value: byte) {
  asm(a = ptr, b = value) {
    mov byte [a], b
  }
}
fn main() {
  asm { disableint }
  *(4000 as *uint) = rotate_left(0x80000001,1);
  let r = asm(e = tick(1), a = tick(2), b = asm(a = tick(3)) -> a { add a, 2 }) -> e {
    add e, a
    add e, b
  };
  *(4004 as *uint) = r;
  *(4008 as *uint) = order;
  write_byte(4013 as *byte, 0xff);
}`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[3,8,123,0xff00]);
  assert.equal(cpu.register_e(),0);
  const pc = build.assembly!.split('\n').findIndex(row=>row.trim()==='rol a, b');
  assert.equal(build.locations[build.addresses[pc]!.start].line,5);
  assert.ok(build.tokens.some(t=>t.kind==='assembly' && t.text.includes('rol a, b')));
});

test('raw asm functions use the actual ABI without frame setup, including fourth argument and indirect calls', () => {
  const b = load(`asm fn rotate_left(value: uint, count: uint): uint {
  rol a, b
  ret
}
asm fn fourth(a:uint,b:uint,c:uint,d:uint): uint {
  mov a, [sp + 4]
  ret
}
fn main() {
  let f = rotate_left;
  *(4000 as *uint) = f(7,3);
  *(4004 as *uint) = fourth(0,0,0,99);
}`);
  assert.match(b.assembly!,/fn_rotate_left:\n  rol a, b\n  ret/);
  const fn = b.analysis!.functions.get('fourth')!;
  assert.equal(fn.end-fn.entry,8);
  assert.equal(b.locations[fn.entry].line,6);
  run();
  assert.equal(cpu.memory_read(4000),56);
  assert.equal(cpu.memory_read(4004),99);
});

test('local labels, multi-register pushes, literal braces, addresses and register preservation', () => {
  const b=load(`fn main() {
    let n = 4;
    let x = asm(d=n) -> d {
      @asm:push a, b
      loop: sub d, 1 ; a comment with } and a stray quote '
      cmp d, 1
      jgt LOOP
      @asm:pop b, a
    };
    let y = asm(a=0) -> a {
      loop: add a, 1
      cmp a, 3
      jlt loop
    };
    *(4000 as *uint) = x + y + n;
    *(4004 as *uint) = asm -> a { mov a, '}' };
    *(4008 as *uint) = asm -> a { mov a, ';' };
  }`);
  run();
  assert.equal(cpu.register_d(),0);
  assert.deepEqual([4000,4004,4008].map(a=>cpu.memory_read(a)),[8,125,59]);
  assert.ok(!b.program!.symbols.has('LOOP'));
});

test('asm source diagnostics reject invalid operands, escaping branches and unbalanced stacks',()=>{
  for(const [body,pattern] of [
    ['mov a, invalid_name',/unknown label/i],['mov a, [b + 50000]',/between/],
    ['jmp fn_main',/same asm/],['jmp 0',/same asm/],['iret',/not allowed/],['ret',/not allowed/],
    ['@conf:stack',/instruction/],['@io:lamp lamp, 123',/instruction/],['@asm:data 42',/instruction/],
    ['mov pc, 42',/Cannot write/],['add sp, 4',/Cannot write/],['pop f',/Cannot write/],
    ['pop a',/Cannot pop/],['push a',/Unbalanced/],['back: push a\n    jmp back',/stack depths/],
    ['je done\n    push b\n    done:',/Unbalanced|stack depths/]
  ] as const) {
    const b=compile('fn main() {\n  asm {\n    '+body+'\n  }\n}');
    assert.equal(b.program,undefined,body);
    assert.match(b.error!.message,pattern,body);
    if(!body.includes('\n')) assert.equal(b.error!.at.line,3,body);
    assert.doesNotMatch(b.error!.message,/· Line \d+:/);
  }
  for (const bad of ['asm(a=1,A=2) {}','asm(sp=0) {}','asm -> f {}','asm(a="string") {}']) {
    assert.ok(compile('fn main() { '+bad+' }').error,bad);
  }
  assert.match(compile('asm fn main(){ nop }').error!.message,/fall through/);
  assert.match(compile('asm fn main(): ! { ret }').error!.message,/not allowed/);
});

test('slice cast diagnostics and copying from an ASCII slice into allocated bytes',()=>{
  assert.match(compile('fn main(){let s="abc" as &uint;}').error!.message,/&char.*&uint.*individually/);
  assert.match(compile('fn main(){let s=alloc(3).ptr as &byte;}').error!.message,/no slice length/);
  load(`fn main() {
    let src = "abc";
    let dest = alloc(src.size).ptr;
    memcp(src, dest, src.size);
    *(4000 as *uint) = (*dest as uint) | ((*(dest+1) as uint) << 8) | ((*(dest+2) as uint) << 16);
    free(dest);
  }
  fn memcp(src: &char, dest: *byte, size: uint) {
    let idx = 0;
    while idx < size {
      *(dest + idx) = src[idx] as byte;
      idx = idx + 1;
    }
  }`);
  run();
  assert.equal(cpu.memory_read(4000),0x636261);
});

test('raw functions see zero-extended narrow arguments and work as an entry point', () => {
  load(`asm fn extend(n: byte): uint { ret }
  fn main() {
    let junk = 0xffffffff;
    *(4000 as *uint) = extend(17);
  }`);
  run();
  assert.equal(cpu.memory_read(4000),17);
  load(`asm fn main() {
    call local
    mov [4000], a
    ret
  local: mov a, 42
    ret
  }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('allocation returns the requested slice length and accepts converted elements', () => {
  load(`fn memcp(src: &char, dest: &byte, size: uint) {
    let idx = 0;
    while idx < size {
      dest[idx] = src[idx] as byte;
      idx = idx + 1;
    }
  }
  fn main() {
    let src = "abc";
    let dest = alloc(sizeof(char) * 3);
    memcp(src, dest, src.size);
    *(4000 as *uint) = dest.size;
    *(4004 as *uint) = (dest[2] as uint) + (*dest.ptr as uint);
    *(4008 as *uint) = (dest.ptr as uint) % 4;
    free(dest);
  }`);
  run();
  assert.deepEqual([4000,4004,4008].map(a=>cpu.memory_read(a)),[3,196,0]);
});

test('panic halts at the originating line and skips subsequent side effects', () => {
  for (const [statement,reason] of [
    ['panic();', /panic/i],
    ['panic("oops");', /oops/],
    ['let b = alloc(0);', /zero/i],
    ['let b = alloc(0xffffffff);', /memory/i]
  ] as const) {
    const b=load('fn main(){\n  '+statement+'\n  *(4000 as *uint) = 100;\n}');
    let status=1;
    for(let i=0;i<2000 && status===1;i++) status=cpu.step();
    assert.equal(status,12,statement);
    assert.match(b.faults.get(cpu.pc()) ?? '',reason);
    assert.match(stopReason(b,cpu)!,/at line 2$/);
    assert.equal(cpu.memory_read(4000),0);
    assert.equal(cpu.step(),12);
  }
});

test('indirect allocation panics at the failing call when the heap fills', () => {
  const b=load(`fn main() {
  let make: (uint) -> &byte = alloc;
  let first = make(70000);
  first[69999] = 77;
  *(126000 as *uint) = first[69999] as uint;
  let second = make(70000);
  *(126000 as *uint) = 0;
}`);
  let status=1;
  for(let i=0;i<2000 && status===1;i++) status=cpu.step();
  assert.equal(status,12);
  assert.equal(cpu.memory_read(126000),77);
  assert.match(stopReason(b,cpu)!,/Out of memory at line 6/);
});

test('bounds panic before accessing rounded padding when storing a converted byte', () => {
  const b=load(`fn main() {
    let s = alloc(3);
    s[3] = 'x' as byte;
  }`);
  let status=1;
  for(let i=0;i<500 && status===1;i++) status=cpu.step();
  assert.equal(status,12);
  assert.match(stopReason(b,cpu)!,/bounds at line 3/);
});

test('panic diverges, validates messages and allows a user implementation',()=>{
  const b=load(`fn fail(): ! { panic("stopped"); }
    fn main(){ fail(); }`);
  assert.equal(b.analysis!.helpers.size,0);
  for(let i=0;i<100;i++) if(cpu.step()!==1) break;
  assert.equal(stopReason(b,cpu),'Panic: stopped at line 1');
  for(const args of ['123','"one","two"','true'])
    assert.match(compile('fn main(){ panic('+args+'); }').error!.message,/string literal/);
  const custom=load(`asm fn panic(): ! {
    mov a, 777
    halt
  }
  fn main() { panic(); }`);
  for(let i=0;i<100;i++) if(cpu.step()!==1) break;
  assert.equal(cpu.register_a(),777);
  assert.equal(stopReason(custom,cpu),undefined);
});

test('array addresses stay pointers until a slice is expected, subslices alias the original storage',()=>{
  const build=load(`fn view(p: *&3 char): &char { p }
    fn set(s: &char) { s[2] = 'Z'; }
    fn main() {
      let arr: &3 char = "abc";
      let ptr = &arr;
      let whole: &char = &arr;
      let inferred = arr[..];
      let tail: &char = arr[1..];
      let base = arr as *char;
      let sub = tail as *char;
      let slot = &arr[1];
      let indirect = &whole;
      set(&arr);
      sub[0] = 'B';
      *(4000 as *uint) = (ptr as uint) - (base as uint);
      *(4004 as *uint) = ((sub == slot) && (base == arr.ptr) && (sub == tail.ptr)) as uint;
      *(4008 as *uint) = whole.size * 100 + inferred.size * 10 + tail.size;
      *(4012 as *uint) = ((*ptr)[1] as uint) + (view(ptr)[2] as uint);
      *(4016 as *uint) = (*indirect).size;
      *(4020 as *uint) = sizeof(&char) + sizeof(*&3 char) + sizeof(&3 char);
    }`);
  const vars=Object.fromEntries(build.analysis!.main.variables.map(v=>[v.node.text,v.type.name]));
  assert.deepEqual(vars,{arr:'&3 char',ptr:'*&3 char',whole:'&char',inferred:'&char',tail:'&char',base:'*char',sub:'*char',slot:'*char',indirect:'*&char'});
  run();
  assert.deepEqual([4000,4004,4008,4012,4016,4020].map(a=>cpu.memory_read(a)),[0,1,332,156,3,15]);
});

test('raw indexing scales by the pointee size and skips slice bounds checks',()=>{
  load(`fn main() {
    let a = [10,20,30,40];
    let s = a[1..2];
    let p = s as *uint;
    p[1] = p[0] + 5;
    let dst = 4000 as *uint;
    dst[0] = s.size;
    dst[1] = a.size;
    dst[2] = a[2];
    dst[3] = (&p[1] as uint) - (a.ptr as uint);
    let rows: &2 &3 byte = [[1,2,3],[4,5,6]];
    let row = rows as *&3 byte;
    row[1][1] = 42;
    dst[4] = rows[1][1] as uint;
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(a=>cpu.memory_read(a)),[1,4,25,8,42]);
  assert.match(compile('fn main(){ let p = 4000 as *uint; let s = p[..]; }').error!.message,/raw pointer/);
});

test('textout is a fixed write-only array that can be passed as a slice or raw address',()=>{
  const b=load(`io display: textout = textout(10);
    fn memcp(src: *byte, dest: *byte, size: uint) {
      let idx = 0;
      while idx < size {
        dest[idx] = src[idx];
        idx = idx + 1;
      }
    }
    fn mark(s: &char) { s[s.size - 1] = '!'; }
    fn main() {
      let src = "abc";
      memcp(src.ptr as *byte, display.ptr as *byte, sizeof(char) * src.size);
      display[3] = 'd';
      display.ptr[4] = 'e';
      mark(&display);
      *(4000 as *uint) = display.size;
    }`);
  const port=b.analysis!.ports.get('display')!;
  assert.equal(b.analysis!.types.get(port.node)!.name,'&10 char');
  run();
  assert.equal(cpu.memory_read(4000),10);
  assert.equal(String.fromCharCode(...[0,1,2,3,4,9].map(i=>cpu.text_byte(port.address+i,0))),'abcde!');
  const prefix='io display: textout = textout(10); fn main(){ ';
  for(const stmt of ['let c = display[0];','let copy = display;'])
    assert.match(compile(prefix+stmt+' }').error!.message,/write only/);
  assert.match(compile(prefix+"display[10] = 'a'; }").error!.message,/bounds/);
  load(prefix+'let p = display.ptr; let x = p[0]; }');
  let status=1;
  for(let i=0;i<100 && status===1;i++) status=cpu.step();
  assert.equal(status,3);
});

test('field names parse generically and diagnostic spans point at the missing member',()=>{
  const source='fn main(){ let src = "abc"; let n = src.missing; }';
  const b=compile(source);
  assert.ok(b.ast);
  assert.equal(b.error!.at.start,source.indexOf('missing'));
  assert.equal(b.error!.at.end,b.error!.at.start+7);
  assert.match(b.error!.message,/Value `src` of type `&char` has no field named `missing`.*size.*ptr/);
  assert.match(compile('fn main(){ let n=1; let x=n.ptr; }').error!.message,/type `uint` has no field/);
  assert.match(compile('fn main(){ let p = 10 as *char; let n=p.size; }').error!.message,/type `\*char` has no field/);
  assert.match(compile('fn main(){ let a = [1,2]; let s: &byte = &a; }').error!.message,/Expected &byte/);
});

test('existing field and range upgrades preserve array pointers, literals, comments and assembly',()=>{
  const legacy = `fn count(s: &char): uint { s.len }
fn main() {
  let a: &3 char = "abc";
  let ptr: *&3 char = &a;
  let v: &char = &a[1..];
  let text = "*[char].len";
  let n = 3 * [1,2][0]; // *[char].len
  asm {
    nop ; *[char].len
  }
  *(4000 as *uint) = count(v) + (*ptr).len;
}`;
  const migrated=upgradeDeclarations(legacy);
  assert.equal(migrated,legacy.replace('s.len','s.size')
    .replace('v: &char = &a','v: &char = a').replace('(*ptr).len','(*ptr).size'));
  assert.equal(upgradeDeclarations(migrated),migrated);
  assert.match(compile(legacy).error!.message,/no field named `len`/);
  load(migrated);
  run();
  assert.equal(cpu.memory_read(4000),5);
});

test('slice coercions work in reassignment, function returns, nested types and array element addresses',()=>{
  load(`static word: *char = "Z" as *char;
    fn borrow(p: *&2 uint): &uint { p }
    fn main(){
      let a = [[12,13],[20,21]];
      let s: &uint = &a[0];
      let f: (*&2 uint) -> &uint = borrow;
      let views: &2 &uint = [s,f(&a[1])];
      s = &a[1];
      s[0] = 42;
      let out = 4000 as *uint;
      out[0] = views[0][0];
      out[1] = views[1][0];
      out[2] = views[1].size;
      out[3] = *word as uint;
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[12,42,2,90]);
});

test('as checks each direct conversion against the directional cast matrix',()=>{
  const allowed: Record<string,string[]> = {
    bool: ['uint','int','byte'],
    byte: ['uint','int','char','bool'],
    char: ['byte','uint','int'],
    int: ['uint','byte','char','bool'],
    uint: ['int','byte','char','bool','*uint','*char'],
    '*uint': ['uint','*uint','*char'],
    '*char': ['uint','*uint','*char'],
    '&2 char': ['*char'],
    '&char': ['*char'],
    '(uint) -> uint': [],
  };
  for (const [from,targets] of Object.entries(allowed)) {
    for (const to of [...Object.keys(allowed),'&byte','()','!']) {
      const b=compile('fn probe(v: '+from+') { v as '+to+'; } fn main() {}');
      const context=from+' as '+to;
      if (targets.includes(to)) {
        assert.ok(b.program,context+' '+b.error?.message);
      } else {
        assert.equal(b.program,undefined,context);
        assert.ok(b.error?.message.includes('Cannot cast '+from+' to '+to+'.'),context+' '+b.error?.message);
      }
    }
  }
});

test('explicit intermediate casts preserve numeric and symbolic addresses',()=>{
  load(`static text: *byte = "A" as *char as *byte;
    static address: uint = true as uint as *uint as uint;
    static words: &uint = 4000 as *&5 uint;
    fn main() {
      let p = true as uint as *uint;
      let src = "BC";
      let bytes = src as *char as *byte;
      words[0] = p as uint;
      words[1] = address;
      words[2] = *text as uint;
      words[3] = bytes[1] as uint;
      words[4] = words.size;
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(i=>cpu.memory_read(i)),[1,1,65,67,5]);
});

test('invalid casts fail before codegen in local and static initializers',()=>{
  for(const source of [
    'fn main(){ let x = true as *uint; }',
    'static p: *uint = true as *uint; fn main() {}',
    'static p: *byte = "abc" as *byte; fn main() {}',
    'fn main(){ let x = "abc" as &byte; }',
    'fn main(){ let x = [1,2] as *byte; }',
    'fn main(){ let x = () as uint; }',
    'fn main(){ let x = panic() as uint; }'
  ]) {
    const b=compile(source);
    assert.match(b.error!.message,/Cannot cast/);
    assert.equal(b.assembly,undefined);
  }
});

test('nested includes compile in order, with original offsets and one global namespace',()=>{
  const main = '// @!include(/missing)\n  @!include(/lib/math) // hi\nfn main(){ *(4000 as *uint) = double(21); }';
  const lib = '@!include(/lib/add.em)\nfn double(x: uint): uint { add(x,x) }';
  const add = 'fn add(a: uint,b: uint): uint {\n  a+b\n}\n';
  const files = new Map([['/lib/math',lib],['/lib/add.em',add],['/unused','?']]);
  const b = load(main,files);
  run();
  assert.equal(cpu.memory_read(4000),42);
  for (const [name,file,text,line] of [['double','/lib/math',lib,2],['add','/lib/add.em',add,1],['main','/main',main,3]] as const) {
    const fn = b.analysis!.functions.get(name)!;
    const span = sourceSpan(b,fn.node);
    assert.equal(span.file,file);
    assert.equal(span.line,line);
    assert.equal(text.slice(span.start,span.end),text.slice(text.indexOf('fn '+name)).trimEnd());
    assert.equal(sourceSpan(b,b.locations[fn.entry]).file,file);
  }
  assert.equal(compile('fn main(){ let s = "@!include(/missing)"; }').error,undefined);
});
test('include expansion reports the offending file, path, cycle or repeated definition',()=>{
  const files = new Map([['/a','\n@!include(/b)'],['/b','@!include(/main)']]);
  const main = '@!include(/a)\nfn main(){}';
  const error = () => compile(main,files).error!.message;
  assert.match(error(),/\/b · Line 1.*cycle.*\/main → \/a → \/b → \/main/);
  files.delete('/b');
  assert.match(error(),/\/a · Line 2.*File not found: \/b/);
  for (const path of ['relative','/a/../b','//host','/dir/','']) {
    files.set('/a','@!include('+path+')');
    assert.match(error(),/absolute project path/);
  }
  files.set('/a','@!include(/b) extra');
  assert.match(error(),/on its own line/);
  files.set('/a','fn test() {}');
  files.set('/b','fn test() {}');
  assert.match(compile('@!include(/b)\n'+main,files).error!.message,/Duplicate.*test/);
  files.set('/a','@!include(/b)');
  files.set('/b','@!include(/a)');
  assert.match(error(),/cycle.*\/main → \/a → \/b → \/a/);
  for (let i=0;i<64;i++) files.set('/'+i,'@!include(/'+(i+1)+')');
  files.set('/64','');
  assert.match(compile('@!include(/0)',files).error!.message,/expansion limit/);
});
test('compiler diagnostics and runtime failures point into the included file',()=>{
  const main = '@!include(/lib)\nfn main(){ fail(); }';
  const files = new Map([['/lib','fn fail(){\n  ?\n}']]);
  for (const expr of ['?', 'let = 3;', 'foo();']) {
    files.set('/lib','fn fail(){\n  '+expr+'\n}');
    const err = compile(main,files).error!;
    assert.match(err.message,/^\/lib · Line 2/);
    assert.equal(err.at.start,files.get('/lib')!.indexOf(expr)+ (expr==='let = 3;' ? 4 : 0));
  }
  files.set('/lib','fn fail(){\n  panic("oops");\n}');
  const b = load(main,files);
  files.clear();
  for(let i=0;i<200 && cpu.step()===1;i++) { /* run to halt */ }
  assert.match(stopReason(b,cpu)!,/oops.*at \/lib line 2$/);
});


const maxSource = 'fn max<T>(a: T, b: T): T { if a > b { a } else { b } }';
test('only referenced generic instances are emitted, reuse code and compare with concrete signedness',()=>{
  const lib = maxSource+'\nfn unused<T>(a: T) { unknown(a); }';
  const b = load(`@!include(/math)
    fn main(){
      *(4000 as *int) = max<int>(-1, 7);
      *(4004 as *uint) = max<uint>(0xffffffff, 7);
      *(4008 as *int) = max<int>(-3, -1);
    }`,new Map([['/math',lib]]));
  run();
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)|0),[7,-1,-1]);
  const a = b.analysis!, signed = a.functions.get('max<int>')!, unsigned = a.functions.get('max<uint>')!;
  assert.equal(a.functions.size,3);
  assert.equal(a.templates.size,2);
  assert.equal(signed.sites.length,2);
  assert.notEqual(signed.entry,unsigned.entry);
  assert.equal(signed.type.name,'(int, int) -> int');
  assert.equal(unsigned.type.name,'(uint, uint) -> uint');
  assert.equal(signed.template!.declared!.name,'T');
  assert.notEqual(signed.node.children[0],unsigned.node.children[0]);
  assert.equal(sourceSpan(b,b.locations[signed.entry]).file,'/math');
  assert.equal(b.assembly!.split('call '+signed.label).length,3);
});
test('generic recursion and forwarding resolve to a finite set of concrete functions',()=>{
  const b = load(`fn main() { *(4000 as *uint) = sum<uint>(5); }
    fn sum<T>(n: T): T { if n == 0 { 0 } else { n + again<T>(n-1) } }
    fn again<U>(x: U): U { sum<U>(x) }`);
  run();
  assert.equal(cpu.memory_read(4000),15);
  assert.equal(b.analysis!.functions.size,3);
  assert.equal(b.analysis!.functions.get('sum<uint>')!.sites.length,2);
});
test('concrete types propagate through arrays, slices, pointers, casts, signatures and sizeof',()=>{
  load(`static get: (&char) -> char = first<char>;
    fn first<T>(a: &T): T { a[0] }
    fn apply<A,B>(value: A, f: (A) -> B): B { f(value) }
    fn id<T>(x: T): T { x }
    fn pair<T>(p: *T): &2 T { let a: &2 T = [*p; 2]; a }
    fn bytes<T>(): uint { sizeof(&3 T) }
    fn narrow<T>(n: uint): T { n as T }
    fn main() {
      let x = narrow<byte>(257);
      let a = id<&2 byte>(pair<byte>(&x));
      *(4000 as *uint) = a[1] as uint;
      *(4004 as *uint) = bytes<char>() + bytes<int>();
      *(4008 as *uint) = apply<&char,char>("hi",get) as uint;
      let f = id<(uint) -> uint>(id<uint>);
      *(4012 as *uint) = f(42);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[1,15,104,42]);
});
test('generic diagnostics preserve file locations and reject unbounded expansion',()=>{
  const invalid = compile('@!include(/lib)\nfn main() { max<bool>(true,false); }',new Map([['/lib',maxSource]]));
  assert.match(invalid.error!.message,/\/lib · Line 1.*max<bool>.*Cannot compare bool/);
  for (const [src,pattern] of [
    ['fn main<T>(){}',/generic entry point/],
    ['fn f<T,T>(){} fn main(){}',/Duplicate type parameter/],
    ['fn f<T>(){} fn main(){ f(); }',/Specify type arguments/],
    ['fn f<T>(){} fn main(){ f<missing>(); }',/Unknown type argument missing/],
    ['fn f<T>(){} fn main(){ f<>(); }',/Expected a type argument/],
    ['fn f<T>(){} fn main(){ f<uint,byte>(); }',/expects 1 type argument/],
    ['fn f<T>(){} fn main(){ f<()>(); }',/must have storage/],
    ['fn f(){} fn main(){ f<uint>(); }',/not a generic function/],
    ['fn f<T>(x:T){} fn main(){ f<uint>(true); }',/Expected uint, got bool/],
    ['fn f<T>(){ f<*T>(); } fn main(){ f<uint>(); }',/specialization limit/],
    ['fn f<T>(){ f<(T,T) -> T>(); } fn main(){ f<uint>(); }',/grows too large/],
    ['fn f<T>(){ sizeof(&100000 T); } fn main(){ f<uint>(); }',/does not fit/],
    ['fn f<T>(){} fn main(){ let x: T = 0; }',/Expected a type/]
  ] as const) assert.match(compile(src).error!.message,pattern,src);
});
test('angle lookahead leaves comparisons, dereferences and shifts intact',()=>{
  load(`fn main(){ let a = 1; let b = 3; let p = &b;
    if a < b && a < *p && a < (b >> 1) + 1 { *(4000 as *uint) = 7; }
  }`);
  run();
  assert.equal(cpu.memory_read(4000),7);
});

test('named and zero-sized values have concrete layouts and pass by value',()=>{
  const b = load(`struct Flag
    struct Pair { first: uint, last: byte }
    struct Data { flag: Flag, pair: Pair, words: &2 uint, next: *Data }
    fn id<T>(x:T): T { x }
    fn change(d: Data): Data { d.pair.first = d.pair.first + 1; d.words[1] = 22; d }
    fn main(){
      let flag = id<Flag>(Flag);
      let pair = Pair {first:8, last:2};
      let d = Data { next: 0 as *Data, pair, words: [10, 11], flag };
      let a = change(id<Data>(d));
      let p = &a.pair.last;
      *p = 44;
      *(4000 as *uint) = sizeof(Flag);
      *(4004 as *uint) = sizeof(Data);
      *(4008 as *uint) = d.pair.first + d.words[1];
      *(4012 as *uint) = a.pair.first + a.words[1] + (a.pair.last as uint);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[0,20,19,75]);
  assert.equal(b.analysis!.main.variables[0].type.size,0);
});
test('tuple expressions, typed singletons, generics and arrays of records',()=>{
  load(`fn swap<A,B>(p:(A,B)): (B,A) { (p.1,p.0) }
    fn main() {
      let one: (int,) = (-3,);
      let a = (one.0, 8,);
      let b = [swap<int,uint>(a); 2];
      b[1].0 = 12;
      *(4000 as *uint) = b[0].0 + b[1].0;
      *(4004 as *int) = b[1].1;
      *(4008 as *uint) = (1,2,3,4,5,6,7,8).7;
      *(4012 as *uint) = (42);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)|0),[20,-3,8,42]);
});
const choiceDecl = 'enum Choice { none, a(uint), b { b: uint }, both { a: uint, b: uint }, }';
test('switch narrows a snapshot, handles every enum payload and returns expressions',()=>{
  const b = load(`io button: switch = switch(_);
    @!include(/choice)
    static zero: Choice = Choice::none;
    fn value(choice: Choice): uint {
      let original = &choice;
      switch choice {
        Choice::none -> 0,
        Choice::a -> choice.0,
        Choice::b -> choice.b,
        Choice::both -> {
          *original = Choice::none;
          choice.a + choice.b
        }
      }
    }
    fn maybe(c: Choice): uint { switch c { Choice::a -> c.0, _ -> 99 } }
    fn main() {
      let c = Choice::both { b: 2, a: 3 };
      *(4000 as *uint) = value(zero) + value(Choice::a(5)) + value(Choice::b { b: 6 }) + value(c);
      *(4004 as *uint) = maybe(c);
      *(4008 as *uint) = sizeof(Choice);
    }`,new Map([['/choice',choiceDecl]]));
  run();
  assert.equal(b.analysis!.records.size,1);
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)),[16,99,12]);
});
test('static aggregate constants pack byte arrays inside word-aligned fields and support forward types',()=>{
  load(`struct Outer { inner: Inner, letter: char }
    static outer: Outer = Outer { letter:'Z', inner:Inner { text:"abc", n:45 } };
    struct Inner { text: &3 char, n: uint }
    fn main(){
      *(4000 as *uint) = outer.inner.text[1] as uint;
      *(4004 as *uint) = outer.inner.n + (outer.letter as uint);
    }`);
  run();
  assert.deepEqual([4000,4004].map(n=>cpu.memory_read(n)),[98,135]);
});
test('a let initializer sees the old local and shadowing retains distinct storage and lifetimes',()=>{
  const b = load(`fn main() {
    let a = 12;
    let p = &a;
    let a = a + 1;
    { let a = "banana"; *(4000 as *uint) = a.size; }
    *(4004 as *uint) = a;
    let a = "banana";
    *(4008 as *uint) = *p + a.size;
  }`);
  run();
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)),[6,13,18]);
  const vars = b.analysis!.main.variables.filter(v=>v.node.text==='a');
  assert.equal(vars[0].until,vars[1].from);
  assert.equal(vars[1].until,vars[3].from);
  assert.match(compile('fn f(x:uint,x:uint){} fn main(){}').error!.message,/Duplicate parameter/);
});
test('invalid layouts, fields and switch arms fail before assembly',()=>{
  for (const [source,pattern] of [
    ['struct Bad { x: Bad } fn main(){}',/Recursive value/],
    ['struct Bad { x:uint,x:byte } fn main(){}',/Duplicate field/],
    ['enum Bad { a, a } fn main(){}',/Duplicate variant/],
    ['struct A { x:uint } fn main(){ let a = A {}; }',/Missing fields/],
    ['struct A { x:uint } fn main(){ A {x: false}; }',/Expected uint/],
    ['struct A(uint) fn main(){}',/named fields/],
    ['fn main(){ (1,).1; }',/no field/],
    ['fn main(){ (1,2,3,4,5,6,7,8,9); }',/at most 8/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); c.0; }',/narrow/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> c.0 }; }',/Missing switch arms/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> c.b, _ -> 0 }; }',/no field/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> true, _ -> 0 }; }',/Expected bool/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { _ -> 0, Choice::a -> 1 }; }',/Unreachable/]
  ] as const) assert.match(compile(source).error!.message,pattern,source);
});

test('generic records share layouts across nested applications, functions, pointers and switches',()=>{
  const b=load(`struct Marker<T>
    struct Box<T> { item: T, marker: Marker<T> }
    enum Maybe<T> { none, some(T), pair { a:T, b:T } }
    fn wrap<T>(v:T): Box<T> { Box<T> { item:v, marker:Marker<T> } }
    fn get<T>(v:Maybe<T>, fallback:T):T {
      switch v {
        Maybe::some -> v.0,
        Maybe::pair -> v.b,
        _ -> fallback,
      }
    }
    fn main(){
      let inner = wrap<uint>(17);
      let outer:Box<Box<uint>>=wrap<Box<uint>>(inner);
      let item:Maybe<Box<uint>> = Maybe<Box<uint>>::some(outer.item);
      *(4000 as *uint) = get<Box<uint>>(item,inner).item;
      *(4004 as *uint) = sizeof(Box<&3 uint>);
      *(4008 as *uint) = get<uint>(Maybe<uint>::pair { a:4, b:9 },0);
      *(4012 as *uint) = sizeof(Marker<int>);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[17,12,9,0]);
  assert.ok(b.analysis!.functions.has('wrap<Box<uint>>'));
  for (const [source,pattern] of [
    ['struct X<T>{ a:T } fn main(){ let x:X = X {a:0}; }',/expects 1/],
    ['struct X<T>{ a:T } fn main(){ X<uint>{a:true}; }',/Expected uint/],
    ['struct X<T>{ a:X<T> } fn main(){ sizeof(X<uint>); }',/Recursive/],
    ['struct X<T>{ a:X<*T> } fn main(){ sizeof(X<uint>); }',/Recursive/],
  ] as const) assert.match(compile(source).error!.message,pattern);
});

test('byte allocations and both generic method forms operate on the original receiver',()=>{
  const b=load(`struct Vec<T> {
  elements: &T,
  size: uint,
}

impl Vec<T> {
  fn new(elements: &T): Self {
    Self { elements, size: elements.size }
  }
  fn first(self): T { self.elements[0] }
  fn free(self) {
    free(self.elements);
    self.size = 0;
  }
}

fn Vec<T>.last(self): T { self.elements[self.size - 1] }

fn main() {
  let v = Vec<byte>::new(alloc(2));
  defer v.free();
  v.elements[0] = 12;
  v.elements[1] = 30;
  *(4000 as *uint) = (v.first() + v.last()) as uint;
}
`);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.ok(b.analysis!.functions.has('Vec<byte>::free'));
  assert.ok(b.analysis!.functions.has('Vec<byte>::last'));
});

test('defer preserves results and runs in reverse order on all normal exits',()=>{
  load(`
struct Item { x:uint }
fn Item.set(self,x:uint){ self.x=x; }
fn append(n:uint){ *(8000 as *uint) = *(8000 as *uint)*10+n; }
fn value():Item {
  let v=Item{x:12};
  defer append(4);
  defer v.set(0);
  { defer append(3); return v; }
}
fn main(){
  let n=0;
  loop {
    n=n+1;
    defer append(n);
    if n==1 {continue;}
    break;
  }
  let x=value();
  *(8004 as *uint)=x.x;
  let a=6;
  defer append(a);
  let a=5;
  defer append(a);
}`);
  run();
  assert.equal(cpu.memory_read(8000),123456);
  assert.equal(cpu.memory_read(8004),12);
});

test('only byte allocation is built in, and null is an ordinary name',()=>{
  assert.match(compile('fn main(){alloc<uint>(1);}').error!.message,/not a generic function/);
  assert.match(compile('fn main(){let p:*uint=null;}').error!.message,/Unknown variable null/);
  assert.match(compile('fn alloc(){} fn main(){}').error!.message,/reserved/);
  load('fn null():uint{42} fn main(){*(4000 as *uint)=null();}');
  run();
  assert.equal(cpu.memory_read(4000),42);
  const failed=load('fn main(){free(0 as *byte);}');
  let status=1;
  for(let i=0;i<500 && status===1;i++) status=cpu.step();
  assert.equal(status,12);
  assert.match(stopReason(failed,cpu)!,/Invalid or repeated free/);
});

test('an included generic alloc can call the byte allocator',()=>{
  const lib='fn alloc<T>(n:uint): &byte { alloc(n + 1) }';
  load('@!include(/mem)\nfn main(){let f=alloc<uint>; let b=f(3); defer free(b); *(4000 as *uint)=b.size;}',new Map([['/mem',lib]]));
  run();
  assert.equal(cpu.memory_read(4000),4);
});

test('reject concrete impls and invalid cleanup or receiver signatures',()=>{
  for(const src of [
    'struct V<T> impl V<uint>{fn f(self){}} fn main(){}',
    'struct V<T> impl V{fn f(self){}} fn main(){}',
    'struct V impl V {fn f(x:uint,self){}} fn main(){}',
    'struct V impl V {fn f(self:uint){}} fn main(){}',
    'struct V impl V {fn new():Self{Self}} fn main(){let v=V; v.new();}',
    'fn main(){defer 1;}',
    'fn f(n:uint){} fn main(){defer f({return;});}',
  ]) assert.ok(compile(src).error,src);
});


test('qualified and dot calls have the same receiver address, code and effects',()=>{
  const common=`struct Vec<T>{ value:T, count:uint }
    impl Vec<T>{
      fn new(x:T):Self{Self{value:x,count:0}}
      fn first(self):T {self.value}
    }
    fn Vec<T>.update(self, n:T, i:uint, j:uint){self.value=n; self.count=i+j;}
    fn main(){
      let v=Vec<uint>::new(1);
      v.update(23,10,32);
      *(4000 as *uint) = v.first();
      *(4004 as *uint) = v.count;
    }`;
  const dot=load(common);
  run();
  const qualified=load(common.replace('v.update(', 'Vec<uint>::update(v,').replace('v.first()', 'Vec<uint>::first(v)'));
  assert.deepEqual(qualified.program!.words,dot.program!.words);
  run();
  assert.equal(cpu.memory_read(4000),23);
  assert.equal(cpu.memory_read(4004),42);
  assert.match(compile(common.replace('v.first()', 'Vec<int>::first(v)')).error!.message,/Expected/);
  assert.ok(compile('struct S fn S.other(x:*S){} fn main(){ let s=S; S::other(s); }').error);
});

test('pointer receivers and Self keep their declared type in nested method calls',()=>{
  load(`struct Counter { value:uint }
    impl Counter {
      fn add(self,n:uint) { self.value=self.value+n; }
      fn bump(self){Self::add(self,1); self.add(1);}
    }
    fn main(){
      let c=Counter{value:4};
      let p=&c;
      p.bump();
      Counter::bump(c);
      *(4000 as *uint)=p.value;
    }`);
  run();
  assert.equal(cpu.memory_read(4000),8);
});

test('shared dependencies expand once in either order with original source locations',()=>{
  const files = new Map([
    ['/std/mem','fn mem(): uint { 21 }'],
    ['/std/string','@!include(/std/mem)\nfn string(): uint { mem() }'],
  ]);
  for (const paths of [['/std/mem','/std/string'],['/std/string','/std/mem']]) {
    const main = paths.map(p=>'@!include('+p+')\n').join('')+'fn main(){ *(4000 as *uint) = string() + mem(); }';
    const b = load(main,files);
    run();
    assert.equal(cpu.memory_read(4000),42);
    assert.deepEqual([...b.included],paths);
    for (const [name,file,line] of [['mem','/std/mem',1],['string','/std/string',2],['main','/main',3]] as const) {
      const fn = b.analysis!.functions.get(name)!;
      const span = sourceSpan(b,fn.node);
      assert.equal(span.file,file);
      assert.equal(span.line,line);
      assert.equal(span.start,(files.get(file) ?? main).indexOf('fn '+name));
      assert.equal(sourceSpan(b,b.locations[fn.entry]).file,file);
    }
  }
});

test('include placement is checked before skipping an already included file',()=>{
  const source = '@!include(/lib)\r\nfn main(){\r\n  @!include(/lib)\r\n}';
  const b = compile(source,new Map([['/lib','fn helper(){}']]));
  assert.equal(b.program,undefined);
  assert.match(b.error!.message,/^\/main · Line 3, column 3.*@!include.*top level/);
  assert.equal(b.error!.at.start,source.lastIndexOf('@!include'));
  assert.equal(source.slice(b.error!.at.start,b.error!.at.end).trimEnd(),'@!include(/lib)');
});

test('misplaced directives report the original included file and line',()=>{
  const lib = 'fn f(){\n  if true {\n    @!include(/missing)\n  }\n}';
  const b = compile('@!include(/lib)\nfn main(){}',new Map([['/lib',lib]]));
  assert.match(b.error!.message,/^\/lib · Line 3, column 5.*top level/);
  assert.equal(b.error!.at.start,lib.indexOf('@!include'));
});

test('includes between declarations ignore delimiters in strings, comments and asm',()=>{
  const main = [
    'fn prior(){ let s = "{ //"; let c = \'}\'; } // {',
    'asm fn raw(){',
    '  mov a, \'{\' ; @!include(/missing)',
    '  ret',
    '}',
    'struct Flag<T>',
    '  @!include(/lib)',
    'fn main(){ *(4000 as *uint) = answer(); }',
  ].join('\n');
  const b = load(main,new Map([['/lib','fn answer():uint { 42 }']]));
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.equal(sourceSpan(b,b.analysis!.main.node).line,8);
});

function sourceStep(mode: StepMode, build: ReturnType<typeof load>) {
  const arrived = stepDestination(mode,cpu,build);
  for (let i=0; i<10000; i++) {
    assert.equal(cpu.step(),1);
    if (arrived(cpu.pc())) return build.locations[cpu.pc()].line;
  }
  assert.fail('line step did not reach its destination');
}

test('line stepping skips nested calls, enters indirect calls and returns to the caller',()=>{
  const source = [
    'asm fn raw(x:uint):uint { ret }',
    'fn twice(x:uint):uint {',
    '  raw(x+x)',
    '}',
    'fn main(){',
    '  let f = twice;',
    '  let x = f(21);',
    '  *(4000 as *uint) = x;',
    '}',
  ].join('\n');
  const start = ()=>{
    const b=load(source);
    assert.equal(cpu.call_depth(),0);
    assert.equal(sourceStep('over',b),6);
    assert.equal(sourceStep('over',b),7);
    assert.equal(cpu.call_depth(),1);
    return b;
  };
  const b=start();
  assert.equal(sourceStep('into',b),2);
  assert.equal(cpu.call_depth(),2);
  assert.equal(sourceStep('into',b),3);
  assert.equal(sourceStep('into',b),1);
  assert.equal(cpu.call_depth(),3);
  // The call is the last expression, so its return PC is in twice's epilogue.
  const resume = cpu.memory_read(cpu.register_sp());
  sourceStep('out',b);
  assert.equal(cpu.pc(),resume);
  assert.equal(cpu.call_depth(),2);
  assert.equal(sourceStep('out',b),7);
  assert.equal(cpu.call_depth(),1);
  assert.equal(sourceStep('over',b),8);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.equal(cpu.call_depth(),0);
  assert.equal(sourceStep('over',start()),8);
  assert.equal(cpu.call_depth(),1);
});

test('same-line recursion steps out exactly one frame',()=>{
  const b=load('fn recurse(n:uint):uint { if n==0 {1} else { recurse(n-1) } }\nfn main(){\n let x=recurse(3);\n}');
  assert.equal(sourceStep('over',b),3);
  assert.equal(sourceStep('into',b),1);
  assert.equal(sourceStep('into',b),1);
  assert.equal(cpu.call_depth(),3);
  assert.equal(sourceStep('out',b),1);
  assert.equal(cpu.call_depth(),2);
  assert.equal(sourceStep('out',b),3);
  assert.equal(cpu.call_depth(),1);
});

test('five equivalent method lambda forms, mutation through a pointer and ordinary loop conditions', () => {
  const b = load(`struct String { chars: &char }
fn String.foreach(self, action: (*char) -> ()) {
  let idx = 0;
  while idx < self.chars.size {
    action(self.chars.ptr + idx);
    idx = idx + 1;
  }
}
fn main() {
  let str = String { chars: "ab" };
  str.foreach({ c: *char -> *c = 'a' });
  str.foreach() { c: *char -> *c = 'b' }
  str.foreach { c: *char -> *c = 'c' }
  str.foreach { c -> *c = 'd' }
  str.foreach { *it = ((*it as uint) + 1) as char }
  if str.chars[1] != 'e' { panic(); }
}`);
  const lambdas = [...b.analysis!.functions.values()].filter(fn=>fn.node.kind==='Lambda');
  assert.equal(lambdas.length,5);
  assert.deepEqual(lambdas.map(fn=>fn.variables[0].node.text),['c','c','c','c','it']);
  run();
});

test('contextual parameters, generic callbacks, explicit returns and trailing calls with arguments', () => {
  load(`fn apply<T>(x: T, f: (T) -> T): T { f(x) }
fn choose(f: (uint, uint) -> bool): bool { f(4, 9) }
fn main() {
  let add = { a: uint, b: uint -> a + b };
  let pred: (uint) -> bool = { it > 2 };
  let f = { x: uint -> if x == 0 { return 7; } x };
  let n = apply<uint>(add(2, 3)) { x -> x * 2 };
  let m = apply<uint>(n, { it + 1 });
  if pred(m) {
    if (choose { a, b: uint -> a < b }) {
      *(24000 as *uint) = m + f(0);
    }
  }
}`);
  run();
  assert.equal(cpu.memory_read(24000),18);
});

test('lambda frames support generics, statics, zero arguments, locals, defers and returned pointers', () => {
  load(`static inc: (uint) -> uint = { it + 1 };
static counter: uint = 0;
fn bump() { counter = inc(counter); }
fn identity<T>(): (T) -> T { { value: T -> let copy = value; copy } }
fn run(f: () -> uint): uint { f() }
fn main() {
  let a = identity<uint>();
  let b = identity<byte>();
  let outer = { -> 4 };
  let result = run { defer bump(); return 8; };
  let block = { let n = 1; n + 2 };
  *(24000 as *uint) = a(result) + outer() + counter + block + (b(5) as uint);
}`);
  run();
  assert.equal(cpu.memory_read(24000),21);
});

test('implicit lambdas in deferred arguments and nested return types keep distinct scopes', () => {
  load(`fn invoke(f: (uint) -> ()) { f(3); }
fn main() {
  let factory: () -> (uint) -> uint = { { it + 2 } };
  let f = factory();
  *(24000 as *uint) = f(5);
  defer invoke({ *(24000 as *uint) = *(24000 as *uint) + it; return; });
}`);
  run();
  assert.equal(cpu.memory_read(24000),10);
});

test('lambda diagnostics and scope boundaries', () => {
  for (const [body,reason] of [
    ['let f = { x -> x };', /Cannot infer type/],
    ['let n = 4; let f: (uint) -> uint = { it + n };', /cannot capture local n/],
    ['let f: (uint, uint) -> uint = { it };', /Implicit it/],
    ['let f: (uint) -> uint = { -> 1 };', /Expected 1 lambda parameter/],
    ['let f: (uint) -> bool = { it + 1 };', /Expected bool/],
    ['let f: (uint) -> uint = { x: byte -> x };', /Expected uint/],
    ['let f = { x: uint -> if x == 0 { return true; } x };', /Expected bool/],
    ['while true { let f = { -> break; }; }', /outside a loop/],
    ['let x = 2; let f = { x: uint, x: uint -> x };', /Duplicate parameter/],
    ['other { 2 };', /final function pointer/],
  ] as const) {
    const r = compile('fn other(n: uint) {} fn main() { '+body+' }');
    assert.match(r.error?.message ?? '',reason,body);
  }
});

test('repo aliases follow the declaring repository, local roots and canonical include guards',()=>{
  const a='https://example.org/first.git', b='https://example.net/second.git';
  const files = new Map([
    ['/mem','fn local():uint { 100 }'],
    [a+'#/mem','fn first():uint { 20 }'],
    [b+'#/mem','fn second():uint { 3 }'],
    [a+'#/api','@!repo(lib, '+b+')\n@!include(/mem)\n@!include(lib/mem)']
  ]);
  const body = '@!include(/mem)\n@!repo(lib, '+a+')\n@!repo(lib, '+a+')\n@!repo(alias, '+a+')\n@!include(lib/api)\n@!include(alias/mem)\nfn main(){ *(24000 as *uint)=local()+first()+second(); }';
  const result = load(body,files);
  run();
  assert.equal(cpu.memory_read(24000),123);
  assert.deepEqual([...result.included],['/mem',a+'#/api',a+'#/mem',b+'#/mem']);
  assert.equal(compile(body).missing,undefined);
  assert.equal(compile(body,new Map([['/mem','']])).missing,a+'#/api');
  files.set(b+'#/mem','@!repo(back, '+a+')\n@!include(back/api)');
  assert.match(compile(body,files).error!.message,/Include cycle/);
  files.set(b+'#/mem','fn second():uint { missing }');
  assert.equal(compile(body,files).error!.at.file,b+'#/mem');
});

test('repo declarations are top level and reject redefinitions and traversal',()=>{
  const first='@!repo(lib, https://example.org/first.git)\n';
  const main='fn main(){}';
  assert.ok(compile(first+first+main).program);
  assert.match(compile(first+'@!repo(lib, https://example.org/other.git)\n'+main).error!.message,/alias lib already/);
  assert.match(compile('fn main(){\n'+first+'}').error!.message,/top level/);
  assert.match(compile('@!include(lib/mem)\n'+main).error!.message,/Unknown repository alias/);
  assert.match(compile(first+'@!include(lib/../mem)\n'+main).error!.message,/absolute project path/);
  assert.ok(compile('// '+first+'fn main(){let s="@!repo(lib, https://example.org/a.git)";}').program);
});

test('inferred functions share specializations with explicit calls and use numeric context',()=>{
  const b=load(maxSource+`
    fn identity<T>(x:T):T {x}
    fn zero<T>():T {0}
    fn main(){
      let small:byte = 6;
      let n=max(3,small);
      let neg=max(3,-2);
      let s:int=max(1,8);
      let v:byte=zero();
      let p:(uint)->uint=identity;
      *(4000 as *uint)=p(identity(40))+identity<uint>(2);
      *(4004 as *uint)=(n as uint)+(neg as uint)+(s as uint)+(v as uint);
    }`);
  run();
  assert.deepEqual([4000,4004].map(x=>cpu.memory_read(x)),[42,17]);
  const f=b.analysis!.functions;
  assert.equal(f.get('identity<uint>')!.sites.length,3);
  assert.equal(f.get('max<int>')!.sites.length,2);
  assert.ok(f.has('max<byte>') && f.has('zero<byte>'));
});

test('generic inference checks arguments once, independently of runtime order',()=>{
  const b=load(`static calls:uint=0;
    fn record(x:uint):uint {calls=calls*10+x; x}
    fn left<T>(x:T,y:T):T { x }
    fn apply<A,B>(v:A,f:(A)->B):B { f(v) }
    fn main(){
      let n = left(apply(record(1)){ it+1 },record(2));
      *(4000 as *uint)=calls*10+n;
    }`);
  run();
  assert.equal(cpu.memory_read(4000),122);
  assert.equal([...b.analysis!.functions.values()].filter(f=>f.node.kind==='Lambda').length,1);
  assert.equal(b.analysis!.functions.get('apply<uint, uint>')!.sites.length,1);
});

test('generic callbacks, implicit it, typed lambdas and generic function references',()=>{
  const b=load(`fn id<T>(x:T):T {x}
    fn apply<A,B>(v:A,f:(A)->B):B { f(v) }
    fn reverse<A,B>(f:(A)->B,v:A):B { f(v) }
    fn main(){
      let n=apply(3){ it>1 };
      let v=apply(8){ a:byte -> a as uint };
      let c=reverse({ x -> x+1 },v);
      *(4000 as *uint)=apply(c,id)+(n as uint);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),10);
  for (const name of ['apply<uint, bool>','apply<byte, uint>','reverse<uint, uint>','id<uint>'])
    assert.ok(b.analysis!.functions.has(name),name);
});

test('infer generic records and associated functions inside another specialization',()=>{
  const b=load(`struct Box<T> { item:T }
    struct Flag<T>
    enum Maybe<T> { none, some(T), pair { x:T, y:T } }
    impl Box<T> {
      fn new(item:T):Self { Self {item} }
      fn get(self):T {self.item}
    }
    fn wrap<T>(item:T): Box<T> { Box {item} }
    fn read<T>(v:Maybe<T>,other:T):T {
      switch v {Maybe::some -> v.0, Maybe::pair -> v.y, _ -> other}
    }
    fn main(){
      let b=Box::new(Box {item:12});
      let c=wrap(b);
      let d=Box::get(c);
      let none:Maybe<uint>=Maybe::none;
      let marker:Flag<bool>=Flag;
      let m=Maybe::pair {y:d.get().item,x:1};
      *(4000 as *uint)=read(none,3)+read(m,1)+read(Maybe::some(4),9);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),19);
  assert.ok(b.analysis!.functions.has('Box<Box<uint>>::new'));
  assert.ok(b.analysis!.functions.has('wrap<Box<Box<uint>>>'));
});

test('infer array, tuple, pointer and slice types with the existing array borrow conversion',()=>{
  const b=load(`fn head<T>(s:&T):T {s[0]}
    fn first<T>(a:&2 T):T { a[0] }
    fn select<A,B>(x:(A,*B)):B { *x.1 }
    fn main(){
      let a=[10,11];
      let v=head(&a);
      let t=select((true,&v));
      *(4000 as *uint)=t+first(a)+(head("A") as uint);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),85);
  assert.ok(b.analysis!.functions.has('select<bool, uint>'));
});

test('inference errors at the call site, and concrete type annotations remain required',()=>{
  for(const [src,re] of [
    ['fn f<T>():uint { sizeof(T) } fn main(){f();}',/Cannot infer T.*f<T>/],
    ['fn id<T>(x:T):T{x} fn main(){let f=id;}',/Cannot infer T/],
    ['enum E<T>{none} fn main(){let a=E::none;}',/Cannot infer T/],
    ['fn dup<T>(x:(T,T)){} fn main(){dup((true,1));}',/Conflicting types for T/],
    ['fn f<T>(x:T,y:T){} fn main(){f(true,1);}',/Expected bool, got uint/],
    ['fn f<T>(x:T){} fn main(){f();}',/expects 1/],
    ['struct Box<T>{v:T} fn main(){let b:Box = Box {v:0};}',/expects 1/],
    ['fn f<T>(x:T):T{x} fn main(){let a:byte=f(256);}',/out of range/],
  ] as const) assert.match(compile(src).error?.message ?? '',re,src);
  const err=compile('@!include(/lib)\nfn main(){}',new Map([['/lib','fn empty<T>(){}\nfn g(){empty();}']])).error!;
  assert.match(err.message,/\/lib · Line 2.*Cannot infer T/);
});

test('sequence type syntax is separate from address expressions and array literals',()=>{
  for(const [statement, message] of [
    ['let bad = &3;', /addressable value/],
    ['let bad: &3 = [0;3];', /Expected a type/],
    ['let bad: &0 byte = [0];', /Array length/],
    ['sizeof(&3 ());', /element type with storage/],
    ['let old: [uint; 2] = [1,2];', /Fixed arrays use &5 T/],
    ['let old: &[char] = "ab";', /Slice types use &T/],
    ['let bad: &3 uint = [1,2];', /Expected &3 uint, got &2 uint/],
  ] as const) assert.match(compile('fn main(){'+statement+'}').error?.message ?? '',message,statement);
  load('fn main(){let p: *&3 uint = &[7;3]; let x: &uint = p; *(4000 as *uint) = x[1];}');
  run();
  assert.equal(cpu.memory_read(4000),7);
});

test('inline parents, grouped imports, qualified records, generic methods and two file layouts',()=>{
  const src=`mod moduleA {
    mod module1;
    struct SomeType { n: uint }
    fn id<T>(x:T):T{x}
  }
  use moduleA::{module1::{SomeType1, read as get}, SomeType};
  fn main(){
    let x=SomeType {n:20};
    let y=SomeType1::new(moduleA::id(22));
    *(4000 as *uint)=get(x)+y.read();
  }`;
  const child=`use super::SomeType;
    struct SomeType1<T> { n:T }
    impl SomeType1<T> {fn new(n:T):Self{ Self{n} } fn read(self):T{self.n}}
    fn read(v:SomeType):uint{v.n}`;
  for (const path of ['/moduleA/module1.mbr','/moduleA/module1.ember','/moduleA/module1/mod.mbr','/moduleA/module1/mod.ember']){
    const b=load(src,new Map([[path,child]]));
    assert.deepEqual([...b.included],[path]);
    assert.equal(sourceSpan(b,b.analysis!.functions.get('moduleA::module1::read')!.node).file,path);
    assert.ok(b.analysis!.functions.has('moduleA::module1::SomeType1<uint>::read'));
    assert.ok(b.analysis!.functions.has('moduleA::id<uint>'));
    run();
    assert.equal(cpu.memory_read(4000),42);
  }
});

test('namespaces isolate records and mutable statics and honor local shadowing',()=>{
  load(`mod a {
    static x:uint=19;
    struct Box{n:uint}
    fn read():Box{ x=x+1; Box { n:x } }
  }
  mod b {
    use crate::a::read as first;
    static x:uint=21;
    struct Box{n:uint}
    fn read():Box{ Box{n:x+first().n} }
  }
  use b::*;
  fn one():uint{1}
  fn main(){
    let one=0;
    let f=read;
    let read=1;
    let b:Box=f();
    *(4000 as *uint)=b.n+crate::one()+one;
    *(4004 as *uint)=a::x+x+read;
  }`);
  run();
  assert.deepEqual([4000,4004].map(p=>cpu.memory_read(p)),[42,42]);
});

test('external module dependencies and library roots have their own crate and cannot declare IO',()=>{
  const files=new Map([['/lib.ember','mod mem; use mem::read; fn value():uint{41}'],
    ['/mem/mod.mbr','fn read():uint{crate::value()+1}']]);
  const checked=compile('',files);
  assert.ifError(checked.error);
  assert.equal(checked.library,'/lib.ember');
  assert.equal(checked.program,undefined);
  assert.ok(checked.analysis!.functions.has('mem::read'));
  const src='use lib::read; fn value():uint{0} fn main(){ *(4000 as *uint)=read(); }';
  load(src,files);
  run();
  assert.equal(cpu.memory_read(4000),42);
  files.set('/mem/mod.mbr','// device\nio lamp1: lamp;\nfn read():uint{0}');
  for(const root of ['',src]){
    const error=compile(root,files).error!;
    assert.equal(error.at.file,'/mem/mod.mbr');
    assert.equal(error.at.line,2);
    assert.match(error.reason,/Libraries cannot declare IO/);
  }
});

test('module diagnostics reject missing, duplicate, ambiguous and leaked names',()=>{
  for(const [src,re] of [
    ['mod a; fn main(){}',/Module not found.*a.mbr.*a\/mod.ember/],
    ['mod a {} mod a {} fn main(){}',/Duplicate module/],
    ['mod a {fn main(){}}',/Missing function main/],
    ['mod a { fn item(){} } fn main(){item();}',/Unknown function item/],
    ['fn item(){} mod a { fn f(){item();} } fn main(){}',/Unknown function a::item/],
    ['mod a {} use a::nope; fn main(){}',/Unresolved import a::nope/],
    ['mod a {struct X} mod b {struct X} use a::X; use b::X; fn main(){}',/Conflicting name X/],
    ['use super::item; fn main(){}',/No parent/],
    ['mod a { fn f(){}',/Unclosed module/],
  ] as const) assert.match(compile(src).error?.message??'',re,src);
  const files=new Map([['/a.mbr','mod child;'],['/a/mod.ember','']]);
  assert.match(compile('mod a; fn main(){}',files).error!.message,/Ambiguous.*a.mbr.*a\/mod.ember/);
  files.delete('/a/mod.ember');
  files.set('/a/child.mbr','// 🙂\nfn bad(){ unknown(); }');
  const err=compile('mod a; fn main(){}',files).error!;
  assert.equal(err.at.file,'/a/child.mbr');
  assert.equal(err.at.start,files.get('/a/child.mbr')!.indexOf('unknown'));
  assert.equal(err.at.line,2);
});

test('qualified enum arms, module handlers and imports work in the expression inspector',()=>{
  const src=`io key: switch = switch(driver::handler);
    mod driver {
      enum Choice<T> {none, one(T)}
      fn handler(){}
      fn answer():Choice<uint>{Choice::one(42)}
    }
    use driver::answer;
    fn main(){ let item=answer(); *(4000 as *uint)=switch item {
        driver::Choice::one -> item.0, driver::Choice::none -> 0
    }; }`;
  load(src);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.ok(compile(src,new Map(),'answer()').program);
  assert.ok(compile(src,new Map(),'driver::answer()').program);
});

test('library heap spans aligned RAM after all statics without a runtime allocator',()=>{
  const lib='static heap: &byte; fn alloc(n:uint):&byte {heap[..n]}';
  const build=load(`io display:textout=textout(3);
    use lib::{heap,alloc};
    static n:uint=23;
    fn main(){
      let b=alloc(1);
      b[0]=n as byte;
      heap[heap.size-1]=42;
      display[0]='A';
    }`,new Map([['/lib.mbr',lib]]));
  const p=build.program!;
  const base=p.words.length*4;
  const descriptor=p.symbols.get(build.analysis!.globalLabels.get('lib::heap')!.toUpperCase())!;
  assert.equal(descriptor,base-8);
  assert.equal(cpu.memory_read(descriptor),base);
  assert.equal(cpu.memory_read(descriptor+4),126972-base);
  assert.doesNotMatch(build.assembly!,/^__(alloc|free|heap):/m);
  run();
  assert.equal(cpu.memory_byte(base),23);
  assert.equal(cpu.memory_byte(126971),42);
  assert.equal(cpu.text_byte(126973,0),65);
});

test('a linked heap has one owner and cannot overlap the legacy allocator',()=>{
  for(const [source,re] of [
    ['static heap:&uint; fn main(){}',/static heap: &byte/],
    ['static other:&byte; fn main(){}',/Expected =/],
    ['mod a{static heap:&byte;} mod b{static heap:&byte;} fn main(){}',/Only one/],
    ['static heap:&byte; fn main(){alloc(1);}',/Import its alloc/],
    ['static heap:&byte; fn main(){free(heap);}',/Import its free/],
    ['static heap:&byte; fn main(){let f=alloc;}',/Import its alloc/]
  ] as const) assert.match(compile(source).error?.message ?? '',re,source);
  const b=load('static heap:uint=42; fn main(){let s=alloc(heap);free(s);}');
  assert.ok(b.analysis!.helpers.has('alloc'));
  run();
});
