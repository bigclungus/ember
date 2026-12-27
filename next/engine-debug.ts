import type { LineAddresses, Program } from '../web/assembler.js';
import { ENTRY, faultReason, sourceSpan, type Build } from '../web/compiler.js';
import { cpuExports } from '../web/cpu.js';
import { stepDestination } from '../web/debugger.js';
import { instructionStatus, loadImage, sourceFrames, staticBindings, visibleBindings } from '../web/runtime.js';
import { cpuModule, disconnected } from '../web/toolchain.js';
import type { Ty } from '../web/types.js';
import { describe } from '../web/value.js';
import type { EngineRequest, EngineResult, Location, Variable } from './engine.js';

export const relative = (path: string) => path.replace(/^\//, '');
export const format = (d: Location & {message: string}) => `${d.path}:${d.line}:${d.col}  ${d.message}`;
export type Reply = Omit<EngineResult, 'id'>;

export function location(build: Build, entry: string, span: Parameters<typeof sourceSpan>[1]): Location {
  const {file, line, col} = sourceSpan(build, span);
  return {path: relative(!file || file === ENTRY ? entry : file), line, col};
}

// Keep the paused CPU independent of compiler requests. The module, image
// loader and source mapping are shared with the existing browser toolchain.
export class Execution {
  private readonly cpu = cpuExports(new WebAssembly.Instance(cpuModule, disconnected));
  private readonly assemblyLines: Uint32Array;
  private readonly targets = new Map<string, number[]>();
  private instructions = 0;
  private cycles = 0;

  constructor(
    private readonly entry: string,
    private readonly files: EngineRequest['files'],
    private readonly program: Program,
    addresses: LineAddresses,
    private readonly build?: Build,
  ) {
    loadImage(this.cpu, program, build);
    this.assemblyLines = new Uint32Array(program.words.length);
    // As on desktop, set one stop per source line per function. Generic
    // specializations can compile the same source at different addresses.
    const entries = new Set(Array.from(build?.analysis?.functions.values() ?? [], fn => fn.entry));
    const visited = new Set<string>();
    addresses.forEach((range, index) => {
      if (!range) return;
      const line = index + 1;
      this.assemblyLines.fill(line, range.start / 4, range.end / 4 + 1);
      if (build) this.targets.set('<assembly>:' + line, [range.start]);
      if (entries.has(range.start)) visited.clear();
      const at = this.at(range.start);
      if (!at) return;
      const key = at.path + ':' + at.line;
      if (visited.has(key)) return;
      visited.add(key);
      const targets = this.targets.get(key) ?? [];
      targets.push(range.start);
      this.targets.set(key, targets);
    });
  }

  private at(pc: number): Location | undefined {
    if (this.build) {
      const span = this.build.locations[pc];
      if (span?.line) return location(this.build, this.entry, span);
    } else {
      const line = this.assemblyLines[pc / 4];
      if (line) return {path: relative(this.entry), line, col: 1};
    }
  }

  readMemory(address: number, bytes: number): number[] {
    if (!Number.isSafeInteger(address) || !Number.isSafeInteger(bytes) || address < 0 || bytes < 1) return [];
    const length = Math.min(bytes, 256, this.program.memoryBytes - address);
    if (length <= 0) return [];
    return Array.from({length}, (_, offset) => this.cpu.memory_byte(address + offset));
  }

  // Only send the visible bindings and small, bounded previews. The CPU and
  // its RAM stay in the worker, even when inspecting recursive structures.
  private inspect(build: Build) {
    const cpu = this.cpu;
    const state = {cpu, build};
    let remaining = 512;
    const ancestors = new Set<string>();
    function variable(name: string, type: Ty, address: number, depth = 0): Variable {
      const info = describe(state, type, address);
      const key = type.name + '@' + address;
      const result: Variable = {
        name, ty: type.name, address, bytes: type.bytes,
        value: info.error ?? (info.text || (info.shape ? info.shape.fields.length + ' fields' : '')),
      };
      if (info.error || ancestors.has(key) || depth >= 4 || !remaining) return result;
      ancestors.add(key);
      function append(label: string, child: Ty, at: number) {
        remaining--;
        (result.children ??= []).push(variable(label, child, at, depth + 1));
      }
      if (info.shape) {
        for (const field of info.shape.fields.slice(0, 32)) {
          if (!remaining) break;
          append(field.name, field.type, address + field.offset);
        }
      } else if (info.target !== undefined && type.element && type.element.kind !== '()') {
        append('*' + name, type.element, info.target);
      } else if (info.size !== undefined && type.element) {
        for (let i = 0; i < Math.min(info.size, 32) && remaining; i++) {
          append('[' + i + ']', type.element, info.base + i * type.stride);
        }
      }
      ancestors.delete(key);
      return result;
    }
    const stack = sourceFrames(cpu, build).map(frame => ({
      name: frame.fn.node.text,
      location: this.at(frame.pc) ?? location(build, this.entry, frame.fn.node),
      locals: visibleBindings(frame).map(v => variable(v.node.text, v.type, frame.fp! + v.offset)),
    }));
    const statics = staticBindings(build).map(v => variable(v.name, v.type, v.address));
    return {stack, statics};
  }

  advance({action, entry, files, breakpoints}: EngineRequest, budget = 10_000_000): Reply {
    if (relative(entry) !== relative(this.entry) || (files !== this.files &&
      (Object.keys(this.files).length !== Object.keys(files).length ||
        Object.keys(this.files).some(path => this.files[path] !== files[path])))) {
      return {ok: false, output: 'The project changed. Start debugging again.'};
    }
    const stops = new Set<number>();
    for (const {path, line} of breakpoints ?? []) {
      for (const pc of this.targets.get(relative(path) + ':' + line) ?? []) stops.add(pc);
    }
    const cpu = this.cpu;
    const destination = action === 'into' || action === 'over' || action === 'out'
      ? stepDestination(action, cpu, this.build) : undefined;
    const end = this.assemblyLines.length * 4;
    const limit = this.instructions + budget;
    let pc = cpu.pc() >>> 0;
    // Continue must first execute the stopped instruction, even if its
    // address is still in the breakpoint set. A loop can hit it again.
    let pause = action === 'debug' ? 'Paused' : action === 'run' && stops.has(pc) ? 'Breakpoint' : '';
    let code = 1;
    while (!pause && pc < end && this.instructions < limit) {
      code = cpu.step();
      this.cycles++;
      this.instructions += cpu.retired();
      pc = cpu.pc() >>> 0;
      if (code !== 1 || cpu.parked() || pc >= end) break;
      if (stops.has(pc)) pause = 'Breakpoint';
      else if (action === 'step' || destination?.(pc) ||
        (!this.build && (action === 'into' || action === 'over'))) pause = 'Paused';
    }
    const registers = {
      a: cpu.register_a() >>> 0, b: cpu.register_b() >>> 0, c: cpu.register_c() >>> 0,
      d: cpu.register_d() >>> 0, e: cpu.register_e() >>> 0, f: cpu.register_f() >>> 0,
      sp: cpu.register_sp() >>> 0, s: cpu.register_s() >>> 0, cause: cpu.register_cause() >>> 0, pc,
    };
    const yielded = !pause && budget < 10_000_000 && this.instructions >= limit &&
      code === 1 && !cpu.parked() && pc < end;
    if (yielded) pause = 'Paused';
    const paused = !!pause && pc < end;
    const ok = paused || (!cpu.parked() &&
      (code === 0 || (code === 1 && pc >= end) || (code === 12 && !this.build?.faults.has(pc))));
    const reason = paused ? pause
      : code === 12 ? (this.build && faultReason(this.build, cpu)) ?? 'Program halted'
      : code === 1 && this.instructions === limit && pc < end ? 'Instruction limit reached.'
      : instructionStatus(code, cpu, end, this.build);
    // WFI parks with the PC already advanced to the next instruction.
    const at = cpu.parked() ? pc - 4 : pc;
    const source = this.at(at);
    const diagnostics = !ok && source ? [{...source, message: reason}] : [];
    const status = diagnostics.length ? format(diagnostics[0]) : reason;
    const values = Object.entries(registers).map(([name, value]) => name.toUpperCase() + ' = ' + value);
    const output = [
      status + '  ·  ' + this.instructions + (this.instructions === 1 ? ' instruction' : ' instructions'),
      values.slice(0, 6).join('    '),
      values.slice(6).join('    '),
    ].join('\n');
    return {
      ok, output, diagnostics, registers, paused, yielded, location: source,
      asm_line: this.assemblyLines[at / 4] || undefined,
      instructions: this.instructions, cycles: this.cycles, top: this.program.memoryBytes,
      stack_bottom: this.program.stackEnabled ? this.program.memoryBytes - this.program.stackBytes : undefined,
      labels: action === 'run' || action === 'debug' ? Object.fromEntries(this.program.symbols) : undefined,
      ...(this.build ? this.inspect(this.build) : {stack: [], statics: []}),
    };
  }
}
