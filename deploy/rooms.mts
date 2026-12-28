import type { IncomingMessage, ServerResponse } from 'node:http';

// Ephemeral rendezvous and bounded opaque mailboxes. Nothing is written to disk.
type Envelope = { seq: number; from: string; body: string };
type Member = {
  token: string; seen: number; seq: number; pending: Envelope[]; bytes: number;
  wake?: () => void; budget: number; at: number;
};
type Room = { owner: string; members: Map<string, Member>; revision: number };
const rooms = new Map<string, Room>();
// A relay restart or lease expiry loses the room, just like an explicit
// stop. Remember only recently revoked room hashes, never workspace data.
const ended = new Map<string, number>();
const forgetAfter = 30 * 60_000;
let queued = 0;
function forget(room: Room, id: string) {
  const member = room.members.get(id);
  if (!member) return;
  room.members.delete(id);
  queued -= member.bytes;
  member.wake?.();
}
function announce(room: Room) {
  room.revision++;
  for (const peer of room.members.values()) peer.wake?.();
}
setInterval(() => {
  for (const [key, until] of ended) if (until <= Date.now()) ended.delete(key);
  for (const [key, room] of rooms) {
    const before = room.members.size;
    for (const [id, member] of room.members) if (Date.now() - member.seen > 26000) forget(room, id);
    if (!room.members.size) rooms.delete(key);
    else if (before !== room.members.size) announce(room);
  }
}, 5000).unref();

export async function signal(req: IncomingMessage, res: ServerResponse) {
  res.setHeader('cache-control', 'private, no-store, no-transform');
  res.setHeader('content-type', 'application/json');
  const fail = (code: number) => res.writeHead(code).end('{}');
  const revoked = () => res.writeHead(404).end('{"ended":true}');
  if (req.method !== 'POST' || req.headers['content-type'] !== 'application/json' ||
      req.headers['sec-fetch-site'] === 'cross-site') return fail(403);
  try {
    let text = '';
    req.setEncoding('utf8');
    for await (const chunk of req) {
      text += chunk;
      if (text.length > 240000) return fail(413);
    }
    const { room: key, id, token, op, to, packets, ack, revision } = JSON.parse(text);
    if (![key, token].every(v => typeof v === 'string' && /^[a-f0-9]{64}$/.test(v)) ||
        typeof id !== 'string' || !/^[a-f0-9]{24}$/.test(id)) return fail(400);
    if (ended.has(key)) return revoked();
    let room = rooms.get(key);
    if (!room) {
      if (op !== 'create') return fail(404);
      if (rooms.size >= 256) return fail(503);
      room = { owner: token, members: new Map(), revision: Math.floor(Math.random() * 1e9) };
      rooms.set(key, room);
    }
    if ((op === 'create' || op === 'end') && room.owner !== token) return fail(403);
    // The owner may have lost its own membership lease before clicking
    // Stop. Its room token still authorizes revocation.
    if (op === 'end') {
      if (ended.size >= 1024) ended.delete(ended.keys().next().value!);
      ended.set(key, Date.now() + forgetAfter);
      rooms.delete(key);
      for (const peer of room.members.keys()) forget(room, peer);
      return res.end('{}');
    }
    let member = room.members.get(id);
    const now = Date.now();
    if (!member) {
      if (op !== 'join' && op !== 'create') return fail(410);
      if (room.members.size >= 8) return fail(409);
      member = { token, seen: now, seq: 0, pending: [], bytes: 0, at: now, budget: 60 };
      room.members.set(id, member);
    }
    if (member.token !== token) return fail(403);
    member.budget = Math.min(60, member.budget + (now - member.at) * 0.035);
    member.at = now;
    if (member.budget < 1) return fail(429);
    member.budget--;
    member.seen = now;
    // Rejoining an existing lease must also wake the other side so both
    // peers exchange state vectors, even if the member IDs did not change.
    if (op === 'create' || op === 'join') announce(room);
    if (op === 'leave') {
      forget(room, id);
      if (!room.members.size) rooms.delete(key);
      announce(room);
      return res.end('{}');
    }
    if (op === 'send') {
      const peer = room.members.get(to);
      if (!peer || peer === member) return fail(410);
      if (!Array.isArray(packets) || packets.length > 128 ||
          packets.some(p => typeof p !== 'string' || p.length > 100000 || p.length < 36)) return fail(400);
      if (queued > 48000000 || peer.bytes > 4000000 || peer.pending.length > 1024) return fail(429);
      for (const body of packets) {
        peer.pending.push({ from: id, body, seq: ++peer.seq });
        peer.bytes += body.length;
        queued += body.length;
      }
      peer.wake?.();
      return res.end('{}');
    }
    if (op !== 'poll' && op !== 'join' && op !== 'create') return fail(400);
    while (member.pending.length && member.pending[0].seq <= ack) {
      const n = member.pending.shift()!.body.length;
      member.bytes -= n;
      queued -= n;
    }
    member.wake?.();
    const r = room, m = member;
    const reply = () => {
      clearTimeout(timer);
      m.wake = undefined;
      if (res.destroyed) return;
      if (ended.has(key)) return void revoked();
      if (rooms.get(key) !== r || r.members.get(id) !== m) return void fail(410);
      const ownerOnline = [...r.members.values()].some(peer => peer.token === r.owner);
      res.end(JSON.stringify({ peers: [...r.members.keys()], ownerOnline, revision: r.revision, messages: m.pending.slice(0, 32) }));
    };
    const timer = setTimeout(reply, 8500);
    if (m.pending.length || revision !== r.revision || op !== 'poll') return reply();
    m.wake = reply;
    res.once('close', () => {
      clearTimeout(timer);
      if (m.wake === reply) m.wake = undefined;
    });
  } catch {
    if (!res.headersSent) fail(400);
  }
}
