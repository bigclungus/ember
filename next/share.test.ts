import test from 'node:test';
import assert from 'node:assert/strict';
import * as Y from 'yjs';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';
import { signal } from '../deploy/rooms.mjs';
import { Session, SharedDocument } from './share.js';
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

test('room loss preserves concurrent edits, presence and undo until an explicit stop', async t => {
  // Node has no WebRTC here. Exercise both Yjs sessions over the real HTTP
  // relay, with only the page globals and the outage supplied by the test.
  const server = createServer(signal).listen(0,'127.0.0.1');
  await once(server,'listening');
  const addr = server.address();
  assert.ok(addr && typeof addr !== 'string');
  const url = new URL('http://127.0.0.1:'+addr.port+'/signal');
  const page = {location:url, window:globalThis, document:{hidden:false}};
  for (const [k,value] of Object.entries(page)) Object.defineProperty(globalThis,k,{value,configurable:true});
  const request = globalThis.fetch;
  const members = new Map<string, string>();
  let down = false;
  t.mock.method(globalThis,'fetch',async (_:URL, init:RequestInit) => {
    const body = JSON.parse(String(init.body));
    if (down) return Response.json({}, {status:404});
    if (body.op === 'create' || body.op === 'join')
      members.set(body.id,JSON.stringify({...body,op:'leave'}));
    return request(url,init);
  });
  const noop = () => {};
  const secret = 'a1'.repeat(32);
  const host = new Session(true,secret,'Host',noop,noop,initial);
  let guest: Session | undefined;
  t.after(() => {
    guest?.end();
    host.end();
    server.close();
    server.closeAllConnections();
    for (const k of Object.keys(page)) Reflect.deleteProperty(globalThis,k);
  });
  async function until(condition:()=>boolean) {
    const limit = Date.now()+15_000;
    while (!condition()) {
      assert.ok(Date.now()<limit,'Timed out waiting for '+condition);
      host.shared.poll();
      if (guest?.shared.poll()) guest.announce();
      await wait(20);
    }
  }
  await until(()=>host.status==='');
  const peer = guest = new Session(false,secret,'Guest',noop,noop);
  await until(()=>!!peer.shared.state && peer.peers.size===1 && host.peers.size===1);
  down = true;
  // Evict both leases and wake outstanding long polls, then lose the room.
  for (const body of members.values()) await request(url,{method:'POST',headers:{'content-type':'application/json'},body});
  await until(()=>host.status==='Reconnecting…' && peer.status==='Waiting for host…');
  assert.ok(!peer.ended && !host.ended);
  host.shared.sync({...initial,files:{...initial.files,'main.mbr':'A🍓hello'}});
  peer.shared.sync({...initial,files:{...initial.files,'main.mbr':'🍓helloB'}});
  down = false;
  host.net.resume();
  await until(()=>host.status==='');
  peer.net.resume();
  const merged = 'A🍓helloB';
  await until(()=>peer.shared.state?.files['main.mbr']===merged && host.shared.state?.files['main.mbr']===merged);
  await until(()=>peer.peers.size===1 && host.peers.size===1);
  assert.ok(peer.shared.history('main.mbr',false));
  await until(()=>host.shared.state?.files['main.mbr']==='A🍓hello');
  host.end();
  await until(()=>peer.ended);
  assert.equal(peer.status,'The host ended this session.');
});
