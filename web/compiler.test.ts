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
  assert.equal(cpu.configure(p.memoryBytes,p.stackBytes),1);
  assert.equal(cpu.enable_stack(), 1);
  for (const word of p.words) assert.equal(cpu.append(word), 1);
  return result;
}
function run(top = 1048576) {
  for (let i=0;i<5000;i++) {
    const status = cpu.step();
    if (status === 12) {
      assert.equal(cpu.register_sp(), top);
      assert.equal(cpu.register_f(), 0);
      return;
    }
    assert.equal(status, 1, 'PC ' + cpu.pc());
  }
  assert.fail('program did not halt');
}
const factorial = `fn factorial(n: Uint): Uint {
  if n <= 1 { 1 } else { n * factorial(n - 1) }
}
fn main(): () {
  let result: Uint = factorial(5);
  *(1000 as *Uint) = result;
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
  load(`fn foo(a:Uint,b:Uint,c:Uint,d:Uint,e:Uint): Uint {
    if a == 0 { return e; }
    return a + 2*b + 3*c + 4*d + foo(0,0,0,0,e);
  }
  fn main() {
    let p = 4000 as *Uint;
    let i = 0;
    while i < 4 { *(p + i) = i; i = i + 1; }
    *p = foo(1,2,3,4,5);
    *(&i) = 0xffffffff;
    *(p+1) = i;
    loop { if i == 0 { break; } i = i+1; continue; }
    *(p+3) = (20 % 7) + ((false && (1/0 == 1)) as Uint);
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)>>>0),[35,4294967295,2,6]);
});
test('removed device declarations point to the board and io is usable as a name', () => {
  for (const decl of ['key: TextIn = textIn(_)', 'lamp1: Lamp', 'out: TextOut = textOut(32)', 'button: Switch = switch(_)']) {
    const b = compile('io ' + decl + '\nfn main() {}');
    assert.equal(b.program, undefined);
    assert.match(b.error!.message, /removed.*Hardware/);
  }
  const b = load('fn main() { let io = 3; *(4000 as *Uint) = io; }');
  assert.doesNotMatch(b.assembly!, /@io:/i);
  run();
  assert.equal(cpu.memory_read(4000), 3);
});
test('multiple type errors keep source locations without cascading through failed lets or calls',()=>{
  const main=`mod util;
fn main(){
  let n=util::bad();
  let m=n;
  util::bad();
  let flag:Bool=42;
  missing();
}`;
  const file='// 🐦\nfn bad() = unknown();\nfn next(){oops();}';
  const b=compile(main,new Map([['/util.mbr',file]]));
  assert.equal(b.program,undefined);
  assert.equal(b.assembly,undefined);
  assert.equal(b.analysis,undefined);
  assert.ok(b.ast);
  assert.equal(b.error,b.diagnostics[0]);
  assert.deepEqual(b.diagnostics.map(({at,reason})=>[at.file??'/main',at.line,reason]),[
    ['/util.mbr',2,'Unknown function util::unknown'],
    ['/main',6,'Expected Bool, got Uint'],
    ['/main',7,'Unknown function missing'],
    ['/util.mbr',3,'Unknown function util::oops'],
  ]);
  const {start,end}=b.diagnostics[0].at;
  assert.equal(file.slice(start,end),'unknown');
});

test('syntax recovery resumes after bad statements and declarations and stops before checking',()=>{
  const b=compile('fn f(){let a=; let b=; nope();}\nfn g() = ;\nfn main(){let n = ;}');
  assert.deepEqual(b.diagnostics.map(e=>e.at.line),[1,1,2,3]);
  assert.ok(b.diagnostics.every(e=>e.reason.startsWith('Expected ')));
  assert.equal(b.ast,undefined);
  assert.equal(b.program,undefined);
  const many=compile('fn main(){'+'let a=;'.repeat(100)+'}');
  assert.equal(many.diagnostics.length,32);
  assert.equal(many.program,undefined);
  assert.deepEqual(compile('fn main(){}').diagnostics,[]);
});

test('diagnostics collect import and path failures without reporting uses of missing imports',()=>{
  const b=compile('mod lib {} use lib::{one,two}; fn main(){one::foo();}');
  assert.deepEqual(b.diagnostics.map(e=>e.reason),['Unresolved import lib::one','Unresolved import lib::two']);
  const paths=compile('mod api{} fn main(){::api::missing::f(); other::bad();}');
  assert.equal(paths.diagnostics.length,2);
  assert.match(paths.diagnostics[0].reason,/Unknown item missing/);
  assert.match(paths.diagnostics[1].reason,/Unknown module or type other/);
});

test('diagnostics survive generics, lambdas, shadowing and loop errors',()=>{
  const b=compile(`fn bad<T>(x:T):T { first(); second(); x }
    fn main(){
      let n=bad(1);
      let x=1;
      let f:(Uint)->Uint={arg -> third(); arg};
      let y=x;
      loop { fourth(); }
      break;
      let x=oops();
      let z=x;
      let x=true;
      let ok:Bool=x;
    }`);
  assert.deepEqual(b.diagnostics.map(e=>e.reason),[
    'Unknown function third','Unknown function fourth','Break outside a loop','Unknown function oops',
    'In bad<Uint> · Unknown function first','In bad<Uint> · Unknown function second'
  ]);
});

test('all library diagnostics map to the chosen root, including static initializers',()=>{
  const b=compile('',new Map([['/lib.ember','static x:Uint=true;\nstatic flag:Bool=1;\nfn f(){missing();}']]));
  assert.deepEqual(b.diagnostics.map(d=>[d.at.file,d.at.line]),[['/lib.ember',1],['/lib.ember',2],['/lib.ember',3]]);
});

test('errors retain earlier stages and never return runnable output', () => {
  for (const [source,pattern] of [
    ['fn main() { let n = if true { 1 } else { () }; }', /Expected Uint/],
    ['fn main(){ return 42; }', /Expected \(\)/],
    ['fn main(){ foo(); }', /Unknown function/],
    ['fn main(){ let x = 0; { let y = x; } x = y; }', /Unknown variable/],
  ] as const) {
    const build = compile(source);
    assert.equal(build.program,undefined);
    assert.ok(build.tokens.length);
    assert.match(build.error!.message,pattern);
  }
});

test('function declarations use colon, saved drafts migrate without changing signatures or strings', () => {
  const old = 'fn pass(f: (Int) -> Int) -> (Int) -> Int { f } // fn f() -> Int';
  const next = 'fn pass(f: (Int) -> Int): (Int) -> Int { f } // fn f() -> Int';
  assert.equal(upgradeDeclarations(old),next);
  assert.equal(upgradeDeclarations(next),next);
  assert.match(compile('fn main() -> () {}').error!.message,/return type/);
});

test('signed arithmetic, comparison, shifts and canonical casts', () => {
  load(`fn main(): () {
    let p = 3000 as *Int;
    let n: Int = -7;
    *p = n / 2;
    *(p+1) = n % 2;
    *(p+2) = n >> 1;
    *(p+3) = (n < 1 && 0 > n) as Int;
    *(p+4) = -2147483648 / -1;
    *(p+5) = ((256 as Bool) as Int);
    *(p+6) = (193 as Char) as Int;
  }`);
  run();
  assert.deepEqual(Array.from({length:7},(_,i)=>cpu.memory_read(3000+i*4)|0),[-3,-1,-4,1,-2147483648,1,65]);
});

test('statics, ASCII literals, arrays, implicit slice conversion, slicing and string arguments', () => {
  const b=load(String.raw`static buf: &256 Char = ['\0'; 256];
    static cursor: Uint = 0;
    fn append(s: &Char): () {
      let i = 0;
      while i < s.size {
        buf[cursor] = s[i];
        cursor = cursor + 1;
        i = i + 1;
      }
    }
    fn main() {
      let a: &2 Char = ['A','B'];
      let b: &3 Char = "CDE";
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
  load(`fn add(n: Int): Int { n + 2 }
    fn sub(n: Int): Int { n - 3 }
    fn pick(): (Int) -> Int { add }
    fn pair(x: Int): &2 Int { [x, x + 1] }
    fn apply(a: Int, b: Int, s: &Int, f: (Int) -> Int): &Int {
      s[0] = f(a + b + s[1]);
      s
    }
    fn main() {
      let ops: &2 (Int) -> Int = [sub,pick()];
      let data = pair(9);
      let copy = data;
      let view = apply(2, 4, &data, ops[1]);
      *(3000 as *Int) = ops[0](view[0]);
      *(3004 as *Int) = copy[0];
      *(3008 as *Int) = data[0];
    }`);
  run();
  assert.deepEqual([3000,3004,3008].map(i=>cpu.memory_read(i)),[15,9,18]);
});

test('local repeat array and pointer to array', () => {
  load(`fn set(a: *&256 Uint) { (*a)[255] = 42; }
    fn main() { let a = [9; 256]; set(&a); *(3000 as *Uint) = a[0] + a[255]; }`);
  run();
  assert.equal(cpu.memory_read(3000),51);
});
test('imported alloc infers the element type from a slice, field or function pointer',()=>{
  const lib=`mod mem {
    mod allocator;
    export allocator::{alloc, free};
  }`;
  const allocator=`static next:Uint=0;
    asm fn fromRaw<T>(ptr:*T, count:Uint):&T {
      ret
    }
    fn alloc<T>(count:Uint):&T {
      let data=allocBytes(sizeOf<T>()*count);
      fromRaw<T>(data.ptr as *T, count)
    }
    fn allocBytes(bytes:Uint):&Byte {
      let start=next;
      next=start+bytes;
      heap()[start..next]
    }
    fn free<T>(buf:&T){next=next-sizeOf<T>()*buf.size;}`;
  const files=new Map([['/lib.mbr',lib],['/mem/allocator.mbr',allocator]]);
  const b=load(`use lib::mem::{alloc,free};
    struct Vector<T>{elements:&T}
    impl<T> Vector<T>{
      fn new(size:Uint)=Self{elements:alloc(size)};
    }
    fn main(){
      let make:(Uint)->&Byte=alloc;
      let words=Vector<Uint>::new(2).elements;
      words[1]=42;
      let bytes=make(4);
      let more:&Byte=alloc(2);
      more[0]=7;
      *(4000 as *Uint)=words[1]+(more[0] as Uint);
      *(4004 as *Uint)=more.ptr as Uint - (words.ptr as Uint);
      free(more);free(bytes);free(words);
      *(4008 as *Uint)=lib::mem::allocator::next;
    }`,files);
  run();
  assert.deepEqual([4000,4004,4008].map(x=>cpu.memory_read(x)),[49,12,0]);
  assert.doesNotMatch(b.assembly!,/^__(alloc|free|oom|bad_free):/m);
  assert.ok(b.analysis!.functions.has('lib::mem::allocator::alloc<Uint>'));
  assert.ok(b.analysis!.functions.has('lib::mem::allocator::alloc<Byte>'));
  assert.ok(b.analysis!.functions.has('lib::mem::allocator::allocBytes'));
  assert.match(compile('use lib::mem::alloc; fn main(){let x=alloc(1);}',files).error!.reason,/Cannot infer T/);
});
test('dynamic bounds stop on the compiler fault before program exit', () => {
  for(const stmt of ['let a = [0; 3]; let i = 3; a[i] = 1;','let a = [0; 3]; let i = 3; let s = a[i..1];']){
    const b=load('fn main() { '+stmt+' }');
    for(let i=0;i<1000;i++) if(cpu.step()!==1) break;
    assert.match(b.faults.get(cpu.pc()) ?? '',/bounds/);
  }
});
test('array lengths, invalid literals, missing returns and callback types are checked', () => {
  for(const stmt of ['let v: Bool = 1;', 'let v: Int = 2147483648;', "let c = 'é';", "let c = 'ab';",
    'let a: &2 Uint = [1,2,3];', 'let a = [1,2]; a[2] = 9;', 'let f: (Int) -> Int = main;', 'if 1 {}']){
    assert.ok(compile('fn main(){ '+stmt+' }').error,stmt);
  }
  assert.ok(compile('fn bad(): ! {} fn main() {}').error);
  assert.ok(compile('fn wait(): ! {loop {}} fn main(){ wait() }').program);
});

test('arrays crossing all argument registers are contiguous, passed by value, and can be returned indirectly', () => {
  load(`fn transform(a: &5 Uint): &5 Uint {
    a[1] = a[0] + a[2] + a[3] + a[4];
    a
  }
  fn main() {
    let f: (&5 Uint) -> &5 Uint = transform;
    let a = [10, 3, 20, 30, 40];
    let b = f(a);
    *(3000 as *Uint) = b[1];
    *(3004 as *Uint) = a[1];
  }`);
  run();
  assert.equal(cpu.memory_read(3000),100);
  assert.equal(cpu.memory_read(3004),3);
});

test('polling function shares a static buffer and heap with a diverging main', () => {
  const b=load(String.raw`static key: Char = 'A';
    static buf: &16 Char = ['\0'; 16];
    fn onKey(): () {
      let p = heap().ptr as *Char;
      p[0] = key; buf[1] = p[0];
    }
    fn main(): ! {
      loop {
        onKey();
        let p = heap()[4..8];
        p[0] = 1;
      }
    }`);
  const addr=b.program!.symbols.get('__VAR_BUF')!;
  for(let j=0;j<500;j++) assert.equal(cpu.step(),1);
  assert.equal(cpu.memory_byte(addr+1),65);
});

test('sizeOf accepts one type argument and no value arguments',()=>{
  for (const [expr, error] of [
    ['sizeOf(Uint)', /sizeOf<T>\(\)/],
    ['sizeOf()', /one type argument/],
    ['sizeOf<Uint, Byte>()', /one type argument/],
    ['sizeOf<>()', /Expected a type argument/],
    ['sizeOf<Uint>(1)', /no value arguments/],
    ['sizeOf<Uint>', /Expected \(/],
    ['sizeOf<x>()', /Unknown type argument x/],
  ] as const) {
    assert.match(compile('fn main(){let x = 1; '+expr+';}').error?.message ?? '',error,expr);
  }
  load(`mod data { struct Box<T> { value:T } }
    static width:Uint = sizeOf<data::Box<data::Box<Uint>>>();
    fn bytes<T>():Uint { sizeOf<T>() }
    fn main(){
      *(4000 as *Uint) = width + bytes<&3 Byte>() + sizeOf<(Uint) -> Bool>();
    }`);
  run();
  assert.equal(cpu.memory_read(4000),11);
});

test('little-endian byte packing, sizeOf, truncation and scaled pointers', () => {
  load(`fn main() {
    let buf = heap()[..4];
    *(buf.ptr + 0) = 0x11;
    *(buf.ptr + 1) = 0x22;
    *(buf.ptr + 2) = 0x33;
    *(buf.ptr + 3) = 0x44;
    let word = *(buf.ptr as *Uint);
    let p = 4000 as *Uint;
    *p = word;
    *(p+1) = sizeOf<&5 Byte>() + sizeOf<Char>() + sizeOf<Bool>() + sizeOf<Uint>() + sizeOf<*Byte>() + sizeOf<&Byte>();
    *(p+2) = ((word >> 8) as Byte) as Uint;
    let x: Byte = 255;
    *(p+3) = (x + 2) as Uint;
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[0x44332211,23,34,1]);
  assert.match(compile('fn main(){ let x: Byte = 256; }').error!.message,/out of range/);
});

test('a pointer cast does not realign an unaligned heap address', () => {
  load('fn main(){ let buf = heap()[..16]; let p = (buf.ptr + 1) as *Uint; *p = 42; }');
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
  const b = load(`static values: &2 &3 Byte = [[0,1,2],[3,4,5]];
    static flags: &3 Bool = [true,false,true];
    static n: Uint = sizeOf<&5 Char>();
    fn copy(a: &3 Byte, x: Byte, y: Byte, z: Byte): &3 Byte {
      a[2] = x+y+z;
      a
    }
    fn main() {
      let b = heap()[4..9];
      *(b.ptr as *Uint) = n;
      values[1] = copy(values[1], 1, 2, 6);
      let s = values[1][1..];
      *(4000 as *Uint) = s.size + (s[1] as Uint) + *(b.ptr as *Uint);
    }`);
  run();
  const addr = b.program!.symbols.get('__VAR_VALUES')!;
  assert.deepEqual(Array.from({length:6},(_,i)=>cpu.memory_byte(addr+i)),[0,1,2,3,4,9]);
  assert.equal(cpu.memory_read(b.program!.symbols.get('__VAR_FLAGS')!),0x10001);
  assert.equal(cpu.memory_read(4000),16);
});

test('inline asm expressions, ordered inputs, nested evaluations and statement blocks', () => {
  const build = load(`static order: Uint = 0;
fn tick(n: Uint): Uint { order = order * 10 + n; n }
fn rotateLeft(value: Uint, count: Uint): Uint {
  asm(a = value, b = count) -> a {
    rol a, b
  }
}
fn writeByte(ptr: *Byte, value: Byte) {
  asm(a = ptr, b = value) {
    mov byte [a], b
  }
}
fn main() {
  asm { disableint }
  *(4000 as *Uint) = rotateLeft(0x80000001,1);
  let r = asm(e = tick(1), a = tick(2), b = asm(a = tick(3)) -> a { add a, 2 }) -> e {
    add e, a
    add e, b
  };
  *(4004 as *Uint) = r;
  *(4008 as *Uint) = order;
  writeByte(4013 as *Byte, 0xff);
}`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[3,8,123,0xff00]);
  assert.equal(cpu.register_e(),0);
  const pc = build.assembly!.split('\n').findIndex(row=>row.trim()==='rol a, b');
  assert.equal(build.locations[build.addresses[pc]!.start].line,5);
  assert.ok(build.tokens.some(t=>t.kind==='assembly' && t.text.includes('rol a, b')));
});

test('raw asm functions use the actual ABI without frame setup, including fourth argument and indirect calls', () => {
  const b = load(`asm fn rotateLeft(value: Uint, count: Uint): Uint {
  rol a, b
  ret
}
asm fn fourth(a:Uint,b:Uint,c:Uint,d:Uint): Uint {
  mov a, [sp + 4]
  ret
}
fn main() {
  let f = rotateLeft;
  *(4000 as *Uint) = f(7,3);
  *(4004 as *Uint) = fourth(0,0,0,99);
}`);
  assert.match(b.assembly!,/fn_rotateLeft:\n  rol a, b\n  ret/);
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
    *(4000 as *Uint) = x + y + n;
    *(4004 as *Uint) = asm -> a { mov a, '}' };
    *(4008 as *Uint) = asm -> a { mov a, ';' };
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
    ['@conf:noStack',/instruction/],['@io:lamp lamp, 123',/instruction/],['@asm:data 42',/instruction/],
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

test('slice cast diagnostics and copying from an ASCII slice into heap storage',()=>{
  assert.match(compile('fn main(){let s="abc" as &Uint;}').error!.message,/&Char.*&Uint.*individually/);
  assert.match(compile('fn main(){let s=heap().ptr as &Byte;}').error!.message,/no slice length/);
  load(`fn main() {
    let src = "abc";
    let dest = heap().ptr;
    memcp(src, dest, src.size);
    *(4000 as *Uint) = (*dest as Uint) | ((*(dest+1) as Uint) << 8) | ((*(dest+2) as Uint) << 16);
  }
  fn memcp(src: &Char, dest: *Byte, size: Uint) {
    let idx = 0;
    while idx < size {
      *(dest + idx) = src[idx] as Byte;
      idx = idx + 1;
    }
  }`);
  run();
  assert.equal(cpu.memory_read(4000),0x636261);
});

test('raw functions see zero-extended narrow arguments and work as an entry point', () => {
  load(`asm fn extend(n: Byte): Uint { ret }
  fn main() {
    let junk = 0xffffffff;
    *(4000 as *Uint) = extend(17);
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

test('heap slicing preserves the requested length and accepts converted elements', () => {
  load(`fn memcp(src: &Char, dest: &Byte, size: Uint) {
    let idx = 0;
    while idx < size {
      dest[idx] = src[idx] as Byte;
      idx = idx + 1;
    }
  }
  fn main() {
    let src = "abc";
    let dest = heap()[..sizeOf<Char>() * 3];
    memcp(src, dest, src.size);
    *(4000 as *Uint) = dest.size;
    *(4004 as *Uint) = (dest[2] as Uint) + (*dest.ptr as Uint);
    *(4008 as *Uint) = (dest.ptr as Uint) % 4;
  }`);
  run();
  assert.deepEqual([4000,4004,4008].map(a=>cpu.memory_read(a)),[3,196,0]);
});

test('panic halts at the originating line and skips subsequent side effects', () => {
  for (const [statement,reason] of [
    ['panic();', /panic/i],
    ['panic("oops");', /oops/],
  ] as const) {
    const b=load('fn main(){\n  '+statement+'\n  *(4000 as *Uint) = 100;\n}');
    let status=1;
    for(let i=0;i<2000 && status===1;i++) status=cpu.step();
    assert.equal(status,12,statement);
    assert.match(b.faults.get(cpu.pc()) ?? '',reason);
    assert.match(stopReason(b,cpu)!,/at line 2$/);
    assert.equal(cpu.memory_read(4000),0);
    assert.equal(cpu.step(),12);
  }
});

test('indirect allocator failures point at the library panic', () => {
  const b=load(`@!memory(128 KiB)
@!stack(4 KiB)
fn main() {
  let make: (Uint) -> &Byte = lib::alloc;
  let first = make(70000);
  first[69999] = 77;
  *(126000 as *Uint) = first[69999] as Uint;
  let second = make(70000);
  *(126000 as *Uint) = 0;
}`,new Map([['/lib.mbr',`static offset:Uint=0;
fn alloc(n:Uint):&Byte {
  if n > heap().size - offset { panic("Out of memory"); }
  let start=offset;
  offset=offset+n;
  heap()[start..offset]
}`]]));
  let status=1;
  for(let i=0;i<2000 && status===1;i++) status=cpu.step();
  assert.equal(status,12);
  assert.equal(cpu.memory_read(126000),77);
  assert.match(stopReason(b,cpu)!,/Out of memory at \/lib\.mbr line 3/);
});

test('bounds panic before accessing storage beyond the slice when storing a converted byte', () => {
  const b=load(`fn main() {
    let s = heap()[..3];
    s[3] = 'x' as Byte;
  }`);
  let status=1;
  for(let i=0;i<500 && status===1;i++) status=cpu.step();
  assert.equal(status,12);
  assert.match(stopReason(b,cpu)!,/bounds at line 3/);
});

test('runtime panic messages read the current slice and keep the call location',()=>{
  for (const [expr, expected] of [
    ['panic(msg[1..4])', 'Panic: bXd'],
    ['assert(false, msg)', 'Panic: abXd'],
    ['panic(msg[0..0])', 'Panic'],
  ]) {
    const b=load('fn main(){ let msg = "abcd"; msg[2] = \'X\';\n'+expr+' }');
    for(let i=0;i<500;i++) if(cpu.step()!==1) break;
    assert.equal(stopReason(b,cpu),expected+' at line 2');
  }
  assert.match(compile('@notReal fn main() {}').error!.message,/Unknown annotation @notReal/);
});

test('panic diverges, validates messages and allows a user implementation',()=>{
  const b=load(`fn fail(): ! { panic("stopped"); }
    fn main(){ fail(); }`);
  assert.equal(b.analysis!.helpers.size,0);
  for(let i=0;i<100;i++) if(cpu.step()!==1) break;
  assert.equal(stopReason(b,cpu),'Panic: stopped at line 1');
  for(const args of ['123','"one","two"','true'])
    assert.match(compile('fn main(){ panic('+args+'); }').error!.message,/&Char/);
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
  const build=load(`fn view(p: *&3 Char): &Char { p }
    fn set(s: &Char) { s[2] = 'Z'; }
    fn main() {
      let arr: &3 Char = "abc";
      let ptr = &arr;
      let whole: &Char = &arr;
      let inferred = arr[..];
      let tail: &Char = arr[1..];
      let base = arr as *Char;
      let sub = tail as *Char;
      let slot = &arr[1];
      let indirect = &whole;
      set(&arr);
      sub[0] = 'B';
      *(4000 as *Uint) = (ptr as Uint) - (base as Uint);
      *(4004 as *Uint) = ((sub == slot) && (base == arr.ptr) && (sub == tail.ptr)) as Uint;
      *(4008 as *Uint) = whole.size * 100 + inferred.size * 10 + tail.size;
      *(4012 as *Uint) = ((*ptr)[1] as Uint) + (view(ptr)[2] as Uint);
      *(4016 as *Uint) = (*indirect).size;
      *(4020 as *Uint) = sizeOf<&Char>() + sizeOf<*&3 Char>() + sizeOf<&3 Char>();
    }`);
  const vars=Object.fromEntries(build.analysis!.main.variables.map(v=>[v.node.text,v.type.name]));
  assert.deepEqual(vars,{arr:'&3 Char',ptr:'*&3 Char',whole:'&Char',inferred:'&Char',tail:'&Char',base:'*Char',sub:'*Char',slot:'*Char',indirect:'*&Char'});
  run();
  assert.deepEqual([4000,4004,4008,4012,4016,4020].map(a=>cpu.memory_read(a)),[0,1,332,156,3,15]);
});

test('raw indexing scales by the pointee size and skips slice bounds checks',()=>{
  load(`fn main() {
    let a = [10,20,30,40];
    let s = a[1..2];
    let p = s as *Uint;
    p[1] = p[0] + 5;
    let dst = 4000 as *Uint;
    dst[0] = s.size;
    dst[1] = a.size;
    dst[2] = a[2];
    dst[3] = (&p[1] as Uint) - (a.ptr as Uint);
    let rows: &2 &3 Byte = [[1,2,3],[4,5,6]];
    let row = rows as *&3 Byte;
    row[1][1] = 42;
    dst[4] = rows[1][1] as Uint;
  }`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(a=>cpu.memory_read(a)),[1,4,25,8,42]);
  assert.match(compile('fn main(){ let p = 4000 as *Uint; let s = p[..]; }').error!.message,/raw pointer/);
});

test('field names parse generically and diagnostic spans point at the missing member',()=>{
  const source='fn main(){ let src = "abc"; let n = src.missing; }';
  const b=compile(source);
  assert.ok(b.ast);
  assert.equal(b.error!.at.start,source.indexOf('missing'));
  assert.equal(b.error!.at.end,b.error!.at.start+7);
  assert.match(b.error!.message,/Value `src` of type `&Char` has no field named `missing`.*size.*ptr/);
  assert.match(compile('fn main(){ let n=1; let x=n.ptr; }').error!.message,/type `Uint` has no field/);
  assert.match(compile('fn main(){ let p = 10 as *Char; let n=p.size; }').error!.message,/type `\*Char` has no field/);
  assert.match(compile('fn main(){ let a = [1,2]; let s: &Byte = &a; }').error!.message,/Expected &Byte/);
});

test('existing field and range upgrades preserve array pointers, literals, comments and assembly',()=>{
  const legacy = `fn count(s: &Char): Uint { s.len }
fn main() {
  let a: &3 Char = "abc";
  let ptr: *&3 Char = &a;
  let v: &Char = &a[1..];
  let text = "*[Char].len";
  let n = 3 * [1,2][0]; // *[Char].len
  asm {
    nop ; *[Char].len
  }
  *(4000 as *Uint) = count(v) + (*ptr).len;
}`;
  const migrated=upgradeDeclarations(legacy);
  assert.equal(migrated,legacy.replace('s.len','s.size')
    .replace('v: &Char = &a','v: &Char = a').replace('(*ptr).len','(*ptr).size'));
  assert.equal(upgradeDeclarations(migrated),migrated);
  assert.match(compile(legacy).error!.message,/no field named `len`/);
  load(migrated);
  run();
  assert.equal(cpu.memory_read(4000),5);
});

test('slice coercions work in reassignment, function returns, nested types and array element addresses',()=>{
  load(`static word: *Char = "Z" as *Char;
    fn borrow(p: *&2 Uint): &Uint { p }
    fn main(){
      let a = [[12,13],[20,21]];
      let s: &Uint = &a[0];
      let f: (*&2 Uint) -> &Uint = borrow;
      let views: &2 &Uint = [s,f(&a[1])];
      s = &a[1];
      s[0] = 42;
      let out = 4000 as *Uint;
      out[0] = views[0][0];
      out[1] = views[1][0];
      out[2] = views[1].size;
      out[3] = *word as Uint;
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[12,42,2,90]);
});

test('as checks each direct conversion against the directional cast matrix',()=>{
  const allowed: Record<string,string[]> = {
    Bool: ['Uint','Int','Byte','Word'],
    Byte: ['Uint','Int','Char','Bool','Word'],
    Char: ['Byte','Uint','Int'],
    Int: ['Uint','Word','Byte','Char','Bool'],
    Uint: ['Int','Word','Byte','Char','Bool','*Uint','*Char'],
    Word: ['Uint','Int','Byte','Bool'],
    '*Uint': ['Uint','*Uint','*Char'],
    '*Char': ['Uint','*Uint','*Char'],
    '&2 Char': ['*Char'],
    '&Char': ['*Char'],
    '(Uint) -> Uint': [],
  };
  for (const [from,targets] of Object.entries(allowed)) {
    for (const to of [...Object.keys(allowed),'&Byte','()','!']) {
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
  load(`static text: *Byte = "A" as *Char as *Byte;
    static address: Uint = true as Uint as *Uint as Uint;
    static words: &Uint = 4000 as *&5 Uint;
    fn main() {
      let p = true as Uint as *Uint;
      let src = "BC";
      let bytes = src as *Char as *Byte;
      words[0] = p as Uint;
      words[1] = address;
      words[2] = *text as Uint;
      words[3] = bytes[1] as Uint;
      words[4] = words.size;
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(i=>cpu.memory_read(i)),[1,1,65,67,5]);
});

test('invalid casts fail before codegen in local and static initializers',()=>{
  for(const source of [
    'fn main(){ let x = true as *Uint; }',
    'static p: *Uint = true as *Uint; fn main() {}',
    'static p: *Byte = "abc" as *Byte; fn main() {}',
    'fn main(){ let x = "abc" as &Byte; }',
    'fn main(){ let x = [1,2] as *Byte; }',
    'fn main(){ let x = () as Uint; }',
    'fn main(){ let x = panic() as Uint; }'
  ]) {
    const b=compile(source);
    assert.match(b.error!.message,/Cannot cast/);
    assert.equal(b.assembly,undefined);
  }
});

test('nested includes compile in order, with original offsets and one global namespace',()=>{
  const main = '// @!include(/missing)\n  @!include(/lib/math) // hi\nfn main(){ *(4000 as *Uint) = double(21); }';
  const lib = '@!include(/lib/add.em)\nfn double(x: Uint): Uint { add(x,x) }';
  const add = 'fn add(a: Uint,b: Uint): Uint {\n  a+b\n}\n';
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


test('unused generic bodies report library errors without specializing dependent methods', () => {
  const files = new Map([['/lib.mbr', 'mod mem'], ['/mem.mbr',
    'fn later<T>(x:T) = x.operation()\nfn broken<T>():Uint = missing']]);
  const b = compile('', files);
  assert.equal(b.diagnostics.length, 1);
  assert.match(b.error!.message, /mem.mbr.*Line 2.*broken.*Unknown variable mem::missing/);
  files.set('/mem.mbr', 'fn later<T>(x:T) = x.operation()');
  const valid = compile('', files);
  assert.equal(valid.error, undefined);
  assert.equal(valid.analysis!.functions.size, 0);
});

const maxSource = 'fn max<T>(a: T, b: T): T { if a > b { a } else { b } }';
test('only referenced generic instances are emitted, reuse code and compare with concrete signedness',()=>{
  const lib = maxSource+'\nfn unused<T>(a: T) = a + a;';
  const b = load(`@!include(/math)
    fn main(){
      *(4000 as *Int) = max<Int>(-1, 7);
      *(4004 as *Uint) = max<Uint>(0xffffffff, 7);
      *(4008 as *Int) = max<Int>(-3, -1);
    }`,new Map([['/math',lib]]));
  run();
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)|0),[7,-1,-1]);
  const a = b.analysis!, signed = a.functions.get('max<Int>')!, unsigned = a.functions.get('max<Uint>')!;
  assert.equal(a.functions.size,3);
  assert.equal(a.templates.size,2);
  assert.equal(signed.sites.length,2);
  assert.notEqual(signed.entry,unsigned.entry);
  assert.equal(signed.type.name,'(Int, Int) -> Int');
  assert.equal(unsigned.type.name,'(Uint, Uint) -> Uint');
  assert.equal(signed.template!.declared!.name,'T');
  assert.notEqual(signed.node.children[0],unsigned.node.children[0]);
  assert.equal(sourceSpan(b,b.locations[signed.entry]).file,'/math');
  assert.equal(b.assembly!.split('call '+signed.label).length,3);
});
test('generic recursion and forwarding resolve to a finite set of concrete functions',()=>{
  const b = load(`fn main() { *(4000 as *Uint) = sum<Uint>(5); }
    fn sum<T>(n: T): T { if n == 0 { 0 } else { n + again<T>(n-1) } }
    fn again<U>(x: U): U { sum<U>(x) }`);
  run();
  assert.equal(cpu.memory_read(4000),15);
  assert.equal(b.analysis!.functions.size,3);
  assert.equal(b.analysis!.functions.get('sum<Uint>')!.sites.length,2);
});
test('concrete types propagate through arrays, slices, pointers, casts, signatures and sizeOf',()=>{
  load(`static get: (&Char) -> Char = first<Char>;
    fn first<T>(a: &T): T { a[0] }
    fn apply<A,B>(value: A, f: (A) -> B): B { f(value) }
    fn id<T>(x: T): T { x }
    fn pair<T>(p: *T): &2 T { let a: &2 T = [*p; 2]; a }
    fn bytes<T>(): Uint { sizeOf<&3 T>() }
    fn narrow<T>(n: Uint): T { n as T }
    fn main() {
      let x = narrow<Byte>(257);
      let a = id<&2 Byte>(pair<Byte>(&x));
      *(4000 as *Uint) = a[1] as Uint;
      *(4004 as *Uint) = bytes<Char>() + bytes<Int>();
      *(4008 as *Uint) = apply<&Char,Char>("hi",get) as Uint;
      let f = id<(Uint) -> Uint>(id<Uint>);
      *(4012 as *Uint) = f(42);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[1,15,104,42]);
});
test('generic diagnostics preserve file locations and reject unbounded expansion',()=>{
  const invalid = compile('@!include(/lib)\nfn main() { max<Bool>(true,false); }',new Map([['/lib',maxSource]]));
  assert.match(invalid.error!.message,/\/lib · Line 1.*max<Bool>.*Cannot compare Bool/);
  for (const [src,pattern] of [
    ['fn main<T>(){}',/generic entry point/],
    ['fn f<T,T>(){} fn main(){}',/Duplicate type parameter/],
    ['fn f<T>(){} fn main(){ f(); }',/Specify type arguments/],
    ['fn f<T>(){} fn main(){ f<missing>(); }',/Unknown type argument missing/],
    ['fn f<T>(){} fn main(){ f<>(); }',/Expected a type argument/],
    ['fn f<T>(){} fn main(){ f<Uint,Byte>(); }',/expects 1 type argument/],
    ['fn f<T>(){} fn main(){ f<!>(); }',/must be value types/],
    ['fn f(){} fn main(){ f<Uint>(); }',/not a generic function/],
    ['fn f<T>(x:T){} fn main(){ f<Uint>(true); }',/Expected Uint, got Bool/],
    ['fn f<T>(){ f<*T>(); } fn main(){ f<Uint>(); }',/specialization limit/],
    ['fn f<T>(){ f<(T,T) -> T>(); } fn main(){ f<Uint>(); }',/grows too large/],
    ['fn f<T>(){ sizeOf<&300000 T>(); } fn main(){ f<Uint>(); }',/does not fit/],
    ['fn f<T>(){} fn main(){ let x: T = 0; }',/Expected a type/]
  ] as const) assert.match(compile(src).error!.message,pattern,src);
});
test('angle lookahead leaves comparisons, dereferences and shifts intact',()=>{
  load(`fn main(){ let a = 1; let b = 3; let p = &b;
    if a < b && a < *p && a < (b >> 1) + 1 { *(4000 as *Uint) = 7; }
  }`);
  run();
  assert.equal(cpu.memory_read(4000),7);
});

test('unit uses no slots in generic values, arrays, calls or function pointers and keeps effects', () => {
  const b = load(`struct Pair<T> { first: Uint, tag: T, last: Uint }
static empty: () = ()
static pair: Pair<()> = Pair<()> { first: 20, tag: (), last: 22 }
static flags: &3 () = [(); 3]
fn id<T>(x: T): T = x
fn mark() { *(4000 as *Uint) = *(4000 as *Uint) + 1 }
fn sum(a: Uint, x: (), b: Uint, c: Uint, y: (), d: Uint): Uint = a+b+c+d
fn main() {
  let u = id(empty)
  let fnPtr: (()) -> () = id<()>
  let v = fnPtr(())
  let mixed = (pair.first, u, pair.last)
  let units = [mark(); 90000]
  let view: &() = &flags
  *(4004 as *Uint) = sum(mixed.0, mark(), mixed.2, 3, mark(), 4)
  *(4008 as *Uint) = sizeOf<Pair<()>>() + sizeOf<(Uint, (), Uint)>()
  *(4012 as *Uint) = sizeOf<&3 ()>() + view.size
  *(4016 as *Uint) = units.size
  view[1]
}`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(a=>cpu.memory_read(a)), [3,49,16,3,90000]);
  assert.equal(b.analysis!.functions.get('sum')!.slots, 4);
  assert.equal(b.analysis!.functions.get('id<()>')!.slots, 0);
  assert.equal(b.analysis!.main.variables.find(v=>v.node.text==='u')!.type.size, 0);
  assert.match(compile('fn main(){ let f: () -> () = { -> () }; f(()); }').error!.message, /expects 0/i);
});

test('named and zero-sized values have concrete layouts and pass by value',()=>{
  const b = load(`struct Flag
    struct Pair { first: Uint, last: Byte }
    struct Data { flag: Flag, pair: Pair, words: &2 Uint, next: *Data }
    fn id<T>(x:T): T { x }
    fn change(d: Data): Data { d.pair.first = d.pair.first + 1; d.words[1] = 22; d }
    fn main(){
      let flag = id<Flag>(Flag);
      let pair = Pair {first:8, last:2};
      let d = Data { next: 0 as *Data, pair, words: [10, 11], flag };
      let a = change(id<Data>(d));
      let p = &a.pair.last;
      *p = 44;
      *(4000 as *Uint) = sizeOf<Flag>();
      *(4004 as *Uint) = sizeOf<Data>();
      *(4008 as *Uint) = d.pair.first + d.words[1];
      *(4012 as *Uint) = a.pair.first + a.words[1] + (a.pair.last as Uint);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[0,20,19,75]);
  assert.equal(b.analysis!.main.variables[0].type.size,0);
});
test('nested tuple and array bindings copy once, respect packed offsets, and shadow together', () => {
  const b = load(`static calls: Uint = 0
fn take(x: Uint): (Uint, &3 Byte) {
  calls = calls + 1
  (x + 1, [2, 7, 9])
}
inline fn flip<T>(pair: (T,T)): (T,T) {
  let (a, b) = pair
  (b, a)
}
fn main() {
  let x = 40
  let (x, [a, _, b]) = take(x)
  let (a, b) = flip((a,b))
  let bytes: &3 Byte = [1,2,3]
  let [first, mid, last] = bytes
  mid = 17
  bytes[0] = 8
  let (single,) = (42,)
  let ((unit, y), _) = (((), 12), false)
  *(4000 as *Uint) = calls
  *(4004 as *Uint) = x + first as Uint
  *(4008 as *Uint) = (a as Uint) * 10 + b as Uint
  *(4012 as *Uint) = mid as Uint + (bytes[1] as Uint) + (last as Uint)
  *(4016 as *Uint) = single + y
  unit
}`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(a=>cpu.memory_read(a)), [1,42,92,22,54]);
  const vars = b.analysis!.main.variables;
  const xs = vars.filter(v => v.node.text === 'x');
  assert.equal(xs[0].until, xs[1].from);
  assert.equal(vars.find(v=>v.node.text==='mid')!.offset, vars.find(v=>v.node.text==='first')!.offset + 1);
  assert.ok(!vars.some(v => v.node.text === '_'));
});

test('destructuring accepts annotations and checks exact shape, arity and distinct names', () => {
  load(`fn main(){
    let [a,b,c]: &3 Char = "abc"
    let ((), (x,)) = ((), (b,))
    *(4000 as *Uint) = x as Uint
  }`);
  run();
  assert.equal(cpu.memory_read(4000),98);
  for (const [stmt, reason] of [
    ['let (a,b) = (1,2,3)', /needs 3 positions, got 2/],
    ['let [a,b] = [1]', /needs 1 position, got 2/],
    ['let (a,b) = [1,2]', /Expected a tuple/],
    ['let [a,b] = (1,2)', /fixed-size array/],
    ['let [a,b] = "ab"', /fixed-size array/],
    ['let (a,[a,b]) = (1,[2,3])', /Duplicate binding a/],
    ['let (a) = (1,)', /one-element tuple/],
    ['let [a,b] = [a,1]', /Unknown variable a/],
  ] as const) assert.match(compile('fn main(){'+stmt+'}').error?.message ?? '',reason,stmt);
});

test('tuple expressions, typed singletons, generics and arrays of records',()=>{
  load(`fn swap<A,B>(p:(A,B)): (B,A) { (p.1,p.0) }
    fn main() {
      let one: (Int,) = (-3,);
      let a = (one.0, 8,);
      let b = [swap<Int,Uint>(a); 2];
      b[1].0 = 12;
      *(4000 as *Uint) = b[0].0 + b[1].0;
      *(4004 as *Int) = b[1].1;
      *(4008 as *Uint) = (1,2,3,4,5,6,7,8).7;
      *(4012 as *Uint) = (42);
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)|0),[20,-3,8,42]);
});
const choiceDecl = 'enum Choice { none, a(Uint), b { b: Uint }, both { a: Uint, b: Uint }, }';
test('scalar switches handle keyboard bytes, escaped chars and wide constants in the IDE', () => {
  load(String.raw`
    inline fn decode(code: Byte): Char {
      switch code { 0x04 -> 'a', 40 -> '\n', 44 -> ' ', _ -> '?' }
    }
    fn classify(c: Char): Uint {
      switch c { 'a' -> 1, '\n' -> 2, ' ' -> 3, _ -> 0 }
    }
    fn main() {
      *(4000 as *Uint) = classify(decode(4))
      *(4004 as *Uint) = classify(decode(40))
      *(4008 as *Uint) = classify(decode(44))
      *(4012 as *Uint) = classify(decode(0))
      let someUint = 0xFFFFFFFF
      *(4016 as *Uint) = switch someUint { 0x100000 -> 0, 4294967295 -> 4, _ -> 5 }
      let signed: Int = -42
      *(4020 as *Uint) = switch signed { 0 -> { 5 } -42 -> { 6 } _ -> { 0 } }
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016,4020].map(n=>cpu.memory_read(n)),[1,2,3,0,4,6]);
});

test('scalar switch diagnostics reject invalid cases and require a final fallback', () => {
  for (const [init, arms, reason] of [
    ['Uint = 4', '4 -> 1, 0x04 -> 2, _ -> 3', /Duplicate switch case 0x04/],
    ['Int = 1', '-0 -> 1, 0 -> 2, _ -> 3', /Duplicate switch case/],
    ["Char = 'c'", "'c' -> 1, 'c' -> 2, _ -> 3", /Duplicate switch case/],
    ['Uint = 4', '4 -> 1', /final _/],
    ['Byte = 0', '_ -> 1, 2 -> 3', /Unreachable switch arm/],
    ['Uint = 4', '-1 -> 1, _ -> 2', /Negative switch case/],
    ['Byte = 0', '256 -> 1, _ -> 2', /out of range for Byte/],
    ['Int = 0', '-2147483649 -> 1, _ -> 2', /out of range for Int/],
    ['Uint = 0', '4294967296 -> 1, _ -> 2', /out of range for Uint/],
    ['Uint = 4', "'a' -> 1, _ -> 2", /integer literal/],
    ["Char = 'a'", '97 -> 1, _ -> 2', /character literal/],
    ['Uint = 4', '1..5 -> 1, _ -> 2', /Ranges are not supported/],
    ['Uint = 4', "4 -> 1, _ -> 'a'", /Expected Uint, got Char/],
  ] as const) {
    const b = compile(`fn main() { let value: ${init}; let result = switch value { ${arms} }; }`);
    assert.match(b.error?.message ?? '', reason, arms + ' gave ' + b.error?.message);
  }
});
test('switch narrows a snapshot, handles every enum payload and returns expressions',()=>{
  const b = load(`
    @!include(/choice)
    static zero: Choice = Choice::none;
    fn value(choice: Choice): Uint {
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
    fn maybe(c: Choice): Uint { switch c { Choice::a -> c.0, _ -> 99 } }
    fn main() {
      let c = Choice::both { b: 2, a: 3 };
      *(4000 as *Uint) = value(zero) + value(Choice::a(5)) + value(Choice::b { b: 6 }) + value(c);
      *(4004 as *Uint) = maybe(c);
      *(4008 as *Uint) = sizeOf<Choice>();
    }`,new Map([['/choice',choiceDecl]]));
  run();
  assert.equal(b.analysis!.records.size,1);
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)),[16,99,12]);
});
test('enum pointers snapshot the full payload and restore the pointer after the arm', () => {
  load(`enum Event<T> { idle, data { first: T, second: T } }
    fn consume(p: *Event<Uint>): Uint {
      let original = p
      let result = switch p {
        Event::data -> {
          *original = Event<Uint>::idle
          p.first = p.first + 1
          p.first + p.second
        },
        _ -> 0,
      }
      let after = *p
      result + switch after { Event::idle -> 100, _ -> 0 }
    }
    fn main() {
      let e = Event<Uint>::data { first: 20, second: 21 }
      *(4000 as *Uint) = consume(&e)
      *(4004 as *Uint) = consume(&e)
    }`);
  run();
  assert.deepEqual([cpu.memory_read(4000), cpu.memory_read(4004)], [142, 100]);
});

test('pointer switches still check coverage, payload fields and pointer depth', () => {
  for (const [ty,arms,error] of [
    ['*Choice', 'Choice::a -> p.0', /Missing switch arms/],
    ['*Choice', 'Choice::a -> p.b, _ -> 0', /no field/],
    ['**Choice', '_ -> 0', /got \*\*Choice/],
    ['*Uint', '_ -> 0', /got \*Uint/],
    ['*()', '_ -> 0', /got \*\(\)/],
  ] as const) {
    const b = compile(choiceDecl + ' fn f(p:' + ty + '):Uint = switch p {' + arms + '}; fn main(){}');
    assert.match(b.error?.message ?? '', error, ty);
  }
});

test('static aggregate constants pack byte arrays inside word-aligned fields and support forward types',()=>{
  load(`struct Outer { inner: Inner, letter: Char }
    static outer: Outer = Outer { letter:'Z', inner:Inner { text:"abc", n:45 } };
    struct Inner { text: &3 Char, n: Uint }
    fn main(){
      *(4000 as *Uint) = outer.inner.text[1] as Uint;
      *(4004 as *Uint) = outer.inner.n + (outer.letter as Uint);
    }`);
  run();
  assert.deepEqual([4000,4004].map(n=>cpu.memory_read(n)),[98,135]);
});
test('a let initializer sees the old local and shadowing retains distinct storage and lifetimes',()=>{
  const b = load(`fn main() {
    let a = 12;
    let p = &a;
    let a = a + 1;
    { let a = "banana"; *(4000 as *Uint) = a.size; }
    *(4004 as *Uint) = a;
    let a = "banana";
    *(4008 as *Uint) = *p + a.size;
  }`);
  run();
  assert.deepEqual([4000,4004,4008].map(n=>cpu.memory_read(n)),[6,13,18]);
  const vars = b.analysis!.main.variables.filter(v=>v.node.text==='a');
  assert.equal(vars[0].until,vars[1].from);
  assert.equal(vars[1].until,vars[3].from);
  assert.match(compile('fn f(x:Uint,x:Uint){} fn main(){}').error!.message,/Duplicate parameter/);
});
test('invalid layouts, fields and switch arms fail before assembly',()=>{
  for (const [source,pattern] of [
    ['struct Bad { x: Bad } fn main(){}',/Recursive value/],
    ['struct Bad { x:Uint,x:Byte } fn main(){}',/Duplicate field/],
    ['enum Bad { a, a } fn main(){}',/Duplicate variant/],
    ['struct A { x:Uint } fn main(){ let a = A {}; }',/Missing fields/],
    ['struct A { x:Uint } fn main(){ A {x: false}; }',/Expected Uint/],
    ['struct A(Uint) fn main(){}',/named fields/],
    ['fn main(){ (1,).1; }',/no field/],
    ['fn main(){ (1,2,3,4,5,6,7,8,9); }',/at most 8/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); c.0; }',/narrow/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> c.0 }; }',/Missing switch arms/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { 0 -> 1, _ -> 2 }; }',/expects a variant/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> c.b, _ -> 0 }; }',/no field/],
    [choiceDecl+' fn main(){ let c = Choice::a(0); switch c { Choice::a -> true, _ -> 0 }; }',/Expected Bool/],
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
      let inner = wrap<Uint>(17);
      let outer:Box<Box<Uint>>=wrap<Box<Uint>>(inner);
      let item:Maybe<Box<Uint>> = Maybe<Box<Uint>>::some(outer.item);
      *(4000 as *Uint) = get<Box<Uint>>(item,inner).item;
      *(4004 as *Uint) = sizeOf<Box<&3 Uint>>();
      *(4008 as *Uint) = get<Uint>(Maybe<Uint>::pair { a:4, b:9 },0);
      *(4012 as *Uint) = sizeOf<Marker<Int>>();
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(n=>cpu.memory_read(n)),[17,12,9,0]);
  assert.ok(b.analysis!.functions.has('wrap<Box<Uint>>'));
  for (const [source,pattern] of [
    ['struct X<T>{ a:T } fn main(){ let x:X = X {a:0}; }',/expects 1/],
    ['struct X<T>{ a:T } fn main(){ X<Uint>{a:true}; }',/Expected Uint/],
    ['struct X<T>{ a:X<T> } fn main(){ sizeOf<X<Uint>>(); }',/Recursive/],
    ['struct X<T>{ a:X<*T> } fn main(){ sizeOf<X<Uint>>(); }',/Recursive/],
  ] as const) assert.match(compile(source).error!.message,pattern);
});

test('byte slices and both generic method forms operate on the original receiver',()=>{
  const b=load(`struct Vec<T> {
  elements: &T,
  size: Uint,
}

impl<T> Vec<T> {
  fn new(elements: &T): Self {
    Self { elements, size: elements.size }
  }
  fn first(self): T { self.elements[0] }
  fn free(self) {
    self.elements = self.elements[..0];
    self.size = 0;
  }
}

fn Vec<T>::last(self): T { self.elements[self.size - 1] }

fn main() {
  let v = Vec<Byte>::new(heap()[..2]);
  v.elements[0] = 12;
  v.elements[1] = 30;
  *(4000 as *Uint) = (v.first() + v.last()) as Uint;
  v.free();
}
`);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.ok(b.analysis!.functions.has('Vec<Byte>::free'));
  assert.ok(b.analysis!.functions.has('Vec<Byte>::last'));
});

test('defer is an ordinary identifier and the former statement is rejected',()=>{
  assert.ok(compile('fn f(){} fn main(){defer f();}').error);
  load('fn defer(x:Uint):Uint{x+1} fn main(){*(4000 as *Uint)=defer(41);}');
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('explicit cleanup can release the old slice before replacing it',()=>{
  load(`static taken:Bool=false;
    fn alloc(n:Uint):&Byte {
      if n==1 {
        if taken { panic("Original slot still in use"); }
        taken=true;
        return heap()[..1];
      }
      heap()[1..1+n]
    }
    fn free(s:&Byte){if s.ptr==heap().ptr {taken=false;}}
    struct Buffer { data: &Byte }
    fn Buffer::grow(self, more: &Byte) {
      let next = alloc(self.data.size + more.size);
      let i = 0;
      while i < self.data.size { next[i] = self.data[i]; i = i + 1; }
      let j = 0;
      while j < more.size { next[i+j] = more[j]; j = j + 1; }
      free(self.data);
      self.data = next;
    }
    fn main(){
      let b = Buffer { data: alloc(1) };
      b.data[0] = 21;
      let original = b.data.ptr;
      b.grow(b.data);
      let reuse = alloc(1);
      if reuse.ptr != original { panic("Old buffer still allocated"); }
      reuse[0] = 0;
      *(4000 as *Uint) = (b.data[0] + b.data[1]) as Uint;
      free(reuse);
      free(b.data);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('alloc, free and null are ordinary names with no intrinsic fallback',()=>{
  for(const expr of ['alloc(1)','alloc<Uint>(1)','free(heap())','alloc','free','null']) {
    assert.match(compile('fn main(){let x='+expr+';}').error!.message,/Unknown (function|variable)/,expr);
  }
  load('fn alloc():Uint{40} fn free(n:Uint):Uint{n+1} fn null():Uint{1} fn main(){*(4000 as *Uint)=free(alloc())+null();}');
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.match(compile('fn free(p:*Byte){} fn main(){free(heap());}').error!.message,/Expected \*Byte, got &Byte/);
  assert.match(compile('fn alloc():Uint{1} fn main(){alloc<Uint>();}').error!.message,/not a generic/);
});

test('plain and generic declarations conflict in either order within the same module',()=>{
  const plain='fn alloc(n:Uint):Uint{n+1} ';
  const generic='fn alloc<T>(n:T):T{n} ';
  for (const pair of [plain+generic,generic+plain,plain+plain,generic+generic]) {
    assert.match(compile(pair+'fn main(){}').error!.reason,/Duplicate global alloc/);
    assert.match(compile('mod mem {'+pair+'} fn main(){}').error!.reason,/Duplicate global mem::alloc/);
  }
  for (const extra of ['static alloc:Uint=1;','fn Alloc(){}']) {
    assert.match(compile(generic+extra+'fn main(){}').error!.reason,/Duplicate/);
  }
  load('mod a {'+plain+'} mod b {'+generic+'} fn main(){ *(4000 as *Uint)=a::alloc(20)+b::alloc(21); }');
  run();
  assert.equal(cpu.memory_read(4000),42);
  load('fn alloc<T>(v:T):T{v} fn main(){*(4000 as *Uint)=alloc(42);}');
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('type aliases and concrete implementations share constructors, methods and machine code',()=>{
  const source=`typealias String = Vector<Char>;
    struct Vector<T>{x:T}
    impl<T> Vector<T>{
      fn new(x:T):Self = Self{x};
      fn get(self):T = self.x;
    }
    impl String { fn code(self):Uint = self.get() as Uint; }
    fn String::read(self) = self.code();
    fn main(){
      let s:String=String::new('*');
      let t:Vector<Char>=Vector<Char>::new('*');
      let f:(*String)->Uint=String::read;
      *(4000 as *Uint)=f(&s);
      *(4004 as *Uint)=Vector<Char>::code(t);
      *(4008 as *Uint)=sizeOf<String>();
    }`;
  const b=load(source);
  run();
  assert.deepEqual([4000,4004,4008].map(a=>cpu.memory_read(a)),[42,42,4]);
  assert.equal(b.ast!.children[0].kind,'TypeAlias');
  assert.equal(b.ast!.children[0].declared!.name,'Vector<Char>');
  assert.equal([...b.analysis!.functions.keys()].filter(k=>k.endsWith('::new')).length,1);
  assert.match(compile(source.replace('self.code()', 'Vector<Uint>::code(self)')).error!.reason,/Unknown associated/);
});

test('alias constructors infer open parameters while preserving fixed ones',()=>{
  load(`struct Map<K,V>{key:K, value:V}
    typealias IntMap<V> = Map<Int,V>;
    typealias Table = IntMap<Uint>;
    impl<K,V> Map<K,V> { fn new(key:K,value:V):Self = Self{key,value}; }
    impl<T> IntMap<T> { fn get(self) = self.value; }
    impl<T> Map<Bool,T> { fn get(self) = self.value+1; }
    fn main(){
      let a=IntMap::new(0,21);
      let b=IntMap {key:0,value:20};
      let c=Map<Bool,Uint>{key:true,value:0};
      *(4000 as *Uint)=a.get()+Table::get(b)+c.get();
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('methods on builtins use the original storage or a temporary and evaluate receivers once',()=>{
  load(`typealias Address = Uint;
    impl Address {
      fn bump(self){ *self=*self+1; }
      fn plus(self,n:Uint)=*self+n;
    }
    impl Byte {fn set(self){*self=42;}}
    static calls:Uint=0;
    fn next(){calls=calls+1; 39}
    fn main(){
      let n=next().plus(1);
      Uint::bump(n);
      n.bump();
      *(4000 as *Uint)=n;
      *(4004 as *Uint)=41.plus(calls);
      let pair=[1 as Byte,2 as Byte];
      pair[1].set();
      *(4008 as *Uint)=pair[1] as Uint;
    }`);
  run();
  assert.deepEqual([4000,4004,4008].map(a=>cpu.memory_read(a)),[42,42,42]);
});

test('aliases work on slices, function pointers, casts, enum constructors and arms',()=>{
  load(`typealias Callback<T>=(T)->T;
    typealias Words=&Uint;
    typealias Ptr=*Uint;
    typealias Choice=Maybe<Uint>;
    enum Maybe<T>{none,some(T)}
    impl Choice {fn new(n:Uint) = Self::some(n);}
    impl Words {fn first(self)=(*self)[0];}
    fn inc(n:Uint)=n+1;
    fn main(){
      let f:Callback<Uint>=inc;
      let array=[41];
      let words:Words=&array;
      let c=Choice::new(f(words.first()));
      *(4000 as Ptr)=switch c {Choice::none -> 0, Choice::some -> c.0};
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('an impl parameter list can precede a module root path',()=>{
  load(`mod data {struct Cell<T>{value:T}}
    mod methods {impl<T> ::data::Cell<T>{fn get(self) = self.value;}}
    fn main(){let c=data::Cell{value:42}; *(4000 as *Uint)=c.get();}`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('generic pointer aliases lay out their nested record even without a separate constructor',()=>{
  load(`typealias CellPtr<T>=*Cell<T>;
    struct Cell<T>{x:T}
    fn main(){let p=4000 as CellPtr<Uint>; p.x=42;}`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('overlap is rejected at declaration time including aliases and repeated parameters',()=>{
  for(const pair of [
    'impl<T> Map<Int,T>{fn foo(){}} impl<T> Map<T,Char>{fn foo(){}}',
    'impl<K,V> Map<K,V>{fn foo(){}} impl Map<Int,Uint>{fn foo(){}}',
    'typealias D=Map<Uint,Uint>; impl D{fn foo(){}} impl Map<Uint,Uint>{fn foo(){}}',
    'impl<T> Map<T,T>{fn foo(){}} impl<T> Map<T,Char>{fn foo(){}}',
    'typealias A=Uint; impl A{fn foo(){}} impl Uint{fn foo(){}}'
  ]) assert.match(compile('struct Map<K,V> '+pair+' fn main(){}').error!.reason,/Overlapping definitions of foo/,pair);
  load('struct Map<K,V> impl<T> Map<T,T>{fn foo(){}} impl<T> Map<T,*T>{fn foo(){}} fn main(){}');
});

test('type alias cycles, arity and unconstrained parameters are diagnosed',()=>{
  for(const [src,re] of [
    ['typealias A=B; typealias B=*A;',/Cyclic type alias/],
    ['typealias A<T>=Uint;',/Unused type parameter/],
    ['typealias A<T>=*T; fn f(a:A){}',/expects 1 type argument/],
    ['typealias A=Uint; fn f(a:A<Byte>){}',/expects 0 type argument/],
    ['impl<T> Uint {fn f(){}}',/Unused type parameter/],
    ['typealias A=Uint; struct A',/Duplicate type/],
  ] as const) assert.match(compile(src+' fn main(){}').error!.reason,re,src);
});

test('reject missing type parameters and invalid receiver signatures',()=>{
  for(const src of [
    'struct V<T> impl V<T>{fn f(self){}} fn main(){}',
    'struct V<T> impl V{fn f(self){}} fn main(){}',
    'struct V impl V {fn f(x:Uint,self){}} fn main(){}',
    'struct V impl V {fn f(self:Uint){}} fn main(){}',
    'struct V impl V {fn new():Self{Self}} fn main(){let v=V; v.new();}',
  ]) assert.ok(compile(src).error,src);
});


test('qualified and dot calls have the same receiver address, code and effects',()=>{
  const common=`struct Vec<T>{ value:T, count:Uint }
    impl<T> Vec<T>{
      fn new(x:T):Self{Self{value:x,count:0}}
      fn first(self):T {self.value}
    }
    fn Vec<T>::update(self, n:T, i:Uint, j:Uint){self.value=n; self.count=i+j;}
    fn main(){
      let v=Vec<Uint>::new(1);
      v.update(23,10,32);
      *(4000 as *Uint) = v.first();
      *(4004 as *Uint) = v.count;
    }`;
  const dot=load(common);
  run();
  const qualified=load(common.replace('v.update(', 'Vec<Uint>::update(v,').replace('v.first()', 'Vec<Uint>::first(v)'));
  assert.deepEqual(qualified.program!.words,dot.program!.words);
  run();
  assert.equal(cpu.memory_read(4000),23);
  assert.equal(cpu.memory_read(4004),42);
  assert.match(compile(common.replace('v.first()', 'Vec<Int>::first(v)')).error!.message,/Expected/);
  assert.ok(compile('struct S fn S::other(x:*S){} fn main(){ let s=S; S::other(s); }').error);
});

test('pointer receivers and Self keep their declared type in nested method calls',()=>{
  load(`struct Counter { value:Uint }
    impl Counter {
      fn add(self,n:Uint) { self.value=self.value+n; }
      fn bump(self){Self::add(self,1); self.add(1);}
    }
    fn main(){
      let c=Counter{value:4};
      let p=&c;
      p.bump();
      Counter::bump(c);
      *(4000 as *Uint)=p.value;
    }`);
  run();
  assert.equal(cpu.memory_read(4000),8);
});

test('shared dependencies expand once in either order with original source locations',()=>{
  const files = new Map([
    ['/std/mem','fn mem(): Uint { 21 }'],
    ['/std/string','@!include(/std/mem)\nfn string(): Uint { mem() }'],
  ]);
  for (const paths of [['/std/mem','/std/string'],['/std/string','/std/mem']]) {
    const main = paths.map(p=>'@!include('+p+')\n').join('')+'fn main(){ *(4000 as *Uint) = string() + mem(); }';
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
    'fn main(){ *(4000 as *Uint) = answer(); }',
  ].join('\n');
  const b = load(main,new Map([['/lib','fn answer():Uint { 42 }']]));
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
    'asm fn raw(x:Uint):Uint { ret }',
    'fn twice(x:Uint):Uint {',
    '  raw(x+x)',
    '}',
    'fn main(){',
    '  let f = twice;',
    '  let x = f(21);',
    '  *(4000 as *Uint) = x;',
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
  const b=load('fn recurse(n:Uint):Uint { if n==0 {1} else { recurse(n-1) } }\nfn main(){\n let x=recurse(3);\n}');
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
  const b = load(`struct String { chars: &Char }
fn String::foreach(self, action: (*Char) -> ()) {
  let idx = 0;
  while idx < self.chars.size {
    action(self.chars.ptr + idx);
    idx = idx + 1;
  }
}
fn main() {
  let str = String { chars: "ab" };
  str.foreach({ c: *Char -> *c = 'a' });
  str.foreach() { c: *Char -> *c = 'b' }
  str.foreach { c: *Char -> *c = 'c' }
  str.foreach { c -> *c = 'd' }
  str.foreach { *it = ((*it as Uint) + 1) as Char }
  if str.chars[1] != 'e' { panic(); }
}`);
  const lambdas = [...b.analysis!.functions.values()].filter(fn=>fn.node.kind==='Lambda');
  assert.equal(lambdas.length,5);
  assert.deepEqual(lambdas.map(fn=>fn.variables[0].node.text),['c','c','c','c','it']);
  run();
});

test('contextual parameters, generic callbacks, explicit returns and trailing calls with arguments', () => {
  load(`fn apply<T>(x: T, f: (T) -> T): T { f(x) }
fn choose(f: (Uint, Uint) -> Bool): Bool { f(4, 9) }
fn main() {
  let add = { a: Uint, b: Uint -> a + b };
  let pred: (Uint) -> Bool = { it > 2 };
  let f = { x: Uint -> if x == 0 { return 7; } x };
  let n = apply<Uint>(add(2, 3)) { x -> x * 2 };
  let m = apply<Uint>(n, { it + 1 });
  if pred(m) {
    if (choose { a, b: Uint -> a < b }) {
      *(24000 as *Uint) = m + f(0);
    }
  }
}`);
  run();
  assert.equal(cpu.memory_read(24000),18);
});

test('lambda frames support generics, statics, zero arguments, locals and returned pointers', () => {
  load(`static inc: (Uint) -> Uint = { it + 1 };
static counter: Uint = 0;
fn bump() { counter = inc(counter); }
fn identity<T>(): (T) -> T { { value: T -> let copy = value; copy } }
fn run(f: () -> Uint): Uint { f() }
fn main() {
  let a = identity<Uint>();
  let b = identity<Byte>();
  let outer = { -> 4 };
  let result = run { bump(); return 8; };
  let block = { let n = 1; n + 2 };
  *(24000 as *Uint) = a(result) + outer() + counter + block + (b(5) as Uint);
}`);
  run();
  assert.equal(cpu.memory_read(24000),21);
});

test('implicit lambdas in call arguments and nested return types keep distinct scopes', () => {
  load(`fn invoke(f: (Uint) -> ()) { f(3); }
fn main() {
  let factory: () -> (Uint) -> Uint = { { it + 2 } };
  let f = factory();
  *(24000 as *Uint) = f(5);
  invoke({ *(24000 as *Uint) = *(24000 as *Uint) + it; return; });
}`);
  run();
  assert.equal(cpu.memory_read(24000),10);
});

test('lambda diagnostics and scope boundaries', () => {
  for (const [body,reason] of [
    ['let f = { x -> x };', /Cannot infer type/],
    ['let n = 4; let f: (Uint) -> Uint = { it + n };', /cannot capture local n/],
    ['let f: (Uint, Uint) -> Uint = { it };', /Implicit it/],
    ['let f: (Uint) -> Uint = { -> 1 };', /Expected 1 lambda parameter/],
    ['let f: (Uint) -> Bool = { it + 1 };', /Expected Bool/],
    ['let f: (Uint) -> Uint = { x: Byte -> x };', /Expected Uint/],
    ['let f = { x: Uint -> if x == 0 { return true; } x };', /Expected Bool/],
    ['while true { let f = { -> break; }; }', /outside a loop/],
    ['let x = 2; let f = { x: Uint, x: Uint -> x };', /Duplicate parameter/],
    ['other { 2 };', /final function pointer/],
  ] as const) {
    const r = compile('fn other(n: Uint) {} fn main() { '+body+' }');
    assert.match(r.error?.message ?? '',reason,body);
  }
});

test('repo aliases follow the declaring repository, local roots and canonical include guards',()=>{
  const a='https://example.org/first.git', b='https://example.net/second.git';
  const files = new Map([
    ['/mem','fn local():Uint { 100 }'],
    [a+'#/mem','fn first():Uint { 20 }'],
    [b+'#/mem','fn second():Uint { 3 }'],
    [a+'#/api','@!repo(lib, '+b+')\n@!include(/mem)\n@!include(lib/mem)']
  ]);
  const body = '@!include(/mem)\n@!repo(lib, '+a+')\n@!repo(lib, '+a+')\n@!repo(alias, '+a+')\n@!include(lib/api)\n@!include(alias/mem)\nfn main(){ *(24000 as *Uint)=local()+first()+second(); }';
  const result = load(body,files);
  run();
  assert.equal(cpu.memory_read(24000),123);
  assert.deepEqual([...result.included],['/mem',a+'#/api',a+'#/mem',b+'#/mem']);
  assert.equal(compile(body).missing,undefined);
  assert.equal(compile(body,new Map([['/mem','']])).missing,a+'#/api');
  files.set(b+'#/mem','@!repo(back, '+a+')\n@!include(back/api)');
  assert.match(compile(body,files).error!.message,/Include cycle/);
  files.set(b+'#/mem','fn second():Uint { missing }');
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
      let small:Byte = 6;
      let n=max(3,small);
      let neg=max(3,-2);
      let s:Int=max(1,8);
      let v:Byte=zero();
      let p:(Uint)->Uint=identity;
      *(4000 as *Uint)=p(identity(40))+identity<Uint>(2);
      *(4004 as *Uint)=(n as Uint)+(neg as Uint)+(s as Uint)+(v as Uint);
    }`);
  run();
  assert.deepEqual([4000,4004].map(x=>cpu.memory_read(x)),[42,17]);
  const f=b.analysis!.functions;
  assert.equal(f.get('identity<Uint>')!.sites.length,3);
  assert.equal(f.get('max<Int>')!.sites.length,2);
  assert.ok(f.has('max<Byte>') && f.has('zero<Byte>'));
});

test('generic inference checks arguments once, independently of runtime order',()=>{
  const b=load(`static calls:Uint=0;
    fn record(x:Uint):Uint {calls=calls*10+x; x}
    fn left<T>(x:T,y:T):T { x }
    fn apply<A,B>(v:A,f:(A)->B):B { f(v) }
    fn main(){
      let n = left(apply(record(1)){ it+1 },record(2));
      *(4000 as *Uint)=calls*10+n;
    }`);
  run();
  assert.equal(cpu.memory_read(4000),122);
  assert.equal([...b.analysis!.functions.values()].filter(f=>f.node.kind==='Lambda').length,1);
  assert.equal(b.analysis!.functions.get('apply<Uint, Uint>')!.sites.length,1);
});

test('generic callbacks, implicit it, typed lambdas and generic function references',()=>{
  const b=load(`fn id<T>(x:T):T {x}
    fn apply<A,B>(v:A,f:(A)->B):B { f(v) }
    fn reverse<A,B>(f:(A)->B,v:A):B { f(v) }
    fn main(){
      let n=apply(3){ it>1 };
      let v=apply(8){ a:Byte -> a as Uint };
      let c=reverse({ x -> x+1 },v);
      *(4000 as *Uint)=apply(c,id)+(n as Uint);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),10);
  for (const name of ['apply<Uint, Bool>','apply<Byte, Uint>','reverse<Uint, Uint>','id<Uint>'])
    assert.ok(b.analysis!.functions.has(name),name);
});

test('method type arguments work on concrete types, qualified aliases and standalone declarations',()=>{
  const b=load(`mod data {
      struct Something {}
      impl Something {
        fn doThing<T>() {}
        fn identity<T>(x:T):T = x
        fn ptr<T>():*T = 12 as *T
      }
      struct Cell<T>{value:T}
      typealias NumberCell=Cell<Uint>
      impl<T> Cell<T> {
        fn map<U>(self, f:(T)->U): Cell<U> = Cell<U>{ value:f(self.value) }
      }
      fn Cell<T>::useOther<U>(self, v:U):U = v
    }
    use data::{Something,NumberCell,Cell};
    fn main(){
      Something::doThing<Uint>()
      let p:*Uint = Something::ptr()
      let f = Something::identity<Uint>
      let c=NumberCell{value:f(30)}
      let a=c.map<Byte>{it as Byte}
      let b=NumberCell::map(c){it+1}
      let d=b.useOther<Cell<Byte>>(a)
      *(4000 as *Uint)=d.value as Uint + (p as Uint)
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
  for (const name of ['data::Something::doThing<Uint>','data::Something::ptr<Uint>',
    'data::Cell<Uint>::map<Byte>','data::Cell<Uint>::map<Uint>','data::Cell<Uint>::useOther<data::Cell<Byte>>'])
    assert.ok(b.analysis!.functions.has(name),name);
});

test('inline generic methods infer from captures and evaluate a receiver once',()=>{
  const b=load(`struct Box<T>{v:T}
    static calls:Uint=0
    fn next():Box<Uint>{calls=calls+1;Box{v:40}}
    impl<T> Box<T> {
      inline fn apply<U>(self, f:(T)->U):U = f(self.v)
      fn before(self,x:T)=self.v < x
    }
    fn main(){
      let delta=2
      let n=next().apply { it+delta }
      let x=Box{v:n}
      let b=(&x).apply<Bool>{ it == 42 }
      if b && x.before(43){*(4000 as *Uint)=n+calls}
    }`);
  run();
  assert.equal(cpu.memory_read(4000),43);
  assert.ok(b.analysis!.functions.has('Box<Uint>::apply<Uint>'));
  assert.ok(b.analysis!.functions.has('Box<Uint>::apply<Bool>'));
});

test('infer generic records and associated functions inside another specialization',()=>{
  const b=load(`struct Box<T> { item:T }
    struct Flag<T>
    enum Maybe<T> { none, some(T), pair { x:T, y:T } }
    impl<T> Box<T> {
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
      let none:Maybe<Uint>=Maybe::none;
      let marker:Flag<Bool>=Flag;
      let m=Maybe::pair {y:d.get().item,x:1};
      *(4000 as *Uint)=read(none,3)+read(m,1)+read(Maybe::some(4),9);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),19);
  assert.ok(b.analysis!.functions.has('Box<Box<Uint>>::new'));
  assert.ok(b.analysis!.functions.has('wrap<Box<Box<Uint>>>'));
});

test('infer array, tuple, pointer and slice types with the existing array borrow conversion',()=>{
  const b=load(`fn head<T>(s:&T):T {s[0]}
    fn first<T>(a:&2 T):T { a[0] }
    fn select<A,B>(x:(A,*B)):B { *x.1 }
    fn main(){
      let a=[10,11];
      let v=head(&a);
      let t=select((true,&v));
      *(4000 as *Uint)=t+first(a)+(head("A") as Uint);
    }`);
  run();
  assert.equal(cpu.memory_read(4000),85);
  assert.ok(b.analysis!.functions.has('select<Bool, Uint>'));
});

test('inference errors at the call site, and concrete type annotations remain required',()=>{
  for(const [src,re] of [
    ['fn f<T>():Uint { sizeOf<T>() } fn main(){f();}',/Cannot infer T.*f<T>/],
    ['fn id<T>(x:T):T{x} fn main(){let f=id;}',/Cannot infer T/],
    ['enum E<T>{none} fn main(){let a=E::none;}',/Cannot infer T/],
    ['fn dup<T>(x:(T,T)){} fn main(){dup((true,1));}',/Conflicting types for T/],
    ['fn f<T>(x:T,y:T){} fn main(){f(true,1);}',/Expected Bool, got Uint/],
    ['fn f<T>(x:T){} fn main(){f();}',/expects 1/],
    ['struct Box<T>{v:T} fn main(){let b:Box = Box {v:0};}',/expects 1/],
    ['fn f<T>(x:T):T{x} fn main(){let a:Byte=f(256);}',/out of range/],
  ] as const) assert.match(compile(src).error?.message ?? '',re,src);
  const err=compile('@!include(/lib)\nfn main(){}',new Map([['/lib','fn empty<T>(){}\nfn g(){empty();}']])).error!;
  assert.match(err.message,/\/lib · Line 2.*Cannot infer T/);
});

test('sequence type syntax is separate from address expressions and array literals',()=>{
  for(const [statement, message] of [
    ['let bad = &3;', /addressable value/],
    ['let bad: &3 = [0;3];', /Expected a type/],
    ['let bad: &0 Byte = [0];', /Array length/],
    ['sizeOf<&3 !>();', /value type for the element/],
    ['let old: [Uint; 2] = [1,2];', /Fixed arrays use &5 T/],
    ['let old: &[Char] = "ab";', /Slice types use &T/],
    ['let bad: &3 Uint = [1,2];', /Expected &3 Uint, got &2 Uint/],
  ] as const) assert.match(compile('fn main(){'+statement+'}').error?.message ?? '',message,statement);
  load('fn main(){let p: *&3 Uint = &[7;3]; let x: &Uint = p; *(4000 as *Uint) = x[1];}');
  run();
  assert.equal(cpu.memory_read(4000),7);
});

test('inline parents, grouped imports, qualified records, generic methods and two file layouts',()=>{
  const src=`mod moduleA {
    mod module1;
    struct SomeType { n: Uint }
    fn id<T>(x:T):T{x}
  }
  use moduleA::{module1::{SomeType1, read as get}, SomeType};
  fn main(){
    let x=SomeType {n:20};
    let y=SomeType1::new(moduleA::id(22));
    *(4000 as *Uint)=get(x)+y.read();
  }`;
  const child=`use super::SomeType;
    struct SomeType1<T> { n:T }
    impl<T> SomeType1<T> {fn new(n:T):Self{ Self{n} } fn read(self):T{self.n}}
    fn read(v:SomeType):Uint{v.n}`;
  for (const path of ['/moduleA/module1.mbr','/moduleA/module1.ember','/moduleA/module1/mod.mbr','/moduleA/module1/mod.ember']){
    const b=load(src,new Map([[path,child]]));
    assert.deepEqual([...b.included],[path]);
    assert.equal(sourceSpan(b,b.analysis!.functions.get('moduleA::module1::read')!.node).file,path);
    assert.ok(b.analysis!.functions.has('moduleA::module1::SomeType1<Uint>::read'));
    assert.ok(b.analysis!.functions.has('moduleA::id<Uint>'));
    run();
    assert.equal(cpu.memory_read(4000),42);
  }
});

test('namespaces isolate records and mutable statics and honor local shadowing',()=>{
  load(`mod a {
    static x:Uint=19;
    struct Box{n:Uint}
    fn read():Box{ x=x+1; Box { n:x } }
  }
  mod b {
    use ::a::read as first;
    static x:Uint=21;
    struct Box{n:Uint}
    fn read():Box{ Box{n:x+first().n} }
  }
  use b::*;
  fn one():Uint{1}
  fn main(){
    let one=0;
    let f=read;
    let read=1;
    let b:Box=f();
    *(4000 as *Uint)=b.n+::one()+one;
    *(4004 as *Uint)=a::x+x+read;
  }`);
  run();
  assert.deepEqual([4000,4004].map(p=>cpu.memory_read(p)),[42,42]);
});

test('expression bodies lower to a block with one value, preserving the original source',()=>{
  const source='fn someFun(): Uint = 0; fn main() = *(4000 as *Uint) = someFun() + 42;';
  const result=load(source);
  const body=result.ast!.children[0].children[0];
  assert.equal(body.kind,'Block');
  assert.deepEqual(body.children.map(n=>n.kind),['Number']);
  assert.equal(source.slice(body.children[0].start,body.children[0].end),'0');
  run();
  assert.equal(cpu.memory_read(4000),42);
  const braces=load('fn someFun(): Uint { 0 } fn main(){*(4000 as *Uint) = someFun() + 42}');
  assert.deepEqual(result.program!.words,braces.program!.words);
});

test('expression bodies support generics, associated functions, conditional expressions and exports',()=>{
  load(`use lib::twice;
    fn main(){*(4000 as *Uint)=twice(21);}`,new Map([
    ['/lib.mbr','mod math; export math::twice;'],
    ['/math.mbr',`struct Box<T>{n:T}
      impl<T> Box<T>{
        fn new(n:T):Self = Self{n};
        fn get(self):T = self.n;
      }
      fn Box<T>::value(self):T = self.get();
      fn id<T>(x:T):T = x;
      fn twice(n:Uint):Uint =
        if n == 0 { 0 } else { let b = Box<Uint>::new(id(n)); b.value() * 2 };`]
  ]));
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('expression bodies require a value and terminator and check the declared return type',()=>{
  for(const [decl,expected] of [
    ['fn f():Uint = 1',/Expected a newline or ;/],
    ['fn f() = 0',/Expected a newline or ;/],
    ['struct X impl X {fn f() = 0 fn g() = 1}',/Expected a newline or ;/],
    ['fn f():Uint = ;',/Expected .*expression/],
    ['fn f():Uint = true;',/Uint.*Bool/],
    ['fn f():Uint = if true {1}\n@!include(/bad)\nelse {2};',/only allowed at the top level/],
    ['asm fn f():Uint = 0;',/Expected \{/]
  ] as const) assert.match(compile(decl+' fn main(){}').error!.reason,expected,decl);
});

test('a closing brace or end of file terminates an expression body',()=>{
  assert.ok(compile('struct X impl X {fn f() = 0} fn main(){}').program);
  for(const decl of ['fn someFun() = 0','fn someFun(): Uint = 0']){
    assert.ok(compile('fn main(){} '+decl).program);
    assert.ok(compile('fn main(){} '+decl+';').program);
  }
});

test('result inference uses the definition even for forward calls and pointers',()=>{
  const b=load(`fn main(){
      let f: () -> Uint = someFun;
      let signed: Int = negative();
      *(4000 as *Uint)=f()+answer(false);
    }
    fn answer(flag:Bool){if flag {return 0;} 42}
    fn negative() = -1;
    fn small():Byte = 0;
    fn someFun() = 0;`);
  const funcs=b.analysis!.functions;
  for(const [name,ty] of [['someFun','Uint'],['negative','Int'],['small','Byte'],['answer','Uint']]){
    assert.equal(funcs.get(name)!.node.declared!.name,ty);
  }
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.match(compile('fn main(){let n:Int=f();} fn f()=0;').error!.reason,/Expected Int, got Uint/);
});

test('inferred results specialize per type and cross file boundaries',()=>{
  const files=new Map([['/lib.mbr',`mod data {
    struct Box<T>{x:T}
    impl<T> Box<T>{ fn new(x:T) = Self{x}; fn get(self) = self.x; }
    fn id<T>(x:T) = x;
  }
  export data::{Box,id};`]]);
  const b=load(`use lib::{Box,id};
    fn main(){
      let b = Box<Uint>::new(id(42));
      if id(true) { *(4000 as *Uint) = b.get(); }
    }`,files);
  assert.equal(b.analysis!.functions.get('lib::data::id<Bool>')!.node.declared!.name,'Bool');
  assert.equal(b.analysis!.functions.get('lib::data::id<Uint>')!.node.declared!.name,'Uint');
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('inference detects cycles, mismatched returns and accidental access to caller locals',()=>{
  for (const [src,reason] of [
    ['fn a()=b(); fn b()=a(); fn main(){}',/recursive.*explicit return type/],
    ['fn f<T>(x:T)=f(x); fn main(){f(1);}',/recursive.*explicit return type/],
    ['fn f(){if true{return 0;} false} fn main(){}',/Expected Uint, got Bool/],
    ['fn main(){let local=1; f();} fn f()=local;',/Unknown variable local/],
    ['fn main(){loop { f(); }} fn f(){break; 0}',/outside a loop/]
  ] as const) assert.match(compile(src).error!.reason,reason,src);
  load('fn a():Uint=b(); fn b()=a(); fn again(){again();} fn main(){}');
});

test('use keeps names inside the importing module, including through aliases and globs',()=>{
  const source=`mod mem {fn copySlice():Uint{42}}
    mod string {
      use ::mem::copySlice;
      use ::mem as m;
      fn result():Uint{copySlice()}
    }`;
  load(source+`use string::*; fn copySlice():Uint{0}
    fn main(){*(4000 as *Uint)=result()+copySlice();}`);
  run();
  assert.equal(cpu.memory_read(4000),42);
  for(const statement of [
    'use string::copySlice;', 'export string::copySlice;', 'use string::m::copySlice;',
    'mod sibling {use super::string::copySlice;}'
  ]) assert.match(compile(source+statement+' fn main(){}').error!.reason,/does not export/,statement);
  assert.match(compile(source+'fn main(){string::copySlice();}').error!.reason,/does not export/);
  assert.match(compile(source+'fn main(){}',new Map(),'string::copySlice()').error!.reason,/does not export/);
});

test('explicit exports chain across later groups, aliases and wildcards without leaking local names',()=>{
  const src=`use lib::api::*;
    fn main(){let n:Box=Box{v:20}; *(4000 as *Uint)=read(n)+other()+local();}`;
  const files=new Map([
    ['/lib.mbr','mod api {export super::string::*;} mod string; mod mem;'],
    ['/string.mbr',`export ::mem::{Box, get as read};
      export helper as other;
      use ::mem::value as helper;
      fn local():Uint{helper()}`],
    ['/mem.mbr','struct Box {v:Uint} fn get(b:Box):Uint{b.v} fn value():Uint{11}']
  ]);
  load(src,files);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.match(compile('use lib::api::helper; fn main(){}',files).error!.reason,/Unresolved import/);
  assert.match(compile('mod a{fn f(){}} mod b{export ::a::f; fn g(){f();}} fn main(){}').error!.reason,/Unknown function b::f/);
});

test('exports reject conflicts, unresolved paths and invalid syntax',()=>{
  for (const [source,reason] of [
    ['mod a{struct X} mod b{struct X} export a::X; export b::X;',/Conflicting name X/],
    ['mod a{struct X} struct X export a::X;',/Conflicting name X/],
    ['mod a{} export a::missing;',/Unresolved export/],
    ['mod a{export ::b::x;} mod b{export ::a::x;}',/Unresolved export/],
    ['mod a{} export a::* as b;',/Cannot rename a wildcard/],
    ['mod a{} export a',/Expected ; after export/]
  ] as const) assert.match(compile(source+' fn main(){}').error!.reason,reason,source);
});

test('external libraries have their own root and cannot declare IO',()=>{
  const files=new Map([['/lib.ember','mod mem; export mem::read; fn value():Uint{41}'],
    ['/mem/mod.mbr','fn read():Uint{::value()+1}']]);
  const checked=compile('',files);
  assert.ifError(checked.error);
  assert.equal(checked.library,'/lib.ember');
  assert.equal(checked.program,undefined);
  assert.ok(checked.analysis!.functions.has('mem::read'));
  const src='use lib::read; fn value():Uint{0} fn main(){ *(4000 as *Uint)=read(); }';
  load(src,files);
  run();
  assert.equal(cpu.memory_read(4000),42);
  files.set('/mem/mod.mbr','// device\nio lamp1: Lamp;\nfn read():Uint{0}');
  for(const root of ['',src]){
    const error=compile(root,files).error!;
    assert.equal(error.at.file,'/mem/mod.mbr');
    assert.equal(error.at.line,2);
    assert.match(error.reason,/removed.*Hardware/);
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

test('qualified enum arms and imports work in the expression inspector',()=>{
  const src=`mod driver {
      enum Choice<T> {none, one(T)}
      fn answer():Choice<Uint>{Choice::one(42)}
    }
    use driver::answer;
    fn main(){ let item=answer(); *(4000 as *Uint)=switch item {
        driver::Choice::one -> item.0, driver::Choice::none -> 0
    }; }`;
  load(src);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.ok(compile(src,new Map(),'answer()').program);
  assert.ok(compile(src,new Map(),'driver::answer()').program);
});

test('heap() is a function returning all aligned storage after the program image',()=>{
  const lib='fn alloc(n:Uint):&Byte {heap()[..n]}';
  const build=load(`
    use lib::alloc;
    static n:Uint=23;
    static getHeap: () -> &Byte = heap;
    fn main(){
      let b=alloc(1);
      b[0]=n as Byte;
      let all=getHeap();
      all[heap().size-1]=42;
    }`,new Map([['/lib.mbr',lib]]));
  const base=build.program!.words.length*4;
  assert.doesNotMatch(build.assembly!,/^__(alloc|free):/m);
  run();
  assert.equal(cpu.memory_byte(base),23);
  assert.equal(cpu.memory_byte(983039),42);
});

test('heap() takes no arguments and can be shadowed',()=>{
  for(const [source,re] of [
    ['static heap:&Byte; fn main(){}',/Expected =/],
    ['fn main(){heap(1);}',/argument|Expected 0/],
    ['fn main(){heap<Byte>();}',/not a generic/],
  ] as const) assert.match(compile(source).error?.message ?? '',re,source);
  const b=load('static heap:Uint=42; fn main(){*(4000 as *Uint)=heap;}');
  assert.equal(b.analysis!.helpers.size,0);
  run();
});

test('built-in types are PascalCase and user identifiers retain their spelling',()=>{
  for(const legacy of ['UInt','uint','int','char','byte','bool']) {
    assert.ok(compile('fn f(x:'+legacy+'){} fn main(){}').error,legacy);
  }
  load('fn main(){let byte:Byte=1; let uint:Uint=sizeOf<Byte>(); if byte as Uint != uint {panic();}}');
  run();
});

test('leading :: anchors imports, values and types to the application root',()=>{
  const src=`static shift:Uint=1;
    fn rootValue():Uint {40}
    mod data {
      struct Box<T> { x:T }
      fn Box<T>::new(x:T):Self {Self{x}}
      fn one():Uint {1}
      enum Choice { yes, no }
    }
    mod nested {
      mod data {fn one():Uint {99}}
      use ::data::{Box, one as inc};
      fn check(x: ::data::Choice):Uint {
        let rootValue=0;
        let item: ::data::Box<Uint> = ::data::Box<Uint>::new(::rootValue());
        let nested = Box<Box<Uint>>::new(item);
        let n=4 >> ::shift;
        let limit=3;
        if n < limit && n > ::shift {
          return switch x {
            ::data::Choice::yes -> nested.x.x + inc() + ::data::one(),
            ::data::Choice::no -> data::one(),
          };
        }
        0
      }
    }
    fn main(){*(4000 as *Uint)=::nested::check(::data::Choice::yes);}`;
  load(src);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.ok(compile(src,new Map(),'::data::one()').program);
  assert.match(compile('fn main(){::missing();}').error!.message,/Unknown item missing/);
  assert.match(compile('fn f(){} fn main(){crate::f();}').error!.message,/Unknown module or type crate/);
  assert.match(compile('fn f(){} use crate::f; fn main(){}').error!.message,/Unresolved import/);
  assert.ok(compile('mod crate { fn f(){} } fn main(){crate::f();}').program);
  assert.match(compile('fn main(){::;}').error!.message,/Expected a name/);
});

test('a library resolves :: against its own root even with a conflicting application module',()=>{
  const src=`mod interrupt {fn get():Uint{100}}
    mod app {use ::lib::mem::answer; fn run():Uint{answer()}}
    fn main(){*(4000 as *Uint)=app::run();}`;
  const files = new Map([
    ['/lib.mbr','mod interrupt; mod mem {mod allocator; export allocator::answer;}'],
    ['/interrupt.mbr','fn get():Uint{21}'],
    ['/mem/allocator.mbr','use ::interrupt::get; fn answer():Uint{::interrupt::get()+get()}']
  ]);
  load(src,files);run();
  assert.equal(cpu.memory_read(4000),42);
  const repo='https://github.com/example/std.git';
  const remote = new Map([...files].map(([k,v])=>[repo+'@dev#'+k,v]));
  const dep='!@repo(std, '+repo+', dev)\n'+src.replace('::lib::','std::');
  load(dep,remote);run();
  assert.equal(cpu.memory_read(4000),42);
});

test('infix methods chain left, below shifts and above comparisons', () => {
  load(`impl Uint { infix fn minus(self, rhs: Uint) = *self - rhs; }
    infix fn Uint::plus(self, rhs: Uint) = *self + rhs;
    fn main() {
      if 50 minus 2 * 3 minus
          1 << 1 == 42 {
        *(4000 as *Uint) = Uint::plus(35, 1).plus(2) plus 4;
      }
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('infix methods specialize and start on the last line of the receiver', () => {
  load(`struct Pair<T> { n:T }
    typealias Num = Pair<Uint>;
    impl<T> Pair<T> { infix fn plus(self, rhs: Self): T = self.n + rhs.n; }
    fn visit(f: (Uint)->()) { f(0); }
    fn store(x: Uint) { *(4000 as *Uint) = x; }
    fn main() {
      visit { store(it); }
      store(Num {
        n: 30
      } plus Num { n:12 });
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
  assert.match(compile('infix fn Uint::plus(self,x:Uint)=*self+x; fn main(){let a=1\nplus 2;}').error!.reason,/Expected ;/);
});

test('infix notation requires an opted in receiver method with one other argument', () => {
  for (const decl of [
    'infix fn add(x:Uint,y:Uint)=x+y;',
    'impl Uint { infix fn add(a:Uint, b:Uint)=a+b; }',
    'infix fn Uint::add(self)=*self;',
    'impl Uint { infix fn add(self,a:Uint,b:Uint)=a+b; }'
  ]) assert.match(compile(decl+' fn main(){}').error!.reason,/infix.*self.*one/);
  assert.match(compile('fn Uint::add(self,x:Uint)=*self+x; fn main(){let a=1 add 2;}').error!.reason,/not declared infix/);
  assert.match(compile('struct A { f:(Uint)->Uint } fn main(){let a=A{f:{it}}; let b=a f 1;}').error!.reason,/No infix method/);
});

test('infix parsing preserves adjacent switch arms and calls after trailing lambdas', () => {
  load(`enum E { a, b }
    fn visit(f: (Uint)->()) { f(0); }
    fn store(n: Uint) { *(4000 as *Uint) = n; }
    fn main() {
      let e = E::b;
      switch e { E::a -> {} E::b -> { visit { store(it); } store(42); } }
    }`);
  run();
  assert.equal(cpu.memory_read(4000),42);
});

test('a backslash joins one physical line and leaves repeated arrays intact', () => {
  load(String.raw`fn main() {
    let a = 10 \
      - 3
    let b = 10 -
      3
    let c = 10 // a backslash in a comment does nothing \
      - 3;
    let words = [a; 8]
    *(4000 as *Uint) = words[7] + b + c
  }`);
  run();
  assert.equal(cpu.memory_read(4000),24);
});

test('inline captures and local exits work in a smaller machine with a custom stack', () => {
  const b = load(`@!memory(512 KiB)
@!stack(32 KiB)
inline fn foreach(count: Uint, action: (Uint) -> ()) {
  let i = 0
  while i < count {
    action(i)
    i = i + 1
  }
}
fn sum(): Uint {
  let n = 0
  foreach(10) {
    if it == 2 { return@foreach }
    if it == 6 { return n }
    n = n + it
  }
  999
}
fn main() { *(4000 as *Uint) = sum(); }`);
  assert.equal(b.program!.stackBytes,32768);
  run(524288);
  assert.equal(cpu.memory_read(4000),13);
  load('fn main(){ *(970000 as *Uint) = 42; }');
  run();
  assert.equal(cpu.memory_read(970000),42);
});

test('unit pointers pass through callbacks, aliases, statics and typed pointer slots', () => {
  load(`
    typealias Context = *();
    static saved: Context = 0 as *()
    fn identity<T>(arg: T): T = arg;
    fn save(p: *()) { saved = p }
    fn main() {
      let cb: (*()) -> () = save
      let value = 42
      cb(identity(&value as *()))
      let slot: **() = &saved
      let addr = *slot
      *(4000 as *Uint) = *(addr as *Uint)
      *(4004 as *Uint) = sizeOf<Context>()
      *(4008 as *Uint) = (addr == (&value as *())) as Uint
    }
  `);
  run();
  assert.deepEqual([4000,4004,4008].map(n => cpu.memory_read(n)), [42,4,1]);
});

test('unit pointers have zero stride and evaluate their operands once', () => {
  load(`
    static calls: Uint = 0
    fn index(): Uint { calls = calls + 1; 17 }
    fn makeUnit() { calls = calls + 1 }
    fn copy<T>(src: *T, dst: *T) { dst[0] = src[0] }
    fn main() {
      let unit = ()
      let p: *() = &unit
      let q = 1 as *()
      *q = *p
      p[index()] = makeUnit()
      copy(q, p)
      let read: () = q[index()]
      let same = p + index() == p && q - 3 == q && &p[9] == p
      *(4000 as *Uint) = calls
      *(4004 as *Uint) = same as Uint
      *(4008 as *Uint) = sizeOf<*()>()
      let words = 4012 as *Word
      *words = 123
      copy(words, words + 1)
    }
  `);
  run();
  assert.deepEqual([4000,4004,4008,4012,4016].map(n => cpu.memory_read(n)), [4,1,4,123,123]);
});

test('unit pointers still enforce pointee types and raw pointer bounds syntax', () => {
  for (const [stmt, message] of [
    ['*p = 0;', /Expected \(\), got Uint/],
    ['p[0] = 0;', /Expected \(\), got Uint/],
    ['let v = p[..];', /Cannot slice a raw pointer/],
    ['let q: *Uint = p;', /Expected \*Uint, got \*\(\)/],
    ['let n = 1; let q: *() = &n;', /Expected \*\(\), got \*Uint/],
    ['let q: *! = p;', /pointer target/],
    ['let n = panic();', /must hold a value/],
  ] as const) {
    const b = compile(`fn main() { let p: *() = 4000 as *(); ${stmt} }`);
    assert.match(b.error?.message ?? '', message, stmt + ' gave ' + b.error?.message);
  }
});

test('static addresses resolve across modules, fields and array-to-slice coercions', () => {
  load(`mod bank {
      static ptr: *Uint = &counter
      static counter: Uint = 20
    }
    struct State { address: *Uint }
    static state: State = State { address: &bank::counter }
    static data: &3 Byte = [10, 11, 12]
    static view: &Byte = &data
    static addr: Uint = &bank::counter as Uint
    fn main() {
      *state.address = 37
      view[1] = 42
      *(4000 as *Uint) = *bank::ptr
      *(4004 as *Uint) = data[1] as Uint
      *(4008 as *Uint) = view.size
      *(4012 as *Uint) = *(addr as *Uint)
    }`);
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a=>cpu.memory_read(a)),[37,42,3,37]);
});

test('static addresses require named storage and matching pointer types', () => {
  for (const [init, reason] of [
    ['static p: *Byte = &counter', /Expected \*Byte, got \*Uint/],
    ['static p: *Uint = &missing', /Expected a static variable/],
    ['static p: *Uint = &3', /name of a static/],
    ['static p: *Uint = &main', /Expected a static variable/],
    ['static p: Uint = counter', /cannot read another variable/],
    ['static p: Uint = *(&counter)', /Expected a constant/],
  ] as const) {
    const result = compile('static counter: Uint = 1; ' + init + '; fn main() {}');
    assert.equal(result.program, undefined);
    assert.match(result.error!.message, reason);
  }
});

test('raw and inline asm use static addresses and memory operands', () => {
  load(`static myStatic: Uint = 42
static ptr: *Uint = &myStatic

asm fn address(): *Uint {
    mov a, myStatic
    ret
}

asm fn write(value: Uint) {
    mov [myStatic], a
    ret
}

fn main() {
    assert(address() == ptr, "wrong address")
    write(7)
    let current = asm -> a { mov a, [myStatic] }
    assert(current == 7, "wrong value")
}
`);
  run();
});

test('static operands respect offsets, literal text, local labels and module paths', () => {
  load(`static x: Uint = 1
static pair: &2 Uint = [10, 20]
static target: Uint = 30
asm fn read(): Uint {
    jmp target
    mov a, 0
    TARGET: mov a, [::target]
    ret
}
fn main() {
    *(4000 as *Uint) = read()
    *(4004 as *Uint) = asm -> a { mov a, 'x' }
    *(4008 as *Uint) = asm -> a { mov a, [pair + 4] }
    *(4012 as *Uint) = asm -> a { mov a, [lib::counter] }
}`, new Map([['/lib.mbr', 'static counter: Uint = 40']]));
  run();
  assert.deepEqual([4000,4004,4008,4012].map(a => cpu.memory_read(a)), [30,120,20,40]);
  for (const op of ['jmp', 'call']) {
    const b = compile(`static x: Uint = 0
asm fn main() {
    ${op} x
    ret
}`);
    assert.match(b.error!.reason, /requires a label in the same asm body/);
  }
});

test('@deref reads and writes through a generic wrapper from a module', () => {
  load(`
    mod pointers {
      struct Ptr<T> { raw: *T }
      impl<T> Ptr<T> {
        @deref inline fn get(self): *T = self.raw
      }
    }
    use pointers::Ptr
    fn main() {
      let n: Uint = 40
      let p = Ptr { raw: &n }
      *p = *p + 2
      if &*p == &n { *(4000 as *Uint) = n }
    }`);
  run();
  assert.equal(cpu.memory_read(4000), 42);
});
