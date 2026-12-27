import {test} from 'node:test';
import assert from 'node:assert/strict';
import {compile, projectInput} from './compiler.js';
import {Op, request} from './toolchain.js';
import type {TestReport} from './test-worker.js';

test('local library tests use workspace sources and point to the failed assertion', () => {
  const files = new Map([
    ['/demo/vector.mbr', `fn first<T>(items: &T): T = items[0]
@test fn readsFirst() {
  let values = [9, 0]
  assert(first(values[..]) == 9, "expected the first element")
}
@test fn fails() { assert(false, "bad element") }`],
    ['/vector.mbr', 'unexpected'],
  ]);
  const {input, library} = projectInput('mod vector', files, '/demo/lib.ember');
  const report = request<TestReport>(Op.Test, JSON.stringify(input), Number(!!library));
  assert.deepEqual(report.diagnostics, []);
  assert.deepEqual(report.cases.map(c => c.name), ['vector::readsFirst', 'vector::fails']);
  assert.ok(!report.cases[0].failure);
  const failure = report.cases[1].failure!;
  assert.equal(failure.file,'/vector.mbr');
  assert.equal(failure.at.line,6);
  assert.match(failure.reason,/bad element/);
});

test('assert also works outside tests and accepts runtime Char slices', () => {
  const b = compile('fn main() { assert(3 > 2, "ordered") }');
  assert.ok(b.program, b.error?.message);
  assert.deepEqual([...b.faults.values()], ['Panic: ordered']);
  assert.ok(compile('fn main() { let text="hi"; assert(true,text) }').program);
  assert.match(compile('fn main() { assert(true, 42) }').error!.message,/&Char/);
});

test('a parked unit test reports that no board can wake it', () => {
  const {input} = projectInput('@test fn wait() { asm { enableint }; asm { wfi } }', new Map(), '/lib.mbr');
  const report = request<TestReport>(Op.Test, JSON.stringify(input), 1);
  assert.deepEqual(report.diagnostics, []);
  assert.match(report.cases[0].failure!.reason, /WFI cannot wake/);
});
