import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Bus, Master } from './bus.js';
import { Machine } from './machine.js';
import { expandDevices } from './device-files.js';
import { textBoard, demo720 } from './text720.js';
import { definitions, driver, counterSource, declaredPorts, counterDemo } from './sdk-loader.js';
import { assemble, type Program } from './assembler.js';
import { compile } from './compiler.js';
import { cpuExports } from './cpu.js';
import { cpuModule } from './toolchain.js';
import { loadImage } from './runtime.js';
import { validate, emptyBoard, selectBoard, type Board } from './board.js';
import { clock, ro32, rw32, type DeviceSpec } from './sdk.js';

function machine(b: Board, p: Program, specs: DeviceSpec[]) {
  const cpu = cpuExports(
    new WebAssembly.Instance(cpuModule, {
      board: {
        transfer: (a: number, w: number, v: number): number => sim.transfer(a, w, v),
      },
    }),
  );
  loadImage(cpu, p, undefined, b);
  const sim = new Machine(cpu, b, specs);
  return sim;
}
function advance(sim: Machine, end: number) {
  while (sim.cycles < end) assert.equal(sim.tick(), 1);
}

test('720p packed cells, flip at blank, IRQ service, acknowledgement and independent clocks', async () => {
  const b = textBoard();
  Object.defineProperty(globalThis, 'localStorage', { value: { setItem() {}, removeItem() {} } });
  selectBoard(b);
  const built = compile(demo720());
  selectBoard();
  assert.ok(built.program, built.error?.message);
  const sim = machine(b, built.program, await definitions(b, expandDevices(b, [])));
  const d = sim.devices[0];
  advance(sim, 431999);
  assert.equal(d.peek().status, 2);
  advance(sim, 432000);
  assert.equal(d.peek().status, 5);
  assert.equal(d.peek().irqStatus, 1);
  assert.equal(d.irq, true);
  advance(sim, 450000);
  assert.equal(sim.cpu.memory_read(built.program.symbols.get('__VAR_FRAMES')!), 1);
  assert.equal(d.peek().irqStatus, 0);
  assert.equal(d.peek().status, 4);
  assert.ok(sim.instructions < sim.cycles);
  const snap = d.snapshot(sim.cycles);
  const scan = snap.state.scan as Uint32Array;
  assert.equal(scan[18 * 80 + 28] & 65535, 0x0a45);
  scan.fill(0);
  assert.ok((d.snapshot(0).state.scan as Uint32Array)[18 * 80 + 28]);
});

test('SDK bindings use the existing ABI, honor access permissions and access MMIO', async () => {
  const b = textBoard(),
    specs = await definitions(b, expandDevices(b, []));
  const source = driver(b, specs);
  assert.doesNotMatch(source, /write_status/);
  const build = compile(
    '@!include(/hardware.mbr)\nfn main(){ device0::write_cursor(93); *(4000 as *Word)=device0::read_cursor(); }',
    new Map([['/hardware.mbr', source]]),
  );
  assert.ok(build.program, build.error?.message);
  const sim = machine(b, build.program, specs);
  let code = 1;
  for (let i = 0; i < 500 && code === 1; i++) code = sim.tick();
  assert.equal(code, 12);
  assert.equal(sim.cpu.memory_read(4000), 93);
  assert.equal(machine(b, assemble('mov [0xe0004], a'), specs).tick(), 3);
  assert.equal(machine(b, assemble('mov a, [0xe0080]'), specs).tick(), 3);
});

test('workspace TS counter, simultaneous edges, read side effects only on CPU accesses', async () => {
  const b = textBoard();
  b.nodes![0].source = '/counter.ts';
  b.nodes![0].ports = {};
  b.hz = 100;
  const specs = await definitions(b, new Map([['/counter.ts', counterSource]]));
  const sim = machine(b, assemble('loop: jmp loop'), specs);
  advance(sim, 20);
  assert.equal(sim.devices[0].peek().count, 2);
  assert.equal(sim.devices[0].irq, true);
  const events: string[][] = [];
  const spec: DeviceSpec = {
    name: 'Simultaneous',
    ports: {},
    clocks: { a: clock(25), b: clock(50) },
    registers: { x: rw32(0, 7), y: ro32(4) },
    initial: () => ({}),
    risingEdge({ regs, nextRegs, edges, read }) {
      events.push([...edges]);
      if (read === 'x') nextRegs.x = 0;
      if (edges.has('a')) nextRegs.x = 42;
      if (edges.has('b')) nextRegs.y = regs.x;
    },
  };
  const m = machine(b, assemble('mov a, [0xe0000]\nloop: jmp loop'), [spec]);
  assert.equal(m.devices[0].peek().x, 7);
  assert.equal(m.devices[0].peek().x, 7);
  advance(m, 4);
  assert.deepEqual(events, [[], ['b'], ['a', 'b']]);
  assert.equal(m.cpu.register_a(), 7);
  assert.deepEqual(m.devices[0].peek(), { x: 42, y: 0 });
});

test('dual port read before write, burst bandwidth, round robin and shared system DMA', () => {
  const b = textBoard(),
    cpu = machine({ ...b, nodes: [] }, assemble('halt'), []).cpu;
  const cfg = b.banks![0];
  const ram = new Bus({ ...cfg, latency: 2, interval: 2 }, cpu);
  const a = new Master(ram),
    c = new Master(ram);
  a.write(0, Uint32Array.of(9, 10));
  c.read(0);
  ram.tick(1);
  assert.equal(c.take(), undefined);
  ram.tick(2);
  assert.deepEqual(c.take(), Uint32Array.of(0));
  ram.tick(3);
  assert.equal(a.take(), undefined);
  ram.tick(4);
  assert.ok(a.take());
  assert.deepEqual(ram.snapshot().slice(0, 2), Uint32Array.of(9, 10));
  const local = new Bus({ ...cfg, base: null, lanes: 1 }, cpu);
  assert.equal(local.host, undefined);
  const x = new Master(local),
    y = new Master(local);
  x.write(0, Uint32Array.of(1, 2, 3));
  y.read(0);
  local.tick(1);
  local.tick(2);
  assert.deepEqual(y.take(), Uint32Array.of(1));
  assert.ok(x.busy);
  const shared = new Bus({ ...cfg, base: 1024, system: true }, cpu);
  const dma = new Master(shared);
  dma.write(0, 0xabcd);
  shared.tick(1);
  assert.equal(cpu.memory_read(1024), 0xabcd);
  assert.throws(() => dma.read(0), /collected/);
  dma.take();
  assert.throws(() => dma.read(2), /Invalid burst/);
});

test('board rejects overlapping windows, bad routing and out of range DMA', () => {
  const b = textBoard();
  b.banks![0].base = b.base;
  assert.throws(() => validate(b), /Overlapping/);
  b.banks![0].system = true;
  assert.throws(() => validate(b), /Shared/);
  b.banks![0].base = 0;
  b.nodes![0].ports.vram = 'absent';
  assert.throws(() => validate(b), /connect ports/);
});

test('ordinary shared RAM participates in arbitration and preserves byte lanes', () => {
  const b = textBoard();
  b.nodes = [];
  Object.assign(b.banks![0], { system: true, base: 4096, latency: 2, lanes: 1 });
  const sim = machine(
    b,
    assemble('mov a, 17\nmov byte [4097], a\nmov b, [4096]\nmov c, byte [4097]\nhalt'),
    [],
  );
  const dma = new Master(sim.banks.get('video')!, 2);
  dma.write(0, Uint32Array.of(0xabcd, 0x1234));
  let code = 1;
  while (sim.cycles < 30 && code === 1) code = sim.tick();
  assert.equal(code, 12);
  assert.equal(sim.cpu.memory_read(4096), 0x123411cd);
  assert.equal(sim.cpu.register_b(), 0x123411cd);
  assert.equal(sim.cpu.register_c(), 17);
  assert.equal(sim.instructions, 5);
  assert.equal(sim.cycles, 11);
});

test('the counter example acknowledges ticks through the configured address', async () => {
  const b = textBoard();
  b.hz = 10000;
  b.nodes = [{ source: '/counter.ts', base: 0xe0200, bytes: 12, irq: 256, ports: {} }];
  b.banks = [];
  const build = compile(counterDemo(0xe0200));
  assert.ok(build.program, build.error?.message);
  const sim = machine(b, build.program, await definitions(b, new Map([['/counter.ts', counterSource]])));
  advance(sim, 2500);
  assert.equal(sim.cpu.memory_read(build.program.symbols.get('__VAR_TICKS')!), 2);
  assert.equal(sim.devices[0].peek().pending, 0);
  sim.input(0, 0);
  assert.equal(sim.devices[0].snapshot(2500).state.taps, 1);
});

test('discover literal memory ports without executing workspace modules', async () => {
  const ports = await declaredPorts(
    "throw Error('must not run'); export default definePeripheral({ports:{vram:ramPort(16,14_400), dma:ramPort(32)}})",
  );
  assert.deepEqual(
    [...ports],
    [
      ['vram', 14400],
      ['dma', 4],
    ],
  );
  assert.equal((await declaredPorts(counterSource)).size, 0);
});

test('a fresh board is empty and text display wiring errors are actionable', () => {
  const b = emptyBoard();
  validate(b);
  assert.deepEqual([b.parts, b.nodes, b.banks], [[], [], []]);
  const t = textBoard();
  t.nodes![0].ports = {};
  assert.throws(() => validate(t), /Text720.vram/);
  t.nodes![0].ports = { vram: 'video' };
  t.banks![0].bytes = 7200;
  assert.throws(() => validate(t), /14,400/);
});

test('a clocked TypeScript peripheral can wake WFI without any CPU polling', async () => {
  const b = textBoard();
  b.nodes![0].source = '/counter.ts';
  b.nodes![0].ports = {};
  b.hz = 100;
  const specs = await definitions(b, new Map([['/counter.ts', counterSource]]));
  const sim = machine(b, assemble(`jmp start
@asm:data 0, irq
start:
  enableint
  wfi
  halt
irq:
  mov a, [0xe0004]
  mov [0xe0008], a
  iret`), specs);
  advance(sim, 10);
  assert.equal(sim.instructions, 3);
  assert.equal(sim.cpu.parked(), 1);
  assert.equal(sim.devices[0].irq, true);
  advance(sim, 14);
  assert.equal(sim.cpu.parked(), 0);
  assert.equal(sim.devices[0].irq, false);
  assert.equal(sim.cpu.register_a(), 1);
  assert.equal(sim.tick(), 12);
});

test('workspace devices execute the selected file, independent of its label and filename', async () => {
  const { starter, boardText, parseBoard } = await import('./board.js');
  const b = starter();
  const files = expandDevices(b, ['/Keyboard.ts', '/keyboard-2.ts']);
  assert.deepEqual(b.parts, []);
  assert.equal(files.size, 6);
  assert.equal(b.nodes![0].source, '/keyboard-3.ts');
  assert.equal(expandDevices(b, files.keys()).size, 0);
  assert.deepEqual(parseBoard(boardText(b)), b);
  const gpio = b.nodes!.find(n => n.source === '/gpio.ts')!;
  const original = files.get(gpio.source)!;
  files.delete(gpio.source);
  await assert.rejects(definitions(b, files), /Missing workspace peripheral/);
  gpio.source = '/edited.ts';
  gpio.label = 'some other device';
  files.set(gpio.source, original.replace('rw32(4)', 'rw32(4, 99)'));
  const specs = await definitions(b, files);
  const sim = machine(b, assemble('mov a, [0xe2004]'), specs);
  assert.equal(sim.tick(), 1);
  assert.equal(sim.cpu.register_a(), 99);
  assert.equal(specs.length, 6);
  assert.equal(specs[4].controls?.tone?.frequency, 'frequency');
  assert.equal(sim.devices[4].peek().frequency, 440);
  assert.ok(sim.devices[5].peek().low > 0);
  assert.ok(!('board_attach' in sim.cpu));
});

test('display buffer bounds, readback and independent render snapshots', async () => {
  const { starter } = await import('./board.js');
  const board = starter();
  const files = expandDevices(board, []);
  const specs = await definitions(board, files);
  const sim = machine(board, assemble('mov a, 65\nmov [0xe1010], a\nmov b, [0xe1010]'), specs);
  advance(sim, 3);
  assert.equal(sim.cpu.register_b(), 65);
  const display = sim.devices[1];
  const snap = display.snapshot(3);
  assert.equal(snap.buffer?.[0], 65);
  display.transfer(16, true, 66);
  assert.equal(snap.buffer?.[0], 65);
  assert.equal(display.transfer(16, false, 0), 66);
  assert.equal(display.transfer(display.config.bytes, false, 0), -1);
  board.nodes![1].bytes -= 4;
  assert.throws(() => machine(board, assemble('halt'), specs), /buffer exceeds/);
});
