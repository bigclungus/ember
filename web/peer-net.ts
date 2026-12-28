// Data channels carry workspace traffic. The HTTP mailbox exchanges sealed
// descriptions and ICE candidates, and carries sealed data if ICE cannot connect.
const hex = (bytes: Uint8Array) => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
export const random = (n: number) => hex(crypto.getRandomValues(new Uint8Array(n)));
const enc = new TextEncoder(), dec = new TextDecoder();
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
export function packet(tag: number, data: Uint8Array) {
  const bytes = new Uint8Array(data.length + 1);
  bytes[0] = tag;
  bytes.set(data, 1);
  return bytes;
}
type Hooks = {
  message(id: string, data: Uint8Array): void;
  open(id: string): void;
  change(status: string): void;
  gone(id: string): void;
  ended(): void;
};
type Mail = { seq: number; from: string; body: string };
const revoked = Symbol('revoked');
type Reply = { ownerOnline?: boolean; peers: string[]; messages: Mail[]; revision: number };
class Link {
  pc?: RTCPeerConnection;
  dc?: RTCDataChannel;
  transport = '';
  closed = false;
  private early: RTCIceCandidateInit[] = [];
  private size = 0;
  private out: Uint8Array[] = [];
  private sending = false;
  private backlog = 0;
  private fallback: number;
  constructor(readonly net: Network, readonly id: string) {
    this.fallback = window.setTimeout(() => this.connected('Relay'), 4000);
  }
  start() {
    try {
      const pc = this.pc = new RTCPeerConnection({ iceServers: [{ urls: 'stun:stun.cloudflare.com:3478' }] });
      pc.onicecandidate = e => { if (e.candidate) this.signal({ ice: e.candidate.toJSON() }); };
      pc.ondatachannel = e => this.channel(e.channel);
      pc.onconnectionstatechange = () => {
        if (['disconnected','failed'].includes(pc.connectionState)) this.connected('Relay');
        if (pc.connectionState === 'connected' && this.dc?.readyState === 'open') this.connected('WebRTC');
      };
      if (this.net.id < this.id) {
        this.channel(pc.createDataChannel('ember-v1'));
        void this.describe().catch(() => this.connected('Relay'));
      }
    } catch { this.connected('Relay'); }
  }
  private signal(value: object) { this.queue(packet(0, enc.encode(JSON.stringify(value)))); }
  private async describe() {
    await this.pc!.setLocalDescription();
    this.signal({ description: this.pc!.localDescription });
  }
  private channel(dc: RTCDataChannel) {
    if (this.closed) return dc.close();
    this.dc = dc;
    dc.binaryType = 'arraybuffer';
    dc.onopen = () => this.connected('WebRTC');
    dc.onclose = dc.onerror = () => this.connected('Relay');
    dc.onmessage = e => {
      if (e.data instanceof ArrayBuffer && !this.closed) this.receive(new Uint8Array(e.data));
    };
  }
  private connected(mode: string) {
    if (this.closed || this.transport === mode) return;
    clearTimeout(this.fallback);
    this.transport = mode;
    this.net.host.open(this.id);
  }
  async mail(data: Uint8Array) {
    if (data[0]) {
      if (!this.transport) this.connected('Relay');
      this.receive(data);
      return;
    }
    if (!this.pc) return;
    const {description, ice} = JSON.parse(dec.decode(data.subarray(1)));
    if (description) {
      await this.pc.setRemoteDescription(description);
      if (description.type === 'offer') await this.describe();
      for (const c of this.early.splice(0)) await this.pc.addIceCandidate(c);
    } else if (ice) {
      if (this.pc.remoteDescription) await this.pc.addIceCandidate(ice);
      else this.early.push(ice);
    }
  }
  // Distinct message IDs let old relay frames drain after a direct connection opens.
  private batches = new Map<number, Map<number, Uint8Array>>();
  private serial = 0;
  private receive(frame: Uint8Array) {
    if (frame.length < 9 || frame.length > 16384) return;
    const header = new DataView(frame.buffer, frame.byteOffset);
    const id = header.getUint32(1), seq = header.getUint16(5), count = header.getUint16(7);
    if (!count || count > 2048 || seq >= count) return;
    let parts = this.batches.get(id);
    if (!parts) {
      if (this.batches.size > 6 || this.size > 26000000) {
        this.batches.clear();
        this.size = 0;
      }
      parts = new Map();
      this.batches.set(id, parts);
    }
    if (parts.has(seq)) return;
    parts.set(seq, frame.subarray(9));
    this.size += frame.length - 9;
    if (parts.size !== count) return;
    this.batches.delete(id);
    const len = [...parts.values()].reduce((n,v) => n + v.length, 0);
    this.size -= len;
    const bytes = new Uint8Array(len);
    let pos = 0;
    for (let i=0; i<count; i++) {
      const v = parts.get(i)!;
      bytes.set(v, pos);
      pos += v.length;
    }
    this.net.host.message(this.id, bytes);
  }
  send(data: Uint8Array) {
    if (!this.transport || this.closed || this.backlog > 26000000) return;
    const count = Math.ceil(data.length / 15000), id = ++this.serial;
    for (let i=0; i<count; i++) {
      const part = data.subarray(i*15000, (i+1)*15000);
      const frame = new Uint8Array(9 + part.length), header = new DataView(frame.buffer);
      frame[0] = 1;
      header.setUint32(1,id);
      header.setUint16(5,i);
      header.setUint16(7,count);
      frame.set(part,9);
      this.queue(frame);
    }
  }
  private queue(frame: Uint8Array) {
    if (this.closed) return;
    this.out.push(frame);
    this.backlog += frame.length;
    if (!this.sending) void this.drain();
  }
  private async drain() {
    this.sending = true;
    try {
      while (this.out.length && !this.closed) {
        const frame = this.out[0];
        if (frame[0] && this.transport === 'WebRTC' && this.dc?.readyState === 'open') {
          if (this.dc.bufferedAmount > 512000) { await sleep(15); continue; }
          try {
            this.dc.send(frame as Uint8Array<ArrayBuffer>);
            this.backlog -= frame.length;
            this.out.shift();
            continue;
          } catch { this.connected('Relay'); }
        }
        // Batch rapid typing and bound relay traffic even for a slow recipient.
        await sleep(32);
        const batch = this.out.slice(0, 10);
        try {
          await this.net.send(this.id, batch);
          for (const f of this.out.splice(0,batch.length)) this.backlog -= f.length;
        } catch { await sleep(600); }
      }
    } finally { this.sending = false; }
  }
  close() {
    this.closed = true;
    clearTimeout(this.fallback);
    this.pc?.close();
    this.out.length = 0;
    this.batches.clear();
  }
}

export class Network {
  readonly id = random(12);
  readonly links = new Map<string, Link>();
  private token = random(32);
  private key!: CryptoKey;
  private room = '';
  private stopped = false;
  private registered = false;
  private retryNow?: () => void;
  private ack = 0;
  private revision = -1;
  constructor(readonly host: Hooks, readonly owner: boolean) {}
  async start(secret: string) {
    const raw = Uint8Array.from(secret.match(/../g)!, n => parseInt(n,16));
    this.key = await crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt','decrypt']);
    this.room = hex(new Uint8Array(await crypto.subtle.digest('SHA-256', raw)));
    void this.poll();
  }
  private async post(op: string, extra = {}): Promise<Reply> {
    const res = await fetch(new URL('./signal', location.href), {
      method: 'POST', headers: { 'Content-Type':'application/json' }, credentials:'omit',
      cache:'no-store', referrerPolicy:'no-referrer', keepalive: op === 'leave' || op === 'end',
      signal: AbortSignal.timeout(23000),
      body: JSON.stringify({ op, id: this.id, token: this.token, room: this.room, ...extra }),
    });
    if (res.status === 404 && (await res.json().catch(() => null))?.ended === true) throw revoked;
    if (!res.ok) throw res.status;
    return res.json();
  }
  async send(to: string, frames: Uint8Array[]) {
    const packets = await Promise.all(frames.map(async frame => {
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const data = await crypto.subtle.encrypt({ name:'AES-GCM', iv, additionalData:enc.encode(this.id + to) },
        this.key, frame as Uint8Array<ArrayBuffer>);
      return btoa(String.fromCharCode(...iv, ...new Uint8Array(data)));
    }));
    if (!this.stopped) await this.post('send', { to, packets });
  }
  resume() { this.retryNow?.(); }

  private retry(delay: number) {
    return new Promise<void>(resolve => {
      const timer = setTimeout(() => this.resume(), delay);
      this.retryNow = () => {
        clearTimeout(timer);
        this.retryNow = undefined;
        resolve();
      };
    });
  }

  private async poll() {
    let delay = 1000;
    let retrying = false;
    while (!this.stopped) {
      try {
        const response = await this.post(this.registered ? 'poll' : this.owner ? 'create' : 'join',
          { ack: this.ack, revision: this.revision });
        if (this.stopped) return;
        this.registered = true;
        delay = 1000;
        this.revision = response.revision;
        for (const [id, link] of this.links) {
          if (!response.peers.includes(id)) {
            link.close();
            this.links.delete(id);
            this.host.gone(id);
          } else if (retrying && link.transport) {
            // Exchange new state vectors on surviving links as soon as
            // polling recovers. New links do this when they connect.
            this.host.open(id);
          }
        }
        retrying = false;
        for (const id of response.peers) {
          if (id !== this.id && !this.links.has(id)) {
            const link = new Link(this, id);
            this.links.set(id, link);
            link.start();
          }
        }
        this.host.change(!this.owner && response.ownerOnline === false ? 'Waiting for host…' : '');
        for (const { seq, from, body } of response.messages) {
          if (seq <= this.ack) continue;
          this.ack = seq;
          const link = this.links.get(from);
          if (!link || this.stopped) continue;
          try {
            const sealed = Uint8Array.from(atob(body), c => c.charCodeAt(0));
            const packet = await crypto.subtle.decrypt({name:'AES-GCM', iv:sealed.subarray(0,12),
              additionalData:enc.encode(from + this.id)}, this.key, sealed.subarray(12));
            await link.mail(new Uint8Array(packet));
          } catch { /* Ignore unverified or obsolete signaling. */ }
        }
      } catch (error) {
        if (this.stopped) return;
        if (error === revoked) {
          this.close();
          this.host.ended();
          return;
        }
        retrying = true;
        if (error === 410 || error === 404) {
          // A new mailbox starts at sequence one. Never send a stale ack or
          // reuse partial frames from the old one. The Y.Doc stays alive.
          this.ack = 0;
          this.revision = -1;
          this.registered = false;
          for (const [id, link] of this.links) {
            link.close();
            this.links.delete(id);
            this.host.gone(id);
          }
        }
        this.host.change(error === 409 ? 'Room full (8 people)' :
          error === 404 && !this.owner ? 'Waiting for host…' : 'Reconnecting…');
        await this.retry(delay);
        delay = Math.min(10_000, delay * 2);
      }
    }
  }
  close(end = false) {
    if (this.stopped) return;
    this.stopped = true;
    this.resume();
    for (const link of this.links.values()) link.close();
    this.links.clear();
    if (this.room) void this.post(end ? 'end' : 'leave').catch(() => {});
  }
}
