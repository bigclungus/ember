import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble, disassemble } from './assembler.js';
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

test('WFI retires once, including when IRQ is already pending, and resumes after IRET', async () => {
  const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
  const program = assemble('jmp start\n@asm:data handler\nstart: enableint\nwfi\nmov a, 99\nhalt\nhandler: iret');
  assert.equal(program.words[3], 43);
  assert.equal(disassemble(43), 'WFI');
  assert.throws(() => assemble('WFI A'), /takes no operands/);
  assert.equal(cpu.encode(43, 1, 0), 0);
  assert.equal(cpu.valid_instruction(43 | (1 << 8)), 0);
  for (const pending of [false, true]) {
    cpu.reset();
    cpu.enable_stack();
    for (const word of program.words) assert.equal(cpu.append(word), 1);
    assert.equal(cpu.board_init(0xe0000, 50000, 0), 1);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.pc(), 12);
    if (!pending) {
      assert.equal(cpu.step(), 1);
      assert.equal(cpu.retired(), 1);
      for (let i = 0; i < 100; i++) {
        assert.equal(cpu.step(), 1);
        assert.equal(cpu.retired(), 0);
        assert.equal(cpu.parked(), 1);
        assert.equal(cpu.pc(), 16);
        assert.equal(cpu.register_a(), 0);
      }
    }
    cpu.board_lines(0, 0);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.retired(), +pending);
    assert.equal(cpu.parked(), 0);
    assert.equal(cpu.register_cause(), 0x100);
    assert.equal(cpu.call_depth(), 1);
    cpu.board_lines(256, 0);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.pc(), 16);
    assert.equal(cpu.step(), 1);
    assert.equal(cpu.register_a(), 99);
    assert.equal(cpu.step(), 12);
  }
});

test('a final WFI can still wake and reset clears the wait', async () => {
  const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
  const p = assemble('jmp start\n@asm:data handler\nhandler: iret\nstart: enableint\nwfi');
  for (const wake of [true, false]) {
    cpu.enable_stack();
    for (const word of p.words) cpu.append(word);
    cpu.board_init(0xe0000, 50000, 0);
    for (let i = 0; i < 10; i++) assert.equal(cpu.step(), 1);
    assert.equal(cpu.parked(), 1);
    if (wake) {
      cpu.board_lines(0, 0);
      assert.equal(cpu.step(), 1);
      assert.equal(cpu.pc(), 8);
      cpu.board_lines(256, 0);
      assert.equal(cpu.step(), 1);
      assert.equal(cpu.step(), 0);
    }
    cpu.reset();
    assert.equal(cpu.parked(), 0);
  }
});
