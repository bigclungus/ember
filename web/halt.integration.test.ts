import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble } from './assembler.js';
import { instantiateCpu } from './cpu.js';

test('HALT assembles, stops WASM execution and interrupts, and reset allows a fresh run', async () => {
  const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
  const source = `jmp start
@asm:data handler
start: ENABLEINT
halt
MOV A, 99
handler: MOV B, 7
IRET`;
  const program = assemble(source);
  assert.deepEqual(program.words.slice(2, 5), [28, 31, 2 | (99 << 12)]);
  assert.throws(() => assemble('HALT A'), /takes no operands/);
  assert.equal(cpu.encode(31, 1, 0), 0);
  assert.equal(cpu.valid_instruction(31), 1);
  assert.equal(cpu.valid_instruction(31 | (1 << 8)), 0);
  cpu.reset();
  assert.equal(cpu.enable_stack(), 1);
  for (const word of program.words) assert.equal(cpu.append(word), 1);
  assert.equal(cpu.board_init(0xe0000, 50000, 0), 1);
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.step(), 12);
  assert.equal(cpu.pc(), 12);
  cpu.board_lines(0, 0);
  assert.equal(cpu.step(), 12);
  assert.equal(cpu.step(), 12);
  assert.equal(cpu.pc(), 12);
  assert.equal(cpu.register_a(), 0);
  assert.equal(cpu.register_b(), 0);
  assert.equal(cpu.register_sp(), 1048576);
  cpu.reset();
  assert.equal(cpu.append(cpu.encode(2, 0, 5)), 1);
  assert.equal(cpu.step(), 1);
  assert.equal(cpu.register_a(), 5);
});
