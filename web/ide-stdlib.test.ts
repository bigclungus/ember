import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { declarations } from '../deploy/stdlib.mjs';
import { searchDocs } from './ide-relay.js';
import type { StdLibrary } from './ide-stdlib.js';

test('stdlib keeps module and impl scope, generic signatures and source positions', () => {
  const items = declarations('lib.mbr', [
    'mod collections {',
    '  struct Vec<T> { elements: &T }',
    '  impl<T> Vec<T> {',
    '    /// Append one.',
    '    /// Mutates the vector.',
    '    fn push(self, x: T) {',
    '      let s = "}"; // }',
    '      let scratch = x;',
    '    }',
    '    fn size(self) = self.elements.size;',
    '  }',
    '}',
    'typealias Bytes = &Byte;',
  ].join('\n'));
  assert.deepEqual(items.map(x => x.qualified), [
    'std::collections', 'std::collections::Vec', 'std::collections::Vec::push',
    'std::collections::Vec::size', 'std::Bytes',
  ]);
  const push = items[2];
  assert.equal(push.docs, 'Append one.\nMutates the vector.');
  assert.equal(push.line, 6);
  assert.equal(push.col, 8);
  assert.equal(items[3].detail, 'fn size(self)');
  assert.equal(items[4].detail, 'typealias Bytes = &Byte');
});

test('packaged chat and the GPUI editor share the same stdlib declarations and source', async () => {
  const lib: StdLibrary = JSON.parse(await readFile('dist/ide-stdlib.json', 'utf8'));
  const parts = JSON.parse(await readFile('dist/ide-reference.json', 'utf8'));
  assert.match(lib.revision, /^[a-f0-9]{40}$/);
  for (const file of lib.files) {
    const lines = file.source.split('\n');
    for (const s of file.symbols) {
      assert.equal(lines[s.line - 1].slice(s.col - 1, s.col - 1 + s.name.length), s.name);
      assert.ok(parts.some((p: string) => p.includes(s.qualified) &&
        p.includes(file.path + ':' + s.line) && p.includes(s.detail) && p.includes(s.docs)));
    }
  }
  const alloc = lib.files.flatMap(f => f.symbols).find(s => s.aliases.includes('std::mem::alloc'));
  assert.ok(alloc?.docs);
  assert.ok(searchDocs(parts, 'std::mem::alloc', 1400).includes(alloc.detail));
});

test('stdlib docs cross ordinary comments, annotations and modifiers', () => {
  const source = [
    '/// Fruit',
    '// TODO',
    '@stinky(nested(")"), { fn hidden() {} })',
    'inline fn banana() {}',
    '/// Copies [src] to [dest].',
    '// TODO',
    'fn copySlice<T>(src: &T, dest: &T) {}',
  ].join('\n');
  const items = declarations('mem.mbr', source);
  assert.deepEqual(items.map(s => [s.name, s.line, s.col, s.docs]), [
    ['banana', 4, 11, 'Fruit'],
    ['copySlice', 7, 4, 'Copies [src] to [dest].'],
  ]);
  assert.equal(items[0].detail, 'inline fn banana()');
});

test('standalone methods index the function name under its receiver', () => {
  const items = declarations('mem.mbr', [
    'fn Word::bytes(self): &4 Byte { loop {} }',
    'fn Vec<T>::pick<U>(self, item: U) = item',
  ].join('\n'));
  assert.deepEqual(items.map(s => [s.qualified, s.col]), [
    ['std::mem::Word::bytes', 10],
    ['std::mem::Vec::pick', 12],
  ]);
});
