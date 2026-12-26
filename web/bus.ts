import type { Bank } from './board.js';
import type { Cpu } from './cpu.js';
import type { MemoryPort } from './sdk.js';

type Burst = { width: number; offset: number; pos: number; data: Uint32Array; write: boolean };
export class Master implements MemoryPort {
  request?: Burst;
  response?: Uint32Array;
  constructor(
    readonly bank: Bus,
    private width = 4,
  ) {
    bank.masters.push(this);
  }
  get busy() {
    return !!this.request || !!this.response;
  }
  cpuAccess(offset: number, op: number, v: number) {
    this.start(offset, 1, op & 1 ? Uint32Array.of(v) : undefined, op >= 2 ? 1 : 4);
  }
  private start(offset: number, words: number, values?: Uint32Array, width = this.width) {
    if (this.busy) throw Error('Previous bus response has not been collected');
    if (
      !Number.isInteger(offset) ||
      offset % width ||
      offset < 0 ||
      !Number.isInteger(words) ||
      words < 1 ||
      offset + words * width > this.bank.spec.bytes
    )
      throw Error('Invalid burst on ' + this.bank.spec.name);
    this.request = {
      width,
      offset,
      pos: 0,
      write: !!values,
      data: values?.slice() ?? new Uint32Array(words),
    };
    this.bank.active = true;
  }
  read(offset: number, words = 1) {
    this.start(offset, words);
  }
  write(offset: number, values: number | Uint32Array) {
    const data = typeof values === 'number' ? Uint32Array.of(values) : values;
    this.start(offset, data.length, data);
  }
  take() {
    const data = this.response;
    this.response = undefined;
    return data;
  }
}

// Each lane issues one native port beat per interval. Distinct masters may issue
// together. A collision reads the old word, then writes commit in grant order.
export class Bus {
  readonly masters: Master[] = [];
  readonly host?: Master;
  private memory?: Uint32Array;
  private cursor = 0;
  private free: number[];
  private inflight: { due: number; master: Master; index: number }[] = [];
  active = false;
  constructor(
    readonly spec: Bank,
    private cpu: Cpu,
  ) {
    this.free = Array(spec.lanes).fill(0);
    if (!spec.system) {
      this.memory = new Uint32Array(spec.bytes / 4);
    }
    if (spec.base !== null) this.host = new Master(this);
  }
  peek(index: number) {
    return this.memory ? this.memory[index] : this.cpu.memory_read(this.spec.base! + index * 4) >>> 0;
  }
  snapshot() {
    return this.memory?.slice() ?? Uint32Array.from({ length: this.spec.bytes / 4 }, (_, i) => this.peek(i));
  }
  tick(cycle: number) {
    if (!this.active) return;
    const count = this.masters.length;
    const grants = new Set<Master>();
    for (let lane = 0; lane < this.free.length; lane++) {
      if (this.free[lane] > cycle) continue;
      for (let n = 0; n < count; n++) {
        const index = (this.cursor + n) % count,
          master = this.masters[index],
          r = master.request;
        if (!r || r.pos === r.data.length || grants.has(master)) continue;
        grants.add(master);
        this.inflight.push({ master, index: r.pos++, due: cycle + this.spec.latency - 1 });
        this.free[lane] = cycle + this.spec.interval;
        if (this.spec.policy === 'round-robin') this.cursor = (index + 1) % count;
        break;
      }
    }
    const writes: [number, number, number][] = [];
    while (this.inflight.length && this.inflight[0].due <= cycle) {
      const { master, index } = this.inflight.shift()!,
        r = master.request!;
      const address = r.offset + index * r.width,
        i = address >>> 2,
        shift = (address & 3) * 8;
      const mask = 0xffffffff >>> (32 - 8 * r.width);
      if (r.write) writes.push([i, (r.data[index] & mask) << shift, mask << shift]);
      else r.data[index] = (this.peek(i) >>> shift) & mask;
      if (index === r.data.length - 1) {
        master.response = r.data;
        master.request = undefined;
      }
    }
    for (const [i, bits, mask] of writes) {
      const v = ((mask === -1 ? 0 : this.peek(i) & ~mask) | bits) >>> 0;
      if (this.memory) this.memory[i] = v;
      else if (!this.cpu.dma_write(this.spec.base! + i * 4, v)) throw Error('System RAM DMA fault');
    }
    this.active = this.masters.some((m) => m.request);
  }
}
