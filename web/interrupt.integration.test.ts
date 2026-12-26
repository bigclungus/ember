import { instantiateCpu } from './cpu.js';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble } from './assembler.js';

const bytes = await readFile(new URL('./ember_cpu_web.wasm', import.meta.url));
const cpu = await instantiateCpu(bytes);
function load(source: string) {
  const p = assemble(source);
  cpu.reset();
  if (p.stackEnabled) assert.equal(cpu.enable_stack(), 1);
  for (const word of p.words) assert.equal(cpu.append(word), 1);
  return p;
}
test('software interrupts use vector words even while masked, track frames and restore PC', () => {
  load(`jmp start
@asm:data handler
start: mov a, 41
int 0
halt
handler: add a, 1
iret`);
  for(let i = 0; i < 3; ++i) assert.equal(cpu.step(), 1);
  assert.equal(cpu.pc(),20);
  assert.equal(cpu.call_depth(),1);
  assert.equal(cpu.register_sp(),1048568);
  assert.equal(cpu.memory_read(1048572),16);
  assert.equal(cpu.step(),1);
  assert.equal(cpu.step(),1);
  assert.equal(cpu.pc(),16);
  assert.equal(cpu.call_depth(),0);
  assert.equal(cpu.register_a(),42);
  assert.equal(cpu.step(),12);
  for(const vector of ['0', '3', '128']) {
    load('jmp start\n@asm:data '+vector+'\nstart: int 0\nhalt');
    assert.equal(cpu.step(),1);
    assert.equal(cpu.step(),14);
    assert.equal(cpu.pc(),8);
    assert.equal(cpu.register_sp(),1048576);
    assert.equal(cpu.call_depth(),0);
  }
  for (const bad of ['int', 'int 256', 'int -1', 'int a, b']) assert.throws(() => assemble(bad));
});
