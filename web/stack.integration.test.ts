import { instantiateCpu } from './cpu.js';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble } from './assembler.js';
import { loadImage } from './runtime.js';

const bytes = await readFile(new URL('./ember_cpu_web.wasm', import.meta.url));
const cpu = await instantiateCpu(bytes);
function load(source: string) {
  const program = assemble(source);
  loadImage(cpu, program);
  return program;
}

test('assembled stack program executes nested calls and returns in the actual wasm', () => {
  load(`MOV A, 42
CALL first
JMP end
first: PUSH A
MOV A, 9
CALL second
POP C
RET
second: PUSH SP
POP B
RET
end: NOP`);
  assert.equal(cpu.register_sp(), 1048576);
  for (let i=0; i<12; i++) assert.equal(cpu.step(), 1, `step ${i}`);
  assert.equal(cpu.step(), 0);
  assert.equal(cpu.register_a(), 9);
  assert.equal(cpu.register_c(), 42);
  assert.equal(cpu.register_b(), 1048564);
  assert.equal(cpu.register_sp(), 1048576);
});

test('custom layouts reserve the default stack until noStack releases it', () => {
  const config = '@conf:memory 256, 32\n';
  load(config + 'push a');
  assert.equal(cpu.register_sp(), 256);
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.register_sp(), 252);
  assert.throws(() => assemble(config + '#224\nnop'), /stack/);
  assert.throws(() => assemble(config + '@io:lamp light, 224\nnop'), /stack/);
  load(config + '@conf:noStack\n@io:lamp light, 224\n#252\nnop');
  assert.equal(cpu.register_sp(), 0);
  assert.equal(cpu.memory_read(252), 1);
  load('@conf:noStack\njmp start\n@asm:data handler\nstart: int 0\nhandler: iret');
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 5);
  load('nop');
  assert.equal(cpu.register_sp(), 1048576);
});

test('stack faults, invalid return and writable PC and SP through assembler', () => {
  load('POP PC');
  const before = [cpu.pc(), cpu.register_sp(), cpu.register_s()];
  assert.equal(cpu.step(), 7);
  assert.deepEqual([cpu.pc(), cpu.register_sp(), cpu.register_s()], before);
  load('@conf:noStack\nPUSH A');
  assert.equal(cpu.register_sp(), 0);
  assert.equal(cpu.step(), 5);
  load('MOV SP, 1\nPUSH PC');
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 8);
  assert.equal(cpu.pc(), 4);
  load('MOV A, 524288\nSHL A, 1\nPUSH A\nRET');
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 9); assert.equal(cpu.register_sp(), 1048572); assert.equal(cpu.pc(), 12);
  load('MOV PC, 4\nMOV A, 9\nMOV B, 7');
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 8);
  assert.equal(cpu.step(), 1); assert.equal(cpu.register_b(), 7);
});

test('loader enforces stack device collisions before and after setup', () => {
  cpu.reset();
  assert.equal(cpu.device_add(983040, 1), 1);
  assert.equal(cpu.enable_stack(), 0);
  cpu.reset();
  assert.equal(cpu.enable_stack(), 1);
  assert.equal(cpu.device_add(1048572, 1), 0);
  assert.equal(cpu.device_add(983039, 1), 1);
  cpu.reset();
  assert.equal(cpu.register_sp(), 0);
});

test('recursive factorial returns 120 at word 1000 and balances the stack', () => {
  load(`mov a, 5
call factorial
mov b, 1000
mov [b], a
halt

factorial:
  cmp a, 1
  jle base
  push a
  sub a, 1
  call factorial
  pop b
  mul a, b
  ret
base:
  mov a, 1
  ret`);
  let status = 1;
  for (let i=0; i<100 && status===1; i++) status = cpu.step();
  assert.equal(status, 12);
  assert.equal(cpu.memory_read(1000), 120);
  assert.equal(cpu.register_sp(), 1048576);
});

test('multi-register save and restore run left to right with signed stack offsets', () => {
  load(`mov d, 10
mov e, 20
mov f, 30
@asm:push d, e, f
mov a, [sp + 8]
mov [sp + 4], f
@asm:pop f, e, d
mov b, [sp - 12]`);
  for (let i = 0; i < 12; i++) assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 0);
  assert.deepEqual([cpu.register_a(), cpu.register_b(), cpu.register_d(), cpu.register_e(), cpu.register_f()], [10,30,10,30,30]);
  assert.equal(cpu.register_sp(), 1048576);
});
