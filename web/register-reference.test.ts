import { test } from 'node:test';
import assert from 'node:assert/strict';
import { starter, size, part } from './board.js';
import { partRows, textRows } from './register-reference.js';
import { text720 } from './text720.js';
import { declaredRegisters, counterSource } from './sdk-loader.js';

test('the built-in reference covers the full register window, including custom display sizes', () => {
  for (const p of [...starter().parts, { ...part('Display', 0), x: 3, y: 2 }]) {
    const offsets = partRows(p).flatMap((r) =>
      Array.from({ length: r.count ?? 1 }, (_, i) => r.offset + 4 * i),
    );
    assert.deepEqual(
      offsets,
      Array.from({ length: size(p) / 4 }, (_, i) => 4 * i),
    );
  }
});
test('Text720 describes actual register offsets and permissions and excludes address holes', () => {
  const shown = textRows().flatMap((r) =>
    Array.from({ length: r.count ?? 1 }, (_, i) => [r.offset + 4 * i, r.access]),
  );
  assert.deepEqual(
    shown,
    Object.values(text720.registers).map((r) => [r.offset, r.access]),
  );
});
test('extract literal SDK registers, access modes and comments without running a workspace file', async () => {
  const { rows, partial } = await declaredRegisters("throw Error('never run');\n" + counterSource);
  assert.equal(partial, false);
  assert.deepEqual(
    rows.map((r) => [r.name, r.offset, r.access, r.reset]),
    [
      ['enable', 0, 'rw', 1],
      ['count', 4, 'ro', 0],
      ['pending', 8, 'w1c', 0],
    ],
  );
  assert.match(rows[2].description, /clear the pending interrupt/);
  const mixed = await declaredRegisters(
    'definePeripheral({registers:{a:ro32(BASE),b:wo32(0x0c),...others}})',
  );
  assert.equal(mixed.partial, true);
  assert.deepEqual(
    mixed.rows.map((r) => r.offset),
    [12],
  );
});
