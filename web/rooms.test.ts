import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { signal } from '../deploy/rooms.mjs';

test('private signaling mailboxes support long polling, retry, acknowledgment and revocation', async t => {
  const server = createServer(signal).listen(0, '127.0.0.1');
  t.after(() => { server.close(); server.closeAllConnections(); });
  await once(server,'listening');
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  const room = 'a'.repeat(64);
  const owner = {room, id:'a'.repeat(24), token:'1'.repeat(64)};
  const guest = {room, id:'b'.repeat(24), token:'2'.repeat(64)};
  async function post(client: typeof owner, op: string, extra = {}, status = 200) {
    const r = await fetch('http://127.0.0.1:' + (address as {port:number}).port + '/signal', {
      method: 'POST', headers:{'content-type':'application/json'},
      body:JSON.stringify({...client,op,...extra}), signal:AbortSignal.timeout(4000)
    });
    assert.equal(r.status,status);
    const text = await r.text();
    assert.ok(!text.includes(owner.token) && !text.includes(guest.token));
    return JSON.parse(text);
  }
  await post(guest,'join',{},404);
  await post(owner,'create');
  const {revision,peers} = await post(guest,'join');
  assert.deepEqual(peers,[owner.id,guest.id]);
  await post({...guest,room:'f'.repeat(64)},'join',{},404);
  await post(guest,'end',{},403);
  await post(guest,'poll',{id:owner.id},403);
  const pending = post(guest,'poll',{revision});
  const body = 'z'.repeat(50);
  await post(owner,'send',{to:guest.id,packets:[body]});
  const delivery = await pending;
  assert.deepEqual(delivery.messages,[{seq:1,from:owner.id,body}]);
  assert.deepEqual((await post(guest,'poll')).messages,delivery.messages);
  assert.deepEqual((await post(guest,'poll',{ack:1})).messages,[]);
  // A missing room is recoverable. Only an explicit stop can end an invite.
  const gone = 'c'.repeat(64);
  assert.equal((await post({...guest,room:gone}, 'join', {},404)).ended, undefined);
  await post({...owner,room:gone}, 'create');
  await post({...guest,room:gone}, 'join');
  await post({...owner,room:gone}, 'leave');
  assert.equal((await post({...guest,room:gone}, 'poll')).ownerOnline, false);
  await post({...owner,room:gone}, 'create');
  assert.equal((await post({...guest,room:gone}, 'poll')).ownerOnline, true);

  const waiting = post(guest,'poll',{revision},404);
  await post(owner,'end');
  assert.equal((await waiting).ended,true);
  assert.equal((await post(guest,'join',{},404)).ended,true);
  assert.equal((await post(owner,'create',{},404)).ended,true); // late in-flight retry
});
