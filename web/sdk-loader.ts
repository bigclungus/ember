import * as sdk from './sdk.js';
import { text720 } from './text720.js';
import type { DeviceSpec } from './sdk.js';
import type { Board } from './board.js';

export async function definitions(board: Board, sources: Map<string, string>) {
  const specs: DeviceSpec[] = [];
  for (const { source } of board.nodes ?? []) {
    if (source === 'Text720') {
      specs.push(text720 as unknown as DeviceSpec);
      continue;
    }
    const code = sources.get(source);
    if (code === undefined) throw Error('Missing workspace peripheral ' + source);
    // Lazy, worker-only TypeScript compiler. No URL resolution for module imports.
    const url = new URL('sdk-typescript.js', import.meta.url);
    url.search = new URL(import.meta.url).search;
    const ts: typeof import('typescript') = (await import(url.href)).default;
    const result = ts.transpileModule(code, {
      fileName: source,
      reportDiagnostics: true,
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    });
    const err = result.diagnostics?.find((d) => d.category === ts.DiagnosticCategory.Error);
    if (err) {
      const at = err.file?.getLineAndCharacterOfPosition(err.start ?? 0);
      throw Error(
        source + ':' + ((at?.line ?? 0) + 1) + ' ' + ts.flattenDiagnosticMessageText(err.messageText, ' '),
      );
    }
    const exports: { default?: DeviceSpec } = {};
    new Function('exports', 'require', result.outputText)(exports, (name: string) => {
      if (!/^\.\/sdk(?:\.js)?$/.test(name)) throw Error('Import only from ./sdk');
      return sdk;
    });
    if (!exports.default) throw Error(source + ' needs export default definePeripheral({...})');
    specs.push(exports.default);
  }
  return specs;
}

export const counterSource = `import { definePeripheral, clock, rw32, ro32, w1c32, irqLine } from './sdk';

export default definePeripheral({
  name: 'Counter',
  registers: { enable: rw32(0, 1), count: ro32(4), pending: w1c32(8) },
  clocks: { timer: clock(10) }, ports: {}, irq: irqLine(),
  initial: () => ({ clicks: 0 }),
  comb({ regs }) { return { irq: !!regs.pending }; },
  risingEdge({ edges, regs, nextRegs, next, input }) {
    if (input !== undefined) next.clicks++;
    if (edges.has('timer') && regs.enable) {
      nextRegs.count = regs.count + 1;
      nextRegs.pending |= 1;
    }
  },
  canvas: { width: 320, height: 64 },
  render(ctx, { regs, state }) {
    ctx.fillStyle = '#101929';
    ctx.fillRect(0, 0, 320, 64);
    ctx.fillStyle = '#71e5bf';
    ctx.font = '18px monospace';
    ctx.fillText(regs.count + ' ticks / ' + state.clicks + ' taps', 12, 38);
  }
});
`;

// Existing inline assembly gives each call exactly one observable word access.
export function driver(b: Board, specs: DeviceSpec[]) {
  const lines = [
    `mod std {
  mod mmio {
    /// Read one aligned 32-bit register exactly once.
    fn read32(address: Uint): Uint {
      asm(a = address) -> a { mov a, [a] }
    }
    /// Write one aligned 32-bit register exactly once.
    fn write32(address: Uint, value: Uint) {
      asm(a = address, b = value) { mov [a], b }
    }
  }
}`,
  ];
  specs.forEach((d, i) => {
    const node = b.nodes![i];
    lines.push('mod device' + i + ' {', '  fn base(): Uint { ' + node.base + ' }');
    if (node.irq < 256) lines.push('  fn irq(): Uint { ' + node.irq + ' }');
    for (const [name, r] of Object.entries(d.registers)) {
      const addr = node.base + r.offset;
      if (r.access !== 'wo')
        lines.push('  fn read_' + name + '(): Uint { ::std::mmio::read32(' + addr + ') }');
      if (r.access !== 'ro')
        lines.push('  fn write_' + name + '(v: Uint) { ::std::mmio::write32(' + addr + ', v) }');
    }
    lines.push('}');
  });
  for (const m of b.banks ?? [])
    if (m.base !== null) lines.push('fn bank_' + m.name + '(): Uint { ' + m.base + ' }');
  return lines.join('\n') + '\n';
}
