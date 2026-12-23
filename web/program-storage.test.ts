import { test } from 'node:test';
import assert from 'node:assert/strict';
import { programStorage, readSetting } from './program-storage.js';

test('draft and four slots persist independently, including an empty program', () => {
  const map = new Map<string, string>();
  const storage: Pick<Storage, "getItem" | "setItem"> = { getItem: key => map.get(key) ?? null, setItem: (key, value) => map.set(key, value) };
  const a = programStorage(storage);
  a.saveDraft('working');
  for (let i = 1; i <= 4; i++) a.save(i, `program ${i}`);
  a.save(2, '');
  const b = programStorage(storage);
  assert.equal(b.draft(), 'working');
  assert.deepEqual([1, 2, 3, 4].map(i => b.read(i)), ['program 1', '', 'program 3', 'program 4']);
  assert.throws(() => b.save(5, 'extra'), RangeError);
  assert.throws(() => b.read(0), RangeError);
});

test('Ember recovers old drafts, slots and preferences without overwriting newer choices', () => {
  const data = new Map([
    ['toy-cpu.program.draft','mov a, 10'], ['toy-cpu.program.2','halt'],
    ['toy-cpu.source','fn main() {}'], ['toy-cpu.gutter','instructions'],
    ['toy-cpu.stack.rows','12'], ['ember.stack.rows','6'],
  ]);
  const storage = {getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => { data.set(key,value); }};
  const asm = programStorage(storage);
  assert.equal(asm.draft(),'mov a, 10');
  assert.equal(data.get('ember.program.draft'),'mov a, 10');
  assert.equal(asm.read(2),'halt');
  assert.equal(readSetting(storage,'source'),'fn main() {}');
  assert.equal(readSetting(storage,'stack.rows'),'6');
  asm.saveDraft('');
  assert.equal(asm.draft(),'');
  assert.equal(data.get('toy-cpu.program.draft'),'mov a, 10');
  assert.equal(readSetting({...storage, setItem() { throw new Error('full'); }},'gutter'),'instructions');
});
