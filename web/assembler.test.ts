import { test } from 'node:test';
import assert from 'node:assert/strict';
import { assemble, type LineAddresses } from './assembler.js';
import type { Cpu } from './cpu.js';
const encode: Cpu['encode'] = (op, dst, operand, offset = 0) =>
  (op | (dst << 8) | (operand << ([9,10,11,15,20,32,33,34,35].includes(op) ? 8 : 12)) | (offset << 16)) >>> 0;
const parse = (source: string, addresses: LineAddresses = []) => assemble(source, encode, addresses).words;

test('numeric literals and address forms, with bounds', () => {
  assert.deepEqual(parse('#0B10\n@asm:data 0XfF\nmov a, 0b0011\njmp 0x10'), [0, 0, 255, 2 | (3 << 12), 9 | (16 << 8)]);
  assert.deepEqual(parse('@asm:data 0xffffffff, 0B101, 123'), [0xffffffff, 5, 123]);
  assert.deepEqual(parse('@asm:address 2\nnop'), [0, 0, 1]);
  for (const s of ['@asm:data 0b102', '@asm:data 0x', '@asm:data 4294967296', 'mov a, 0x400000', '#0x8000', 'jmp 32768', '#target', '# 4', '@asm:address target', 'word 123']) assert.throws(() => parse(s), /Line 1/);
});

test('labels, aliases and case insensitive references', () => {
  assert.deepEqual(parse('jo end\njo 0x7\nend: nop'), [15 | (2 << 8), 15 | (7 << 8), 1]);
  assert.deepEqual(parse('mov a, data\ndata:'), [2 | (1 << 12)]);
  assert.deepEqual(parse('jmp End\nloop: and a, b\njne LOOP\n#0x8\nend: xor b, c\nje loop'), [9 | 8 << 8, 12 | 1 << 12, 11 | 1 << 8, 0, 0, 0, 0, 0, 14 | 1 << 8 | 2 << 12, 10 | 1 << 8]);
  assert.throws(() => parse('x: nop\nX: nop'), /Line 2: duplicate label/i);
  assert.throws(() => parse('jmp missing'), /Line 1: unknown label/i);
  assert.throws(() => parse('#2\nnop\n#1'), /Line 3/);
  assert.throws(() => parse('mov a, "data"\ndata:'), /Line 1:/);
});

test('data strings and characters expand with quote-aware commas and comments', () => {
  const addresses: LineAddresses = [];
  assert.deepEqual(parse('@asm:data "a, b; c", \'"\', ";", \'\\\', end ; ignored\nend: mov a, \';\'', addresses), [97,44,32,98,59,32,99,34,59,92,11, 2 | (59 << 12)]);
  assert.deepEqual(addresses[0], {start: 0, end: 10});
  assert.deepEqual(addresses[1], {start: 11, end: 11});
  for (const s of ['@asm:data ""', '@asm:data "é"', "@asm:data 'ab'", "@asm:data ''", '@asm:data "unterminated', '@asm:data 1,,2', 'mov a, "a"', '@asm:data', "@asm:data 'é'"]) assert.throws(() => parse(s), /Line 1/);
});

test('NUL and newline escapes work in data, immediates and jump targets', () => {
  const addresses: LineAddresses = [];
  const source = [
    String.raw`@asm:data "a\0,\n;z", '\0', '\n', "\t", '\' ; comment`,
    String.raw`mov a, '\0'`,
    String.raw`mov b, '\n'`,
    String.raw`jmp '\n'`,
    'end: nop',
    '@asm:data end',
  ].join('\n');
  assert.deepEqual(parse(source, addresses), [97, 0, 44, 10, 59, 122, 0, 10, 92, 116, 92, 2, 2 | (1 << 8) | (10 << 12), 9 | (10 << 8), 1, 14]);
  assert.deepEqual(addresses[0], { start: 0, end: 10 });
  assert.deepEqual(addresses[1], { start: 11, end: 11 });
  assert.deepEqual(addresses[4], { start: 14, end: 14 });
  for (const bad of [String.raw`@asm:data '\t'`, String.raw`@asm:data '\nX'`, String.raw`@asm:data "é\n"`, String.raw`mov a, "\n"`]) {
    assert.throws(() => parse(bad), /Line 1/);
  }
  assert.equal(parse(String.raw`@asm:data "\\n"`).length, 2); // literal backslash, then newline
});

test('device definitions, forward aliases, cycles, collisions and limits', () => {
  const program = '@io:lamp Lamp_1, home\n@io:switch button, 0x7fff\nMOV a, lAMp_1\n@asm:address 50\nhome:';
  const result = assemble(program, encode);
  assert.deepEqual(result.words, [2 | (50 << 12)]);
  assert.deepEqual(result.devices, [{kind:'lamp', name:'Lamp_1', address:50}, {kind:'switch', name:'button', address:32767}]);
  for (const s of [
    '@io:lamp x, x', '@io:lamp x, y\n@io:switch y, x', '@io:lamp x, missing',
    '@io:lamp x, 4\n@io:switch y, 4', '@io:lamp x, 0\nnop', '@io:lamp x, 2\n@asm:data "abc"',
    '@io:lamp x, 3\nX: nop', 'nop\n@io:switch x, 5', '@io:lamp x, #5', '@io:lamp 1x, 5', '@io:lamp x, 32768'
  ]) assert.throws(() => assemble(s, encode), /Line/);
  assert.doesNotThrow(() => assemble('@io:lamp x, 3\n#4\nnop', encode));
});

test('multiword end of memory and address gutter', () => {
  const addresses: LineAddresses = [];
  assert.equal(parse('#32766\n@asm:data "ab"', addresses).length, 32768);
  assert.deepEqual(addresses[1], {start:32766, end:32767});
  assert.throws(() => parse('#32767\n@asm:data "ab"'), /Line 2/);
});

test('stack placement, collisions and operand forms', () => {
  const result = assemble('@io:lamp light, 31743\n@conf:stack\nPUSH SP\nPOP PC\nCALL end\nRET\nend: MOV SP, 32768', encode);
  assert.equal(result.stackEnabled, true);
  assert.equal(result.words.length, 5);
  assert.deepEqual(result.devices, [{kind:'lamp', name:'light', address:31743}]);
  assert.equal(assemble('nop', encode).stackEnabled, false);
  for (const source of ['@conf:stack 1', '@conf:stack\n@conf:stack', 'x:\n@conf:stack', '@asm:address 0\n@conf:stack', '@conf:stack\n@io:lamp x, 1', '@io:lamp x, 31744\n@conf:stack', '@conf:stack\n#31744\nnop', '@conf:stack\n#31743\n@asm:data 1,2', '@conf:stack\n#31744\nx:', 'push', 'pop a,b', 'ret a', 'call 32768']) assert.throws(() => assemble(source, encode), /Line/);
  assert.equal(assemble('@conf:stack\n#31743\nnop', encode).words.length, 31744);
  assert.equal(assemble('#32767\nnop', encode).words.length, 32768);
});

test('nested textual defines respect quotes, comments, bare labels, commas and use sites', () => {
  const src = `@pp:define port, %base + 1
@pp:define base, 4000
@pp:define pair, %port, %BASE
@io:textout screen, %port, 1 + 2
@conf:stack
base: @asm:data %pair, base, "%port", '%', ';' ; %missing
@pp:define regs, a, b
@asm:push %regs
@asm:pop b, a`;
  const addresses: LineAddresses = [];
  const result = assemble(src, encode, addresses);
  assert.deepEqual(result.devices, [{kind:'textout', name:'screen', address:4001, width:3}]);
  assert.deepEqual(result.words.slice(0, 10), [4001,4000,0,37,112,111,114,116,37,59]);
  assert.deepEqual(result.words.slice(10), parse('push a\npush b\npop b\npop a'));
  assert.deepEqual(addresses[7], {start:10, end:11});
  assert.deepEqual(addresses[8], {start:12, end:13});
  for (const bad of [
    '@pp:define size, %size', '@pp:define x, %y\n@pp:define y, %x',
    '@pp:define x, 1\n@pp:define X, 2', '@pp:define missing,',
    'mov a, %missing', '@pp:define size, 2\nmov a, %size_more',
  ]) assert.throws(() => parse(bad), /Line/);
});

test('label arithmetic uses expanded widths and detects layout and device conflicts', () => {
  const src = `@io:lamp lamp, after + 10
@conf:stack
first: @asm:push a, d, f
@asm:pop f, d, a
@asm:data after - first + 1, lamp - after, '+' + 1, '-' - 1
after: jmp first + 3
@asm:address after + 3
@asm:data first + 0x10 - 0b10`;
  const p = assemble(src, encode);
  assert.equal(p.devices[0].address, 20);
  assert.deepEqual(p.words.slice(6), [11,10,44,44,9 | (3 << 8),0,0,14]);
  assert.deepEqual(parse('#1 + 2\nnop'), [0,0,0,1]);
  for (const bad of [
    '@asm:address future\nfuture: nop', '@asm:data 0 - 1', 'mov a, 2 +',
    'jmp 32767 + 1', 'mov a, 1 2', 'mov a, 1 - -1', '@asm:data 2*2',
    '@io:lamp x, y + 1\n@io:lamp y, x - 1', '@io:lamp x, 1\n@asm:push a,b',
    '@conf:stack\n#31743\n@asm:pop a,b', '@asm:push', '@asm:pop a, 1',
    'push a,b', 'pop a,b', 'movi a, 0', 'load a, b', 'store a, b', '@asm:stack',
    'addi a, 1', 'mov [a], [b]', 'mov [a], 1', 'mov a, [b+c]', 'mov a, b + 1',
    'mov a, 1048576', 'mov a, [b + 20012312371289]', 'mov [sp - 32769], a',
    'mov a, [b + 32768]', 'mov a, [b +]', 'mov a, 0 - 1',
  ]) assert.throws(() => parse(bad), /Line/, bad);
});
