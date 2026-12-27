import { validate, type Board, type Connection } from './board.js';
import { Master, Bus } from './bus.js';
import type { Cpu } from './cpu.js';
import type { DeviceSpec, Snapshot } from './sdk.js';

type Access = { name: string; value: number; write: boolean };
export class PeripheralInstance {
  readonly ports: Record<string, Master> = Object.create(null);
  readonly buffer?: Uint32Array;
  private readonly offsets = new Map<number, string>();
  private state: Record<string, unknown>;
  private regs: Record<string, number> = Object.create(null);
  private output: Record<string, number> = {};
  irq = false;
  access?: Access;
  input?: number;
  constructor(
    readonly config: Connection,
    readonly spec: DeviceSpec,
    banks: Map<string, Bus>,
  ) {
    this.state = spec.initial();
    if (spec.buffer) {
      const { offset, words } = spec.buffer;
      if (!Number.isInteger(offset) || offset < 0 || offset % 4 || !Number.isInteger(words) ||
          words <= 0 || offset + 4 * words > config.bytes) throw Error(spec.name + ' buffer exceeds its register space');
      this.buffer = new Uint32Array(words);
    }
    for (const [name, { offset, reset, access }] of Object.entries(spec.registers)) {
      if (
        !/^[a-zA-Z]\w*$/.test(name) ||
        !Number.isInteger(offset) ||
        offset % 4 ||
        offset < 0 ||
        offset >= config.bytes ||
        this.offsets.has(offset) ||
        (spec.buffer && offset >= spec.buffer.offset && offset < spec.buffer.offset + 4 * spec.buffer.words) ||
        !['rw', 'ro', 'wo', 'w1c'].includes(access)
      )
        throw Error(spec.name + ' has an invalid or overlapping register ' + name);
      this.offsets.set(offset, name);
      this.regs[name] = reset >>> 0;
    }
    for (const [key, port] of Object.entries(spec.ports)) {
      const bus = banks.get(config.ports[key]);
      if (!bus || bus.spec.bytes < port.bytes)
        throw Error('Connect ' + spec.name + '.' + key + ' to at least ' + port.bytes + ' bytes');
      this.ports[key] = new Master(bus, port.width / 8);
    }
    this.evaluate();
  }
  private evaluate() {
    const out = this.spec.comb?.({ state: this.state, regs: this.regs });
    this.irq = !!(this.spec.irq && out?.irq);
    this.output = { ...this.regs };
    for (const [name, value] of Object.entries(out?.read ?? {})) this.output[name] = Number(value) >>> 0;
    for (const [name, r] of Object.entries(this.spec.registers)) if (r.access === 'wo') this.output[name] = 0;
  }
  peek() {
    return { ...this.output };
  }
  transfer(offset: number, write: boolean, value: number) {
    if (this.buffer && this.spec.buffer) {
      const index = (offset - this.spec.buffer.offset) / 4;
      if (Number.isInteger(index) && index >= 0 && index < this.buffer.length) {
        if (write) this.buffer[index] = value;
        return write ? 0 : this.buffer[index];
      }
    }
    const name = this.offsets.get(offset);
    if (!name) return -1;
    const access = this.spec.registers[name].access;
    if (write ? access === 'ro' : access === 'wo') return -1;
    this.access = { name, value, write };
    return write ? 0 : this.output[name];
  }
  prepare(edges: Set<string>, cycles: number, host: boolean) {
    const { spec, regs, state, ports } = this;
    const a = host ? this.access : undefined,
      input = host ? this.input : undefined;
    const next = structuredClone(state),
      nextRegs = { ...regs };
    if (a?.write)
      nextRegs[a.name] = spec.registers[a.name].access === 'w1c' ? (regs[a.name] & ~a.value) >>> 0 : a.value;
    spec.risingEdge?.({
      regs,
      state,
      next,
      nextRegs,
      ports,
      edges,
      cycles,
      input,
      read: a && !a.write ? a.name : undefined,
      write: a?.write ? a : undefined,
    });
    return () => {
      if (host) {
        this.access = undefined;
        this.input = undefined;
      }
      for (const k of Object.keys(regs)) nextRegs[k] >>>= 0;
      this.state = next;
      this.regs = nextRegs;
      this.evaluate();
    };
  }
  snapshot(cycles: number): Snapshot<Record<string, unknown>, Record<string, number>, Record<string, never>> {
    return {
      cycles,
      state: structuredClone(this.state),
      buffer: this.buffer?.slice(),
      regs: this.peek(),
      memory: Object.fromEntries(Object.entries(this.ports).map(([k, p]) => [k, p.bank.snapshot()])),
    };
  }
}

type Domain = { device: PeripheralInstance; name: string; hz: number; count: number; due: number };
export class Machine {
  readonly banks = new Map<string, Bus>();
  readonly devices: PeripheralInstance[];
  private domains: Domain[] = [];
  private nextEdge = Infinity;
  private pending?: Master;
  private touched?: PeripheralInstance;
  private line = 256;
  private waiting = false;
  cycles = 0;
  instructions = 0;
  constructor(
    readonly cpu: Cpu,
    readonly board: Board,
    specs: DeviceSpec[],
  ) {
    validate(board);
    for (const bank of board.banks ?? []) {
      if (bank.system && !cpu.board_share(bank.base!, bank.bytes)) throw Error('Cannot share ' + bank.name);
      this.banks.set(bank.name, new Bus(bank, cpu));
    }
    this.devices = (board.nodes ?? []).map((n, i) => new PeripheralInstance(n, specs[i], this.banks));
    for (const device of this.devices) {
      for (const [name, { hz }] of Object.entries(device.spec.clocks)) {
        if (!Number.isInteger(hz) || hz < 1 || hz > 1000000000) throw Error('Invalid clock ' + name);
        const due = board.hz / hz;
        this.domains.push({ device, name, hz, count: 1, due });
        this.nextEdge = Math.min(this.nextEdge, due);
      }
    }
    this.lines();
  }
  // Invoked during WASM instruction evaluation. Never reenter WASM here.
  transfer(address: number, write: number, value: number) {
    for (const d of this.devices) {
      const off = address - d.config.base;
      if (off >= 0 && off < d.config.bytes) {
        this.touched = d;
        return d.transfer(off, !!write, value >>> 0);
      }
    }
    for (const b of this.banks.values()) {
      const off = address - b.spec.base!;
      if (!b.host || off < 0 || off >= b.spec.bytes) continue;
      if (!this.pending) {
        this.pending = b.host;
        b.host.cpuAccess(off, write, value);
      }
      const result = this.pending.take();
      if (!result) return -1;
      this.pending = undefined;
      return result[0];
    }
    return -1;
  }
  private lines() {
    const irq = this.devices.reduce((n, d) => (d.irq ? Math.min(n, d.config.irq) : n), 256);
    if (irq !== this.line || !!this.pending !== this.waiting) {
      this.line = irq;
      this.waiting = !!this.pending;
      this.cpu.board_lines(irq, +this.waiting);
    }
  }
  // Skip idle device clocks. Compute absolute deadlines from edge counts to
  // avoid accumulating fractional drift. All coincident edges see old state.
  private event(time: number, host: boolean) {
    const events = new Map<PeripheralInstance, Set<string>>();
    if (host) for (const d of this.devices) if (d.access || d.input !== undefined) events.set(d, new Set());
    this.nextEdge = Infinity;
    for (const c of this.domains) {
      if (c.due === time) {
        if (!events.has(c.device)) events.set(c.device, new Set());
        events.get(c.device)!.add(c.name);
        c.due = (++c.count * this.board.hz) / c.hz;
      }
      this.nextEdge = Math.min(this.nextEdge, c.due);
    }
    const commits = Array.from(events, ([d, edges]) => d.prepare(edges, this.cycles, host));
    for (const commit of commits) commit();
    this.lines();
  }
  input(index: number, value: number) {
    this.devices[index].input = value;
    this.event(-1, true);
  }
  // A native CPU can skip the JS bridge between scheduled edges, unless a
  // bus transaction occurs. Step boundaries must still match the browser.
  nextWakeup() {
    for (const bus of this.banks.values()) if (bus.active) return this.cycles + 1;
    return this.nextEdge;
  }
  beforeStep(cycle: number) {
    this.cycles = cycle;
    while (this.nextEdge < this.cycles) this.event(this.nextEdge, false);
  }
  afterStep(code: number) {
    if (this.nextEdge === this.cycles || this.touched) {
      this.event(this.cycles, true);
      this.touched = undefined;
    } else if (this.waiting !== !!this.pending) this.lines();
    for (const bus of this.banks.values()) if (bus.active) bus.tick(this.cycles);
    return code === 3 && this.pending ? 1 : code;
  }
  tick() {
    this.beforeStep(this.cycles + 1);
    const code = this.cpu.step();
    this.instructions += this.cpu.retired();
    return this.afterStep(code);
  }
}
