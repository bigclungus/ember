import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble } from './assembler.js';
import { compile } from './compiler.js';
import { instantiateCpu } from './cpu.js';
import { loadImage } from './runtime.js';
import { starter, validate, selectBoard } from './board.js';
import { example } from './hardware.js';
const cpu = await instantiateCpu(await readFile(new URL('./ember_cpu_web.wasm', import.meta.url)));
Object.defineProperty(globalThis, 'localStorage', { value: { setItem() {}, removeItem() {} } });

test('board registers have disjoint ranges and interrupt lines', () => {
  const b = starter();
  assert.equal(validate(b), b);
  b.parts[1].base = b.base + 4;
  assert.throws(() => validate(b), /overlap/);
  const c = starter();
  c.parts[2].irq = 1;
  assert.throws(() => validate(c), /IRQ/);
});
test('IRQ wrappers dispatch board input, debug peeks preserve events, resets clear hardware', () => {
  const b = starter();
  selectBoard(b);
  const result = compile(example);
  assert.ok(result.program, result.error?.message);
  loadImage(cpu, result.program, result);
  const step = (n: number) => {
    for (let i = 0; i < n; i++) assert.equal(cpu.step(), 1, 'PC ' + cpu.pc());
  };
  step(50);
  assert.equal(cpu.parked(), 1);
  cpu.board_input(b.base, 4);
  cpu.board_input(b.base, 4 | 256);
  assert.equal(cpu.memory_read(b.base), 4);
  assert.equal(cpu.memory_byte(b.base), 4);
  assert.equal(cpu.memory_read(b.base + 12), 2);
  step(300);
  assert.equal(cpu.parked(), 1);
  assert.equal(cpu.memory_read(b.base + 12), 0);
  assert.equal(cpu.memory_read(0xe1010), 65);
  assert.equal(cpu.call_depth(), 1);
  loadImage(cpu, result.program, result);
  assert.equal(cpu.memory_read(0xe1010), 0);
  assert.equal(cpu.memory_read(b.base + 8), 0);
  assert.throws(() => assemble('@io:lamp x, 100\nhalt'), /removed.*Hardware/);
  assert.match(compile('io x: Lamp; fn main(){}').error!.message, /removed.*Hardware/);
  assert.throws(() => loadImage(cpu, assemble('@conf:memory 2048, 256\nhalt')), /stack/);
  selectBoard();
});
test('board reserves heap space and unconnected slots fault', () => {
  selectBoard(starter());
  const b = compile('fn main(){ let h=heap(); *(4000 as *Uint)=(h.ptr as Uint)+h.size; }');
  assert.ok(b.program, b.error?.message);
  loadImage(cpu, b.program, b);
  let status = 1;
  for (let i = 0; i < 300 && status === 1; i++) status = cpu.step();
  assert.equal(status, 12);
  assert.equal(cpu.memory_read(4000), 0xe0000);
  for (const op of ['mov a, [0xE0100]', 'mov a, byte [0xE0000]', 'mov [0xE0000], a']) {
    loadImage(cpu, assemble(op));
    assert.equal(cpu.step(), 3, op);
  }
  selectBoard();
});
test('a remote textual include cannot install a legacy device', () => {
  const url = 'https://github.com/owner/repo.git';
  const b = compile(
    '@!repo(x, ' + url + ')\n@!include(x/driver)\nfn main(){}',
    new Map([[url + '#/driver', 'io x: Lamp;']]),
  );
  assert.match(b.error!.message, /removed.*Hardware/);
});

test('one Ember handler distinguishes INT 1 and keyboard IRQ 1 through CAUSE', () => {
  const b = starter();
  selectBoard(b);
  try {
    const result = compile(`asm fn entry() {
      @asm:push a, b, c, d, e, f
      mov a, cause
      call dispatch
      @asm:pop f, e, d, c, b, a
      iret
    }
    fn dispatch(reason: Uint) {
      *(4000 as *Uint) = reason
      if reason == 0x101 { *(4004 as *Uint) = *(0xE0000 as *Uint) }
    }
    fn main() {
      *(8 as *() -> ()) = entry
      *(0xE0008 as *Uint) = 1
      asm { int 1 }
      asm { enableint }
      loop {}
    }`);
    assert.ok(result.program, result.error?.message);
    loadImage(cpu, result.program, result);
    assert.equal(cpu.register_cause(), 0);
    for (const cause of [0x201, 0x101]) {
      if (cause === 0x101) cpu.board_input(b.base, 4);
      for (let i = 0; i < 100 && !cpu.register_cause(); i++) assert.equal(cpu.step(), 1);
      assert.equal(cpu.register_cause(), cause);
      for (let i = 0; i < 150 && cpu.register_cause(); i++) {
        assert.equal(cpu.register_cause(), cause);
        assert.equal(cpu.step(), 1);
      }
      assert.equal(cpu.register_cause(), 0);
      assert.equal(cpu.memory_read(4000), cause);
    }
    assert.equal(cpu.memory_read(4004), 4);
    assert.match(compile('fn main(){asm { mov cause, a }}').error!.message, /CAUSE is read-only/);
  } finally {
    selectBoard();
  }
});

test('starter timer keeps ticking through WFI and wakes the CPU for IRQ 3', () => {
  const p = assemble(`jmp start
@asm:data 0, 0, 0, timer
start:
  mov a, 2
  mov [0xe2108], a
  mov a, 5
  mov [0xe210c], a
  enableint
  wfi
  mov c, 42
  halt
timer:
  mov b, cause
  mov a, 1
  mov [0xe2110], a
  iret`);
  loadImage(cpu, p, undefined, starter());
  let idle = 0;
  for (let i = 0; i < 200; i++) {
    const code = cpu.step();
    if (code === 12) break;
    assert.equal(code, 1);
    if (cpu.parked() && !cpu.retired()) idle++;
  }
  assert.ok(idle > 50);
  assert.equal(cpu.register_b(), 0x103);
  assert.equal(cpu.register_c(), 42);
  assert.equal(cpu.call_depth(), 0);
});
