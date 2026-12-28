import { test } from 'node:test';
import { inspectValue } from './runtime.js';
import assert from 'node:assert/strict';
import { evaluate, describe } from './value.js';
import { cpuExports } from './cpu.js';
import { instance } from './toolchain.js';

test('inspect a constructor from a dependency, including its pointer and slice layout',()=>{
  const lib = 'https://github.com/owner/lib.git';
  const main = '@!repo(dep, '+lib+')\n@!include(dep/std/string)\nfn main(){loop {}}';
  const files = new Map([[lib+'#/std/string', `struct String { chars:&Char, ptr:*Char, len:Uint }
    fn String::new(s:&Char): Self { Self { chars:s, ptr:s.ptr, len:s.size } }`]]);
  const v = evaluate(main,files,'String::new("abcd")');
  const fields = describe(v,v.type,v.address).shape!.fields;
  assert.equal(v.type.bytes,16);
  assert.deepEqual(fields.map(f=>[f.name,f.offset]),[['chars',0],['ptr',8],['len',12]]);
  const [s,p,n] = fields.map(f=>describe(v,f.type,v.address+f.offset));
  assert.equal(n.text,'4');
  assert.equal(s.size,4);
  assert.equal(s.base,p.target);
  assert.match(s.text!,/"abcd"/);
  assert.equal(describe(v,fields[1].type.element!,p.target!).text,"'a' (97)");
});

test('value CPU has its own memory and fresh initialized statics, even without main',()=>{
  const program='static count: Uint = 40; fn next(): Uint { count=count+1; *(24000 as *Uint)=count; count }';
  const live = cpuExports(instance);
  const before = [live.pc(),live.register_sp(),live.memory_read(24000)];
  for (let i=0;i<2;i++) {
    const v = evaluate(program,new Map(),'next()');
    assert.equal(v.cpu.memory_read(v.address),41);
    assert.equal(v.cpu.memory_read(24000),41);
    assert.deepEqual([live.pc(),live.register_sp(),live.memory_read(24000)],before);
  }
});

test('inspect nested generic structs, enum variants, invalid pointers and arrays',()=>{
  const main='enum Maybe { None, Some(Uint) } struct Box<T> { item:T }';
  const v = evaluate(main,new Map(),'Box<Maybe> { item: Maybe::Some(19) }');
  const item = v.type.shapes[0].fields[0];
  const shape = describe(v,item.type,v.address+item.offset).shape!;
  assert.equal(shape.name,'Some');
  const field = shape.fields[0];
  assert.equal(describe(v,field.type,v.address+field.offset).text,'19');
  assert.match(describe(v,field.type,101).error!,/Unaligned/);
  assert.match(describe(v,field.type,1048576).error!,/Outside/);
  const a = evaluate('',new Map(),"['a', 'b']");
  assert.match(describe(a,a.type,a.address).text!,/"ab"/);
});

test('inspection checks a single expression and stops on runtime errors and loops',()=>{
  const main='fn forever(): Uint { loop {} } fn fail(): Uint { panic("oops") }';
  for (const [expr, expected] of [
    ['1; 2', /single expression/], ['unknown', /<value>.*Line 1.*Unknown variable/],
    ['1 / 0',/Division by zero/], ['forever()',/100,000 instructions/], ['fail()',/oops/],
    ['panic()',/returns a value/]
  ] as const) assert.throws(()=>evaluate(main,new Map(),expr),expected);
});

test('unit expressions inspect as () with no backing bytes', () => {
  const v = evaluate('', new Map(), '()');
  assert.equal(v.type.bytes, 0);
  assert.equal(describe(v, v.type, v.address).text, '()');
});

test('unit pointers expand to unit without reading the target address', () => {
  const v = evaluate('',new Map(),'0xffffffff as *()');
  const p = describe(v,v.type,v.address);
  assert.equal(p.target,0xffffffff);
  assert.equal(describe(v,v.type.element!,p.target!).text,'()');
});

test('inspect raw words as eight hex digits', () => {
  for (const expected of ['0x00000041', '0xF0AB0001']) {
    const v = evaluate('', new Map(), expected + ' as Word');
    assert.equal(v.type.bytes, 4);
    assert.equal(describe(v, v.type, v.address).text, expected);
  }
});

test('a parked value expression reports that no board can wake it', () => {
  const main = 'fn wait(): Uint { asm { enableint }; asm { wfi }; 1 }';
  assert.throws(() => evaluate(main, new Map(), 'wait()'), /WFI cannot wake/);
});

test('inspect reserved representations and byte-packed enum payloads', () => {
  const src = `enum Maybe<T> { None, Some(T) }
@invalid(Self { t: 0 as *T })
struct NotNullPtr<T> { t: *T }`;
  const ptr = evaluate(src, new Map(), 'Maybe::Some(NotNullPtr<Uint> { t: 4096 as *Uint })');
  const payload = describe(ptr, ptr.type, ptr.address);
  assert.equal(ptr.type.bytes, 4);
  assert.equal(payload.text, 'Some');
  assert.equal(payload.shape!.fields[0].offset, 0);
  const flags = evaluate(src, new Map(), '[Maybe<Bool>::None, Maybe::Some(true), Maybe::Some(false)]');
  const element = flags.type.element!;
  assert.equal(flags.type.bytes, 3);
  assert.equal(inspectValue(flags.cpu, flags.build, element, flags.address + 1), "Some(true)");
  assert.deepEqual([0, 1, 2].map(i => describe(flags, element, flags.address + i).text),
    ['None', 'Some', 'Some']);
  assert.deepEqual([0, 1, 2].map(i => flags.cpu.memory_byte(flags.address+i)), [2, 1, 0]);
});
