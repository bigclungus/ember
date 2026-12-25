import { instantiateCpu } from './cpu.js';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { assemble } from './assembler.js';

const bytes = await readFile(new URL('./ember_cpu_web.wasm', import.meta.url));
const cpu = await instantiateCpu(bytes);
const kinds = { lamp: 1, switch: 2, textout: 3, textin: 4 };
function load(source: string) {
  const p = assemble(source);
  cpu.reset();
  if (p.stackEnabled) assert.equal(cpu.enable_stack(), 1);
  for (const word of p.words) assert.equal(cpu.append(word), 1);
  for (const d of p.devices) {
    for (let i = 0; i < (d.width || 1); i++) assert.equal(cpu.device_add(d.address + i, kinds[d.kind]), 1);
    if (d.handler !== undefined) assert.equal(cpu.device_handler(d.address, d.handler), 1);
  }
  return p;
}
function send(address: number, char: string) {
  cpu.text_stage_clear();
  assert.equal(cpu.text_stage_push(char.charCodeAt(0)), 1);
  return cpu.text_submit(address);
}

test('fixed cells and one-character input work through assembled wasm', () => {
  load(`@io:textin keys, 30000
@io:textout screen, 30001, 3
MOV A, keys
MOV C, 30003
MOV B, byte [A]
MOV byte [C], B
MOV B, 'Z'
MOV C, screen
MOV byte [C], B`);
  assert.equal(send(30000, 'H'), 1);
  assert.equal(send(30000, 'i'), 1);
  assert.equal(cpu.memory_byte(30000), 105);
  assert.equal(cpu.memory_byte(30000), 105);
  for (let i = 0; i < 7; i++) assert.equal(cpu.step(), 1);
  assert.equal(cpu.text_byte(30001, 0), 90);
  assert.equal(cpu.text_byte(30002, 0), 0);
  assert.equal(cpu.text_byte(30003, 0), 105);
  assert.equal(cpu.text_length(30000), 0);
  cpu.reset(); assert.equal(cpu.text_length(30003), 0);
});

test('fetch failures do not consume input; wrong directions fault', () => {
  load('@io:textin keys, 5\nJMP 4\n#8\nNOP');
  assert.equal(send(5, 'x'), 1);
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 3);
  assert.equal(cpu.pc(), 4); assert.equal(cpu.text_byte(5, 0), 120);
  load('@io:textout out, 100, 2\nMOV A, out\nMOV B, byte [A]');
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 3); assert.equal(cpu.pc(), 4);
  load('@io:textin inp, 100\nMOV A, inp\nMOV B, 65\nMOV byte [A], B');
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 3);
});

test('interrupts service switch and text input, preserve return state, and stop at end', () => {
  load(`@io:switch button, 100, on_switch
@io:textin keys, 101, on_key
@conf:stack
ENABLEINT
loop: JMP loop
on_switch: MOV A, 7
IRET
on_key: MOV B, keys
MOV C, byte [B]
IRET`);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 4);
  assert.equal(cpu.device_set_switch(100, 1), 1);
  assert.equal(send(101, 'X'), 1);
  assert.equal(send(101, 'Q'), 1);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 8);
  assert.equal(cpu.step(), 1); assert.equal(cpu.register_a(), 7);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 4);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 16);
  assert.equal(cpu.step(), 1); assert.equal(cpu.step(), 1); assert.equal(cpu.register_c(), 81);
  assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 4);
  assert.equal(cpu.register_sp(), 1048576); assert.equal(cpu.step(), 1); assert.equal(cpu.pc(), 4);
  load('@io:switch x, 100, 0\n@conf:stack\nENABLEINT');
  assert.equal(cpu.step(), 1); assert.equal(cpu.device_set_switch(100, 1), 1); assert.equal(cpu.step(), 0);
});

test('assembler validates cell ranges and interrupt declarations', () => {
  for (const src of [
    '@io:textout x, 1048575, 2\nNOP', '@io:textout x, 5, 0\nNOP',
    '@io:textout x, 5, 3\n@io:lamp y, 7\nNOP', '@io:textout x, 1, 2\nNOP\nNOP',
    '@io:textout x, 983039, 2\n@conf:stack\nNOP', '@io:textin x, 100, h\nh: NOP',
    '@io:switch x, 100, 101\n@conf:stack\nNOP', '@io:lamp x, 100, 0\nNOP',
    '@asm:interrupt x, 0\nNOP', 'EI', 'DI', 'CP'
  ]) assert.throws(() => assemble(src), /Line/);
  const p = assemble('@io:textout x, 5, 2\n@io:textin y, 7, handler\n@conf:stack\nhandler: IRET');
  assert.deepEqual(p.devices, [{kind:'textout',name:'x',address:5,width:2}, {kind:'textin',name:'y',address:7,handler:0}]);
});

test('direct MOV uses mapped devices, consumes input once and respects read/write faults', () => {
  load(`@io:textin keys, 100
@io:textout screen, 101, 2
mov a, byte [keys]
mov byte [screen + 1], a
mov b, byte [keys]
mov a, byte [screen]`);
  assert.equal(send(100, 'Q'), 1);
  for (let i = 0; i < 3; i++) assert.equal(cpu.step(), 1);
  assert.equal(cpu.register_a(), 81);
  assert.equal(cpu.register_b(), 0);
  assert.equal(cpu.text_byte(102, 0), 81);
  assert.equal(cpu.step(), 3);
  assert.equal(cpu.pc(), 12);
  assert.equal(cpu.register_a(), 81);
  load('@io:switch button, 100\nmov byte [button], a');
  assert.equal(cpu.step(), 3);
  assert.equal(cpu.pc(), 0);
});

test('keyboard driver appends packed characters through an aligned end pointer', () => {
  const p = load(`@io:textin key, 1000, key_int
@io:textout display, 1001, 256
@conf:stack
enableint
entry: call print_buf
jmp entry
key_int:
  @asm:push a, b
  mov a, byte [key]
  mov b, [buf_end]
  mov byte [b], a
  add b, 1
  mov [buf_end], b
  @asm:pop b, a
  iret
print_buf:
  @asm:push a, b, c
  mov a, buf
  mov b, display
again:
  mov c, byte [a]
  mov byte [b], c
  cmp c, 0
  je done
  add a, 1
  add b, 1
  jmp again
done:
  @asm:pop c, b, a
  ret
buf_end: @asm:data buf
buf:`);
  for (const ch of 'Ember') {
    assert.equal(send(1000,ch),1);
    for (let i=0;i<160;i++) assert.equal(cpu.step(),1);
  }
  const start = p.symbols.get('BUF')!;
  assert.equal(cpu.memory_read(p.symbols.get('BUF_END')!),start+5);
  assert.equal(cpu.memory_byte(start+5),0);
  assert.equal(String.fromCharCode(...Array.from({length:5},(_,i)=>cpu.text_byte(1001+i,0))),'Ember');
});

test('software interrupts use vector words even while masked, track frames and restore PC', () => {
  load(`@conf:stack
jmp start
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
    load('@conf:stack\njmp start\n@asm:data '+vector+'\nstart: int 0\nhalt');
    assert.equal(cpu.step(),1);
    assert.equal(cpu.step(),14);
    assert.equal(cpu.pc(),8);
    assert.equal(cpu.register_sp(),1048576);
    assert.equal(cpu.call_depth(),0);
  }
  for (const bad of ['int', 'int 256', 'int -1', 'int a, b']) assert.throws(() => assemble(bad));
});
