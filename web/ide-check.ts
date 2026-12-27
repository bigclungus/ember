// Dedicated worker. No device scripts, live debugger state or dependency fetches.
import { compile, type Build } from './compiler.js';
import { assemble, type Program } from './assembler.js';
import { cpuExports } from './cpu.js';
import { cpuModule, disconnected } from './toolchain.js';
import { instructionStatus, loadImage } from './runtime.js';

type Input = { entry?: string; source: string; language: string; files: [string, string][] };

function simulate(program: Program, build?: Build) {
  const cpu = cpuExports(new WebAssembly.Instance(cpuModule, disconnected));
  loadImage(cpu, program, build);
  const end = program.words.length * 4;
  let steps = 0, code = 1;
  while ((cpu.pc() >>> 0) < end && steps < 1_000_000) {
    code = cpu.step();
    steps++;
    if (code !== 1 || cpu.parked()) break;
  }
  const status = code === 1 && !cpu.parked() && (cpu.pc() >>> 0) < end
    ? 'Simulation instruction limit reached.'
    : instructionStatus(code, cpu, end, build);
  return [
    'Isolated CPU (no peripherals) · ' + status + ' · ' + steps + ' steps',
    'PC=' + (cpu.pc() >>> 0) + ' SP=' + (cpu.register_sp() >>> 0),
    'A=' + (cpu.register_a() >>> 0) + ' B=' + (cpu.register_b() >>> 0) + ' C=' + (cpu.register_c() >>> 0),
    'D=' + (cpu.register_d() >>> 0) + ' E=' + (cpu.register_e() >>> 0) + ' F=' + (cpu.register_f() >>> 0),
  ].join('\n');
}

export function check({ entry, source, language, files }: Input): string {
  const project = language === 'build' || language === 'run';
  const workspace = new Map(files);
  if (project) {
    if (!entry || !workspace.has(entry) || !/\.(?:mbr|ember|asm|s|emberasm)$/i.test(entry))
      return 'Select a shared Ember or EmberASM entry path.';
    source = workspace.get(entry)!;
    workspace.delete(entry);
    for (const path of workspace.keys()) {
      if (/\.(?:ts|asm|s|emberasm)$/i.test(path) || path === '/board.toml' || path === '/board.json')
        workspace.delete(path);
    }
  }
  if (project ? /\.(?:asm|s|emberasm)$/i.test(entry!) : /asm/i.test(language)) {
    const program = assemble(source);
    return language === 'run' ? simulate(program) : 'Assembled ' + program.words.length + ' words';
  }
  const b = compile(source, workspace, undefined, entry);
  if (b.missing) return 'Dependency unavailable in scratch build';
  if (b.diagnostics.length) return b.diagnostics.slice(0, 8).map((d) => d.message).join('\n');
  if (language === 'run') return b.program ? simulate(b.program, b) : 'Select an executable entry.';
  return 'Compiled. EmberASM excerpt\n' + (b.assembly ?? '').slice(0, 3000);
}

if (typeof self !== 'undefined') {
  self.onmessage = (event: MessageEvent<Input>) => {
    try { postMessage(check(event.data).slice(0, 4000)); }
    catch (e) { postMessage(String(e).slice(0, 4000)); }
  };
  // Wait for WebAssembly instantiation before accepting the first message.
  postMessage(null);
}
