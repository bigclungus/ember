import test from 'node:test';
import assert from 'node:assert/strict';
import * as Y from 'yjs';
import { SharedDocument } from './share.js';
import type { Workspace } from './storage.js';

const initial: Workspace = {
  files: { 'main.mbr': '🍓hello', 'board.toml': 'clock = 27', 'lib.mbr': '' },
  entry: 'main.mbr', active: 'lib.mbr', tabs: ['lib.mbr'], dirs: ['empty'],
};

function pair() {
  const alice = new SharedDocument(bytes => bob.receive(bytes));
  const bob: SharedDocument = new SharedDocument(bytes => alice.receive(bytes));
  alice.sync(initial);
  const guest = bob.poll()!;
  assert.deepEqual({...guest.files}, initial.files);
  assert.deepEqual(guest.dirs, ['empty']);
  assert.equal(guest.active, guest.entry);
  assert.equal(alice.poll(), undefined);
  return {alice,bob,guest};
}

test('local edits between remote delivery and the UI tick merge without echo or caret drift', () => {
  const {alice,bob,guest} = pair();
  const cursor = bob.range({path:'main.mbr',start:2,end:3})!;
  alice.sync({...initial,files:{...initial.files,'main.mbr':'A🍓hello'}});
  bob.sync({...guest,files:{...guest.files,'main.mbr':'🍓helloB'}});
  const host = alice.poll()!, other = bob.poll()!;
  assert.equal(host.files['main.mbr'], 'A🍓helloB');
  assert.deepEqual(other.files, host.files);
  assert.equal(host.active, 'lib.mbr');
  assert.equal(alice.offset('main.mbr', cursor.anchor), 3);
  assert.equal(alice.offset('main.mbr', cursor.head), 4);
  bob.sync(other);
  assert.equal(alice.poll(), undefined);
  assert.equal(bob.history('main.mbr',false),true);
  assert.equal(bob.poll()!.files['main.mbr'], 'A🍓hello');
  assert.equal(alice.poll()!.files['main.mbr'], 'A🍓hello');
});

test('renames retain the same document through concurrent typing, and track the open tab', () => {
  const {alice,bob,guest} = pair();
  const {'main.mbr':text,...files} = initial.files;
  alice.sync({...initial,files:{...files,'renamed.mbr':text},entry:'renamed.mbr'});
  bob.sync({...guest,files:{...guest.files,'main.mbr':'🍓helloB'}});
  const moved = bob.poll()!;
  assert.equal(moved.active,'renamed.mbr');
  assert.equal(moved.files['renamed.mbr'],'🍓helloB');
  assert.deepEqual(moved.files,alice.poll()!.files);
});

test('share accepts native Yjs paths and metadata, rejects invalid files, and never echoes inbound changes', () => {
  const remote = new Y.Doc();
  remote.getMap('project').set('entry','/a.mbr');
  remote.getMap('project').set('board','clock = 99');
  const id = 'f'.repeat(24);
  remote.getMap('paths').set('/a.mbr',id);
  remote.getText(id).insert(0,'fn main() {}');
  const guest = new SharedDocument(() => assert.fail('unexpected write'));
  guest.receive(Y.encodeStateAsUpdate(remote));
  const state = guest.poll()!;
  assert.equal(state.entry,'a.mbr');
  assert.equal(state.files['board.toml'],'clock = 99');
  guest.sync(state);
  guest.receive(Y.encodeStateAsUpdate(remote));
  assert.equal(guest.poll(),undefined);
  remote.getMap('paths').set('/../escape.mbr','a'.repeat(24));
  guest.receive(Y.encodeStateAsUpdate(remote));
  assert.throws(() => guest.poll(), /Invalid workspace path/);
});
