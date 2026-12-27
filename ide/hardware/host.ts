import { Machine } from '../../web/machine.js';
import {
  checkLayout, emptyBoard, kinds, part, starter, validate, wired,
  type Board, type Kind,
} from '../../web/board.js';
import { expandDevices } from '../../web/device-files.js';
import { counterSource, driver } from '../../web/sdk-loader.js';
import { textBoard } from '../../web/text720.js';
import type { DeviceSpec } from '../../web/sdk.js';
import type { Cpu } from '../../web/cpu.js';

// QuickJS lacks the browser's structured clone primitive. Preserve typed
// arrays, BigInts and graph identity across combinational and rising edges.
function copy(value: any, seen = new Map()): any {
  if (value === null || typeof value !== 'object') return value;
  if (seen.has(value)) return seen.get(value);
  if (ArrayBuffer.isView(value)) {
    const buffer = copy(value.buffer, seen);
    const view = value instanceof DataView
      ? new DataView(buffer, value.byteOffset, value.byteLength)
      : new (value.constructor as any)(buffer, value.byteOffset, (value as any).length);
    seen.set(value, view);
    return view;
  }
  const result: any = value instanceof ArrayBuffer ? value.slice(0)
    : Array.isArray(value) ? new Array(value.length)
    : value instanceof Date ? new Date(value.getTime())
    : value instanceof Set ? new Set()
    : value instanceof Map ? new Map()
    : {};
  seen.set(value, result);
  if (value instanceof Map) for (const [k, v] of value) result.set(copy(k, seen), copy(v, seen));
  else if (value instanceof Set) for (const v of value) result.add(copy(v, seen));
  else for (const k of Object.keys(value)) {
    Object.defineProperty(result, k, { value: copy(value[k], seen), writable: true, configurable: true, enumerable: true });
  }
  return result;
}
globalThis.structuredClone ??= value => copy(value);

// No workspace code is evaluated while editing the board. Templates become
// independent, editable project files just as they do in the browser IDE.
export function prepare(raw: string, paths: string[], name: string, end: number, bytes: number) {
  const board: Board = name === 'Starter' ? starter()
    : name === 'Empty' || !raw ? emptyBoard() : JSON.parse(raw);
  for (const bank of board.banks ?? []) bank.base ??= null;
  if (!board.parts) board.parts = [];
  validate(board);
  const generated = expandDevices(board, paths);
  const nodes = board.nodes ??= [];
  const banks = board.banks ??= [];
  let irq = 1;
  while (nodes.some(node => node.irq === irq)) irq++;
  const nextBase = () => Math.ceil(Math.max(board.base,
    ...nodes.map(n => n.base + n.bytes),
    ...banks.map(b => b.base === null ? 0 : b.base + b.bytes),
  ) / 256) * 256;
  const base = nextBase();
  if (name === 'Text720') {
    const video = textBoard();
    const bank = video.banks![0];
    let i = 1;
    while (banks.some(b => b.name === bank.name)) bank.name = 'video' + (++i);
    nodes.push({ ...video.nodes![0], irq, base, ports: { vram: bank.name } });
    bank.base = Math.ceil(nextBase() / 4096) * 4096;
    banks.push(bank);
    if (nodes.length === 1) board.hz = video.hz;
  } else if (name === 'Memory') {
    let id = 'ram', i = 1;
    while (banks.some(b => b.name === id)) id = 'ram' + (++i);
    banks.push({ name: id, base, bytes: 16384, system: false, latency: 1, lanes: 1, interval: 1, policy: 'round-robin' });
  } else if (name === 'Counter') {
    const used = new Set([...paths, ...generated.keys()].map(p => p.toLowerCase()));
    let source = '/counter.ts', i = 1;
    while (used.has(source)) source = '/counter-' + (++i) + '.ts';
    generated.set(source, counterSource);
    nodes.push({ source, irq: 256, bytes: 12, base, ports: {} });
  } else if (kinds.includes(name as Kind)) {
    const kind = name as Kind;
    board.parts.push(part(kind, base, wired(kind) ? irq : 256));
  } else if (paths.includes(name) && name.endsWith('.ts')) {
    nodes.push({ source: name, bytes: 128, base, irq: 256, ports: {} });
  } else if (name && name !== 'Starter' && name !== 'Empty') {
    throw Error('Unknown hardware template ' + name);
  }
  for (const [k, v] of expandDevices(board, [...paths, ...generated.keys()])) generated.set(k, v);
  validate(board);
  if (end) checkLayout(board, end, 0, bytes);
  return JSON.stringify([board, Object.fromEntries(generated)]);
}

class Canvas {
  commands: (['rect', string, number, number, number, number] |
             ['text', string, string, number, number, string, string, string])[] = [];
  fillStyle = '#000000';
  font = '10px monospace';
  textAlign = 'start';
  textBaseline = 'alphabetic';
  constructor(readonly canvas: {width: number; height: number}, private submit: (data: ArrayBuffer) => void) {}
  fillRect(x: number, y: number, w: number, h: number) {
    // Empty character cells are extremely common. Record one background
    // rectangle for a whole horizontal run instead of one per empty cell.
    const last = this.commands.at(-1);
    if (last?.[0] === 'rect' && last[1] === this.fillStyle && last[3] === y &&
        last[5] === h && last[4] > 0 && w > 0 && last[2] + last[4] === x) {
      last[4] += w;
      return;
    }
    this.commands.push(['rect', this.fillStyle, x, y, w, h]);
  }
  clearRect(x: number, y: number, w: number, h: number) {
    this.commands.push(['rect', '#000000', x, y, w, h]);
  }
  fillText(text: string, x: number, y: number) {
    this.commands.push(['text', this.fillStyle, String(text), x, y, this.font, this.textAlign, this.textBaseline]);
  }
  createImageData(width: number, height: number) {
    return { width, height, data: new Uint8ClampedArray(width * height * 4) };
  }
  putImageData(image: ImageData, x: number, y: number) {
    if (x || y || image.width !== this.canvas.width || image.height !== this.canvas.height) {
      throw Error('Native putImageData needs a full canvas at (0,0)');
    }
    this.submit(image.data.buffer);
  }
}

export function connect(cpu: Cpu, raw: string, specs: DeviceSpec[], glyphs: Uint8Array[]) {
  const board: Board = JSON.parse(raw);
  const sim = new Machine(cpu, board, specs);
  const bindings = driver(board, specs);
  return {
    wakeup: () => sim.nextWakeup(),
    before: (cycle: number) => sim.beforeStep(cycle),
    transfer: (address: number, op: number, value: number) => sim.transfer(address, op, value),
    after(cycle: number, code: number) {
      sim.cycles = cycle;
      return [sim.afterStep(code), sim.nextWakeup()];
    },
    input(cycle: number, index: number, value: number) {
      sim.cycles = cycle;
      sim.input(index, value);
      return sim.nextWakeup();
    },
    frame(cycle: number, draw = true) {
      const memory: Record<number, number> = {};
      const images: ArrayBuffer[] = [];
      const devices = sim.devices.map((d, index) => {
        const regs = d.peek();
        const { name, registers, canvas, controls, buffer, render, status } = d.spec;
        const { base, irq, source } = d.config;
        for (const [k, reg] of Object.entries(registers)) memory[base + reg.offset] = regs[k];
        if (buffer) d.buffer?.forEach((word, i) => { if (word) memory[base + buffer.offset + i * 4] = word; });
        let commands;
        const nativeText = !!glyphs[index];
        if (draw && nativeText) {
          // Ship the current scanout, never the next page of VRAM. The native
          // renderer uses the same ROM generated by this instance's module.
          const scan = d.snapshot(cycle).state.scan as Uint32Array;
          const packed = new Uint8Array(glyphs[index].length + scan.byteLength);
          packed.set(glyphs[index]);
          packed.set(new Uint8Array(scan.buffer), glyphs[index].length);
          images[index] = packed.buffer;
        } else if (draw && canvas && render) {
          const ctx = new Canvas(canvas, image => images[index] = image);
          render.call(d.spec, ctx as unknown as OffscreenCanvasRenderingContext2D, d.snapshot(cycle));
          commands = ctx.commands;
        }
        return { name, registers, canvas, controls, base, irq, source, regs, nativeText, status: status?.(regs) ?? '', commands };
      });
      for (const bank of sim.banks.values()) {
        const { base, system } = bank.spec;
        if (base !== null && !system) bank.snapshot().forEach((word, i) => { if (word) memory[base + 4 * i] = word; });
      }
      return { json: JSON.stringify({ devices, memory, driver: bindings }), images };
    },
  };
}
