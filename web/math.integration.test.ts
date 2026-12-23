import { instantiateCpu } from './cpu.js';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble, disassemble } from './assembler.js';

const bytes = await readFile(new URL('./ember_cpu_web.wasm', import.meta.url));
const cpu = await instantiateCpu(bytes);
function load(source: string) {
  const { words } = assemble(source, cpu.encode);
  cpu.reset();
  for (const word of words) assert.equal(cpu.append(word), 1);
}
const state = () => [cpu.register_s(), cpu.register_a(), cpu.register_b(), cpu.register_c(), cpu.pc(), cpu.register_sp()].map(n => n >>> 0);

test('new instructions assemble and encode every register pair, reject invalid syntax', () => {
  for (const [name, opcode] of Object.entries({MUL:22, DIV:23, SHL:24, SHR:25, ROL:26, ROR:27})) {
    for (const [i, dst] of ['A','B','C','S','PC','SP','D','E','F'].entries()) {
      for (const [j, src] of ['A','B','C','S','PC','SP','D','E','F'].entries()) {
        const word = assemble(`${name.toLowerCase()} ${dst}, ${src}`, cpu.encode).words[0];
        assert.equal(word & 255, opcode);
        assert.equal(word, cpu.encode(opcode, i, j) >>> 0);
        assert.equal(cpu.valid_instruction(word), 1);
        assert.equal(cpu.valid_instruction(word | (1 << 16)), 0);
      }
    }
    for (const syntax of [name, `${name} A`, `${name} A, 1048576`, `${name} A, B, C`]) assert.throws(() => assemble(syntax, cpu.encode), /Line 1/);
  }
});

test('assembled program exercises all new operations in WASM', () => {
  load('MOV A, 21\nMOV B, 4\nMUL A, B\nDIV A, B\nMOV B, 1\nSHL A, B\nSHR A, B\nROL A, B\nROR A, B');
  for (let i = 0; i < 9; i++) assert.equal(cpu.step(), 1);
  assert.deepEqual(state(), [0, 21, 1, 0, 36, 0]);
  assert.equal(cpu.step(), 0);
});

test('overflow advances and can branch, zero division stops without mutation', () => {
  load('MOV A, 0x80000\nMOV B, 8192\nMUL A, B\nJO target\nMOV C, 1\ntarget: DIV A, C');
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 1);
  assert.deepEqual(state(), [2, 0, 8192, 0, 12, 0]);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 20);
  const before = state();
  assert.equal(cpu.step(), 10);
  assert.deepEqual(state(), before);
});

test('32-bit shift and rotate counts 0, 31, 32, 33 and huge', () => {
  for (const [count, left, right, rol, ror] of [
    [0, 0x80000001, 0x80000001, 0x80000001, 0x80000001],
    [31, 0x80000000, 1, 0xc0000000, 3],
    [32, 0, 0, 0x80000001, 0x80000001],
    [33, 0, 0, 3, 0xc0000000],
    [0xffffffff, 0, 0, 0xc0000000, 3],
  ]) {
    for (const [op, expected] of [['SHL', left], ['SHR', right], ['ROL', rol], ['ROR', ror]] as const) {
      load(`MOV C, value\nMOV A, [C]\nMOV C, count\nMOV B, [C]\n${op} A, B\nJMP end\nvalue: @asm:data 0x80000001\ncount: @asm:data ${count}\nend: NOP`);
      for (let i = 0; i < 5; i++) assert.equal(cpu.step(), 1);
      assert.equal(cpu.register_a() >>> 0, expected >>> 0, `${op} ${count}`);
    }
  }
});

test('every operand form round trips through the WASM decoder and the inspector', () => {
  const forms = ['MOV A, byte [131071]', 'MOV byte [B - 1], C', 'MOV byte [512], B', 'MOV E, byte [D + 1]', 'MOV F, [0]', 'MOV [131068], SP', 'MOV A, [B]', 'MOV [F - 32768], D', 'MOV E, [SP + 32767]', 'PUSH F', 'POP SP', 'HALT'];
  for (const op of ['MOV','ADD','SUB','MUL','DIV','AND','OR','XOR','SHL','SHR','ROL','ROR','CMP']) {
    forms.push(`${op} F, 1048575`, `${op} F, E`);
  }
  for (const op of ['JMP','JO','JE','JNE','JLT','JGT','JLE','JGE','CALL']) forms.push(`${op} 131068`);
  const { words } = assemble(forms.join('\n'), cpu.encode);
  assert.deepEqual(words.map(w => disassemble(w, cpu.valid_instruction)), forms);
  for (const offset of [32768, -32769]) assert.equal(cpu.encode(6, 0, 1, offset), 0);
  assert.equal(cpu.encode(4, 0, 1, 1), 0);
  assert.equal(cpu.encode(2, 0, 1048576), 0);
  assert.equal(cpu.valid_instruction(0x83), 0);
});

test('unsigned branches include equality and preserve interrupt and overflow flags', () => {
  for (const [x, y] of [[2, 3], [3, 3], [4, 3], [0xffffffff, 1]]) {
    for (const [op, take] of Object.entries({ JLT:x<y, JGT:x>y, JLE:x<=y, JGE:x>=y, JE:x===y, JNE:x!==y })) {
      load(`mov f, data\nmov d, [f]\nmov s, 6\ncmp d, ${y}\n${op} target\nhalt\ntarget: halt\ndata: @asm:data ${x}`);
      for (let i=0; i<5; i++) assert.equal(cpu.step(), 1);
      assert.equal(cpu.pc(), take ? 24 : 20, `${x} ${op} ${y}`);
      assert.equal(cpu.register_s(), 6 | (x < y ? 8 : x === y ? 1 : 0));
    }
  }
});

test('immediate operations wrap, shifts and rotates agree with register forms, zero division faults', () => {
  load(`mov d, 0
sub d, 1
add d, 2
mul d, 100
div d, 4
and d, 15
or d, 2
xor d, 1
shl d, 2
shr d, 1
ror d, 4
rol d, 4
div d, 0`);
  for (const expected of [0, 0xffffffff, 1, 100, 25, 9, 11, 10, 40, 20, 0x40000001, 20]) {
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.register_d() >>> 0, expected);
  }
  assert.equal(cpu.step(), 10);
  assert.equal(cpu.pc(), 48);
});

test('effective addresses reject out-of-range cells without wrapping or mutating state', () => {
  for (const [init, bad] of [['mov e, 0', 'mov f, [e - 1]'], ['mov e, 131071', 'mov [e + 1], f'], ['sub e, 1', 'mov [e + 1], f']]) {
    load(init + '\n' + bad);
    const before = cpu.memory_read(0);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.step(), 3);
    assert.equal(cpu.pc(), 4);
    assert.equal(cpu.memory_read(0), before);
  }
});

test('direct MOV resolves labels, expressions and absolute addresses in one word', () => {
  const source = `@pp:define last, 0x1fffc
mov b, table_1
mov a, [ table_1 ]
mov [table_1 + 4], a
mov f, [TABLE_1+4]
mov [%last], f
mov d, [131068]
halt
table_1: @asm:data 42, 0`;
  const { words } = assemble(source, cpu.encode);
  assert.equal(words.length, 9);
  assert.deepEqual(words.slice(0, 6).map(word => disassemble(word, cpu.valid_instruction)),
    ['MOV B, 28', 'MOV A, [28]', 'MOV [32], A', 'MOV F, [32]', 'MOV [131068], F', 'MOV D, [131068]']);
  load(source);
  for (let i = 0; i < 6; i++) assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 12);
  assert.equal(cpu.register_b(), 28);
  assert.equal(cpu.register_a(), 42);
  assert.equal(cpu.register_d(), 42);
  assert.equal(cpu.memory_read(32), 42);
  assert.equal(cpu.memory_read(131068), 42);
});

test('direct MOV checks operands and bounds before encoding', () => {
  for (const form of ['mov a, []', 'mov [131072], a', 'mov a, [-1]', 'mov a, [missing]',
    'mov a, [100', 'mov [3], 4', 'mov [1], [2]', 'mov a, [1 + b]', 'mov a, [0x1ffff + 1]']) {
    assert.throws(() => assemble(form, cpu.encode), /Line 1/, form);
  }
  for (const opcode of [36, 37, 40, 41]) {
    assert.equal(cpu.encode(opcode, 0, 131072), 0);
    assert.equal(cpu.encode(opcode, 0, 10, 1), 0);
    assert.equal(cpu.valid_instruction(opcode | (1 << 29)), 0);
  }
});

test('packed directives and byte MOV preserve neighboring lanes and truncate writes', () => {
  load(`mov a, [data]
mov b, data
mov c, byte [b + 3]
mov d, 511
mov byte [data + 2], d
mov byte [b + 1], c
mov f, [data]
halt
data: @asm:byte 0x11
@asm:byte 0x22, 0x33, 0xee`);
  for(let i=0;i<7;i++) assert.equal(cpu.step(),1);
  assert.equal(cpu.register_a()>>>0,0xee332211);
  assert.equal(cpu.register_c(),0xee);
  assert.equal(cpu.register_f()>>>0,0xeeffee11);
  assert.equal(cpu.memory_byte(35),238);
  assert.equal(cpu.take_write(),33);
  assert.equal(cpu.take_write(),34);
  assert.equal(cpu.take_write(),-1);
  for(const source of ['@asm:byte 256','@asm:byte 1\nnop','#3\n@asm:data 1','jmp 3'])
    assert.throws(()=>assemble(source,cpu.encode),/Line/);
  assert.deepEqual(assemble('@asm:byte "abc", 0',cpu.encode).words,[0x636261]);
});

test('misaligned word accesses and fetches trap without committing', () => {
  for (const op of ['mov [1001], a','mov b, [1001]','mov [a + 1], b','mov b, [a + 1]']) {
    load('mov a, 1000\n'+op+'\n#1000\n@asm:data 123, 456');
    assert.equal(cpu.step(),1);
    const before=state();
    assert.equal(cpu.step(),13);
    assert.deepEqual(state(),before);
    assert.deepEqual([cpu.memory_read(1000),cpu.memory_read(1004),cpu.take_write()],[123,456,-1]);
  }
  load('mov pc, 1\nnop');
  assert.equal(cpu.step(),1);
  assert.equal(cpu.step(),13);
  assert.equal(cpu.pc(),5);
});
