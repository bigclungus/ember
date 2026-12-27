import { cpuModule } from './toolchain.js';
import { cpuExports, type Cpu } from './cpu.js';
import { loadImage } from './runtime.js';
import type { Board } from './board.js';
import { Machine } from './machine.js';
import { definitions, driver } from './sdk-loader.js';
import type { Program } from './assembler.js';
import { stepDestination, type StepMode } from './debugger.js';
import type { Build } from './compiler.js';

type Init = { type: 'init'; board: Board; program: Program; build?: Build; sources: Map<string, string> };
type Run = { type: 'run'; stops: number[]; mode?: StepMode | 'instruction'; first: boolean };
type Command =
  | Init
  | Run
  | { type: 'stops'; stops: number[] }
  | { type: 'pause' | 'frame' }
  | { type: 'input'; index: number; value: number };
export type Frame = {
  registers: number[];
  changes: number[];
  cycles: number;
  instructions: number;
  devices: Record<string, number>[];
  descriptions: string[];
  banks: Uint32Array[];
  reason?: string;
  code?: number;
};

let cpu: Cpu, sim: Machine, config: Init, run: Run | undefined;
let stops = new Set<number>(),
  startAt = 0,
  deadline = 0,
  startTime = 0;
let arrived: ((pc: number) => boolean) | undefined;
const changes = new Map<number, number>();
let renderer: Worker | undefined,
  canPaint = false;
function fail(e: unknown) {
  run = undefined;
  self.postMessage({ error: String(e) });
}
function drain() {
  let a: number;
  while ((a = cpu.take_write()) >= 0) {
    const addr = a & ~3;
    if (addr < config.board.base || addr >= config.program.memoryBytes - config.program.stackBytes)
      changes.set(addr, cpu.memory_read(addr));
  }
}
function frame(reason?: string, code?: number) {
  drain();
  const devices = sim.devices.map((d) => {
    const regs = d.peek();
    if (d.buffer && d.spec.buffer) {
      const start = d.config.base + d.spec.buffer.offset;
      d.buffer.forEach((word, i) => changes.set(start + 4 * i, word));
    }
    for (const [key, r] of Object.entries(d.spec.registers)) changes.set(d.config.base + r.offset, regs[key]);
    return regs;
  });
  const banks = Array.from(sim.banks.values(), (b) => b.snapshot());
  const registers = [
    cpu.pc(),
    cpu.call_depth(),
    cpu.register_s(),
    cpu.register_sp(),
    cpu.register_a(),
    cpu.register_b(),
    cpu.register_c(),
    cpu.register_d(),
    cpu.register_e(),
    cpu.register_f(),
    cpu.register_cause(),
    cpu.parked(),
  ];
  const result: Frame = {
    registers,
    devices,
    descriptions: sim.devices.map((d,i) => d.spec.status?.(devices[i]) ?? ''),
    banks,
    reason,
    code,
    cycles: sim.cycles,
    instructions: sim.instructions,
    changes: Array.from(changes).flat(),
  };
  changes.clear();
  self.postMessage({ frame: result }, { transfer: banks.map((b) => b.buffer) });
  if (!run) paint();
}
function paint() {
  if (renderer && (canPaint || !run)) {
    canPaint = false;
    renderer.postMessage({
      snapshots: sim.devices.map((d) => (d.spec.render ? d.snapshot(sim.cycles) : undefined)),
    });
  }
}
function pause(reason: string, code?: number) {
  run = undefined;
  frame(reason, code);
}
function batch() {
  if (!run) return;
  try {
    const end = performance.now() + 8;
    const hz = config.board.hz;
    const target = run.mode
      ? Infinity
      : deadline + Math.max(1, Math.floor(((performance.now() - startTime + 4) * hz) / 1000));
    const limit = config.program.words.length * 4;
    while (sim.cycles < target) {
      const at = cpu.pc() >>> 0;
      const moved = sim.instructions > startAt;
      const parked = cpu.parked();
      // A sleeping PC is a return address, not a fetch or a breakpoint hit.
      if (!parked && stops.has(at) && (run.first || moved)) return pause('Breakpoint');
      if (moved && arrived?.(at)) return pause('Paused');
      if (run.mode && sim.instructions - startAt >= 100000) return pause('Step limit reached');
      const code = sim.tick();
      if (code !== 1 || (cpu.pc() >>> 0 >= limit && !cpu.parked())) return pause('Stopped', code);
      // One debugger step can clock a waiting board without busy-stepping
      // forever. Run continues ticking devices at the configured clock rate.
      if (run.mode && cpu.parked()) return pause('Waiting for interrupt');
      if (parked && !cpu.parked()) {
        run.first = true;
        if (run.mode === 'instruction') return pause('Paused');
      }
      if (sim.cycles % 128 === 0) {
        drain();
        if (performance.now() >= end) break;
      }
    }
    const active = run;
    setTimeout(
      () => {
        if (run === active) batch();
      },
      sim.cycles >= target ? 4 : 0,
    );
  } catch (e) {
    fail(e);
  }
}
async function init(data: Init) {
  if (data.board.parts.length) throw Error('Convert legacy devices to workspace sources before running.');
  config = data;
  const specs = await definitions(data.board, data.sources);
  cpu = cpuExports(
    new WebAssembly.Instance(cpuModule, {
      board: {
        transfer: (a: number, w: number, v: number) => sim.transfer(a, w, v),
      },
    }),
  );
  loadImage(cpu, data.program, undefined, data.board);
  sim = new Machine(cpu, data.board, specs);
  const meta = specs.map((d) => ({ name: d.name, canvas: d.canvas, registers: d.registers, controls: d.controls }));
  self.postMessage({ meta, driver: driver(data.board, specs) });
  if (specs.some((d) => d.render)) {
    renderer = new Worker(new URL('./board-render.js', import.meta.url), { type: 'module' });
    renderer.onerror = (e) => fail(e.message || 'Could not load the canvas renderer');
    renderer.onmessage = ({ data }) => {
      if (data.error) return fail(data.error);
      canPaint = true;
      self.postMessage({ pictures: data.pictures }, { transfer: data.pictures.filter(Boolean) });
    };
    renderer.postMessage({ board: data.board, sources: data.sources });
    // Keep the debug inspector's slower refresh independent of the canvas.
    setInterval(() => {
      if (run && canPaint) paint();
    }, 1000 / 60);
    canPaint = true;
  }
  frame();
}
function handle(data: Exclude<Command, Init>) {
  if (data.type === 'run') {
    run = data;
    stops = new Set(data.stops);
    startAt = sim.instructions;
    startTime = performance.now();
    deadline = sim.cycles;
    const mode = data.mode;
    arrived = !mode
      ? undefined
      : mode === 'instruction' || (!config.build && mode !== 'out')
        ? () => true
        : stepDestination(mode, cpu, config.build);
    batch();
  } else if (data.type === 'stops') stops = new Set(data.stops);
  else if (data.type === 'pause' && run) pause('Paused');
  else if (data.type === 'input') {
    sim.input(data.index, data.value);
    if (!run) frame();
  } else if (data.type === 'frame' && run) frame();
}
let ready: Promise<void>;
self.onmessage = ({ data }: { data: Command }) => {
  if (data.type === 'init') {
    ready = init(data);
    ready.catch(fail);
  } else ready.then(() => handle(data)).catch(fail);
};
// Toolchain initialization awaits WASM. Signal after installing the listener.
self.postMessage({ ready: true });
