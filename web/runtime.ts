import type { Binding, FunctionInfo } from './analysis.js';
import { location, stopReason, type Build } from './compiler.js';
import { displayWord, type Ty } from './types.js';
import { MEMORY_BYTES, STACK_BOTTOM, type Cpu } from './cpu.js';
import type { Program } from './assembler.js';
import {board,kinds,checkLayout} from './board.js';
export function loadImage(cpu: Cpu, assembled: Program, build?: Build, boardConfig = board) {
  const board = boardConfig;
  const { words } = assembled;
  if(board)checkLayout(board,assembled.memoryBytes,assembled.stackEnabled?assembled.stackBytes:0,words.length*4);
  if (!cpu.configure(assembled.memoryBytes, assembled.stackBytes)) throw Error("Invalid target memory layout.");
  if (assembled.stackEnabled && !cpu.enable_stack()) throw new Error('Could not enable stack.');
  for (const word of words) {
    if (!cpu.append(word)) throw new Error('Could not load program into memory.');
  }
  if(board){
    if(!cpu.board_init(board.base,board.hz,Math.floor(Date.now()/1000)))throw Error('Cannot reserve board I/O.');
    for(const p of board.parts){
      if(!cpu.board_attach(kinds.indexOf(p.kind)+1,p.base,p.irq,p.x,p.y))throw Error('Cannot connect '+p.kind);
    }
  }
  if (build?.analysis) {
    const symbols = new Map(assembled.symbols);
    for (const [name, fn] of build.analysis.functions) symbols.set(name.toUpperCase(), fn.entry);
    for (const name of build.analysis.globals.keys()) {
      const address = symbols.get(build.analysis.globalLabels.get(name)!.toUpperCase());
      if (address !== undefined) symbols.set(name.toUpperCase(), address);
    }
    assembled.symbols = symbols;
  }
}

export function instructionStatus(result: number, cpu: Cpu, length: number, build?: Build) {
  if (result === 13) {
    return 'Alignment fault. Word accesses require an address divisible by four.';
  }
  if (result === 12) {
    return (build && stopReason(build, cpu)) ?? 'Program halted. Load / reset to run again.';
  }
  if (result === 2) {
    return 'Invalid instruction in memory.';
  }
  if (result === 3) {
    return board?'Memory access fault. Check board addresses, word width and register permissions.':'Memory access fault (out of range or invalid device access).';
  }
  if (result === 10) {
    return 'Division by zero. EmberCPU state unchanged.';
  }
  if (result === 14) return 'Invalid interrupt vector. Check the handler address at 4 + 4 × n.';
  if (result === 15) return 'Cannot invoke INT inside an interrupt handler.';
  if (result === 11) {
    return 'IRET outside an interrupt handler.';
  }
  const stackErrors: Partial<Record<number, string>> = {
    5: 'Stack is not enabled.',
    6: 'Stack overflow.',
    7: 'Stack underflow.',
    8: 'Invalid stack pointer.',
    9: 'Invalid return address.',
  };
  if (stackErrors[result]) {
    return stackErrors[result];
  }
  if (cpu.parked()) return 'Waiting for interrupt.';
  if (result === 0 || cpu.pc() >>> 0 >= length) return 'Program finished.';
  return 'Stepped one instruction.';
}

export function inspectValue(
  cpu: Cpu,
  snapshot: Build | undefined,
  t: Ty,
  address: number,
  level = 0,
): string {
  if (level >= 4) return '…';
  if (t.record) {
    const tag = t.kind === 'enum' ? cpu.memory_read(address) >>> 0 : 0;
    const shape = t.shapes[tag];
    if (!shape) return 'invalid tag ' + tag;
    const name = t.kind === 'enum' ? shape.name : t.kind === 'tuple' ? '' : t.name;
    if (shape.form === 'unit') return name;
    const named = shape.form === 'fields';
    const fields = shape.fields
      .slice(0, 6)
      .map(
        (f) =>
          (named ? f.name + ': ' : '') + inspectValue(cpu, snapshot, f.type, address + f.offset, level + 1),
      );
    if (shape.fields.length > 6) fields.push('…');
    return (
      name +
      (named ? ' { ' : '(') +
      fields.join(', ') +
      (named ? ' }' : t.kind === 'tuple' && fields.length === 1 ? ',)' : ')')
    );
  }
  if (t.kind === '()') return '()';
  if (!t.size) return '0 bytes';
  const word = t.narrow ? cpu.memory_byte(address) : cpu.memory_read(address) >>> 0;
  if (t.callable)
    return (
      [...snapshot!.analysis!.functions.values()].find((fn) => fn.entry === word)?.node.text ?? 'fn @ ' + word
    );
  if (t.slice) return '@' + word + ' · size ' + (cpu.memory_read(address + 4) >>> 0);
  if (t.array) {
    if (t.element!.aggregate || t.element!.size !== 1) return '@' + address + ' · size ' + t.length;
    const items = Array.from({ length: Math.min(t.length!, 6) }, (_, i) =>
      displayWord(
        t.element!,
        t.element!.narrow ? cpu.memory_byte(address + i) : cpu.memory_read(address + i * t.stride),
      ),
    );
    return '[' + items.join(', ') + (t.length! > 6 ? ', …' : '') + ']';
  }
  return displayWord(t, word);
}

export interface SourceFrame {
  fn: FunctionInfo;
  pc: number;
  fp?: number;
  raw: boolean;
}

// Only follow Ember frames. Assembly can repurpose F or use an arbitrary
// stack layout, so guessing its caller could turn unrelated RAM into locals.
export function sourceFrames(cpu: Cpu, build: Build, limit = 128) {
  const frames: SourceFrame[] = [];
  const functions = [...(build.analysis?.functions.values() ?? [])];
  const top = build.program?.memoryBytes ?? MEMORY_BYTES;
  const bottom = top - (build.program?.stackBytes ?? MEMORY_BYTES - STACK_BOTTOM);
  let pc = cpu.pc() >>> 0;
  let fp = cpu.register_f() >>> 0;
  while (frames.length < limit) {
    const fn = functions.find(f => f.entry <= pc && pc < f.end);
    if (!fn) break;
    const raw = fn.node.children.at(-1)?.kind === 'AsmBody';
    if (raw || pc < fn.frame || pc >= fn.exit) {
      frames.push({ fn, pc, raw });
      break;
    }
    if (fp < bottom || fp > top - 8 || fp % 4) break;
    frames.push({ fn, pc, fp, raw });
    const parent = cpu.memory_read(fp) >>> 0;
    if (parent <= fp) break;
    // The saved PC points just past the four-byte CALL. Its source line
    // and visible bindings belong to the call itself.
    pc = (cpu.memory_read(fp + 4) >>> 0) - 4;
    fp = parent;
  }
  return frames;
}

export function visibleBindings({fn, pc, fp}: SourceFrame) {
  const visible = new Map<string, Binding>();
  if (fp !== undefined) {
    for (const v of fn.variables) {
      if (pc >= v.from && pc < v.until) visible.set(v.node.text, v);
    }
  }
  return [...visible.values()];
}

export function staticBindings(build: Build) {
  const values = [];
  for (const [name, g] of build.analysis?.globals ?? []) {
    const label = build.analysis!.globalLabels.get(name);
    const address = label && build.program?.symbols.get(label.toUpperCase());
    if (typeof address === 'number' && g.declared) values.push({ name, type: g.declared, address });
  }
  return values;
}

export function localRows(cpu: Cpu, snapshot?: Build) {
  const rows: string[] = [];
  if (!snapshot) return rows;
  for (const frame of sourceFrames(cpu, snapshot)) {
    const name = frame.fn.node.text + '()';
    if (frame.raw) rows.push(name + '    asm fn · arguments in registers / stack');
    if (frame.fp === undefined) continue;
    rows.push(name + '    F = ' + frame.fp);
    for (const v of visibleBindings(frame)) {
      const value = inspectValue(cpu, snapshot, v.type, frame.fp + v.offset);
      rows.push('  ' + v.node.text + ': ' + v.type + ' = ' + value + '    ' + location(v));
    }
  }
  for (const { name, type, address } of staticBindings(snapshot)) {
    rows.push('static ' + name + ': ' + type + ' = ' + inspectValue(cpu, snapshot, type, address));
  }
  return rows;
}
