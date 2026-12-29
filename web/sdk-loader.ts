import * as sdk from './sdk.js';
import type { DeviceSpec } from './sdk.js';
import type { Board } from './board.js';

async function compiler(): Promise<typeof import('typescript')> {
  const url = new URL('sdk-typescript.js', import.meta.url);
  url.search = new URL(import.meta.url).search;
  return (await import(url.href)).default;
}

// The board editor shares the syntax check without executing peripheral code.
export function transpileDevice(ts: typeof import('typescript'), source: string, code: string) {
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
  return result.outputText;
}

export async function definitions(board: Board, sources: Map<string, string>) {
  const specs: DeviceSpec[] = [];
  for (const { source, settings } of board.nodes ?? []) {
    const code = sources.get(source);
    if (code === undefined) throw Error('Missing workspace peripheral ' + source);
    const ts = await compiler();
    const output = transpileDevice(ts, source, code);
    const exports: { default?: DeviceSpec } = {};
    new Function('exports', 'require', output)(exports, (name: string) => {
      if (!/^\.\/sdk(?:\.js)?$/.test(name)) throw Error('Import only from ./sdk');
      return { ...sdk, settings: Object.freeze({ ...settings }) };
    });
    if (!exports.default) throw Error(source + ' needs export default definePeripheral({...})');
    specs.push(exports.default);
  }
  return specs;
}

export const counterSource = `import { clock, definePeripheral, irqLine, ro32, rw32, w1c32 } from './sdk';

// A 10 Hz counter. The CPU can pause it, read the count and acknowledge ticks.
// Connect an IRQ line in Hardware to receive interrupts, or poll pending.
export default definePeripheral({
  name: 'Counter',

  // Offsets are bytes from the base address chosen in Hardware.
  registers: {
    enable:  rw32(0, 1), // Read/write. Start enabled. Write 0 to pause.
    count:   ro32(4),    // Read-only. Number of ticks since reset.
    pending: w1c32(8),   // Write 1 to clear the pending interrupt.
  },

  clocks: { timer: clock(10) }, // One tick every 100 ms of simulated time.
  irq: irqLine(),
  ports: {}, // No memory bank is needed. All CPU access uses registers.

  // Private state is separate from the registers visible to the CPU.
  initial() {
    return { taps: 0 };
  },

  // Hold the interrupt line high until the CPU acknowledges it.
  comb({ regs }) {
    return { irq: regs.pending !== 0 };
  },

  // Read the old values from regs. Changes to nextRegs and next commit together.
  risingEdge({ edges, regs, nextRegs, next, input }) {
    // A tap at (0, 0) sends zero, which is still a valid input.
    if (input !== undefined) next.taps++;

    // A register write or a tap can also trigger this callback.
    if (!edges.has('timer') || regs.enable === 0) return;

    nextRegs.count = regs.count + 1;
    nextRegs.pending = 1;
  },

  // Rendering receives a snapshot. Drawing never advances the counter.
  canvas: { width: 320, height: 64 },
  render(ctx, { regs, state }) {
    ctx.fillStyle = '#101929';
    ctx.fillRect(0, 0, 320, 64);

    ctx.fillStyle = '#71e5bf';
    ctx.font = '18px monospace';
    ctx.fillText(regs.count + ' ticks / ' + state.taps + ' taps', 12, 38);
  },
});
`;

export function counterDemo(base: number) {
  return `// Counter register offsets match the definitions in the TypeScript example.
// This program polls the pending bit, so no interrupt handler is required.
static ticks: Uint = 0;

fn main() {
  let base = 0x${base.toString(16).toUpperCase()};
  let count = (base + 4) as *Uint;
  let pending = (base + 8) as *Uint;

  loop {
    if *pending != 0 {
      ticks = *count;
      *pending = 1;  // Writing a one clears this tick's pending bit.
    }
  }
}
`;
}

// Existing inline assembly gives each call exactly one observable word access.
export function driver(b: Board, specs: DeviceSpec[]) {
  const lines = [
    `mod std {
  mod mmio {
    /// Read one aligned 32-bit register exactly once.
    fn read32(address: Uint): Word {
      asm(a = address) -> a { mov a, [a] } as Word
    }
    /// Write one aligned 32-bit register exactly once.
    fn write32(address: Uint, value: Word) {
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
        lines.push('  fn read_' + name + '(): Word { ::std::mmio::read32(' + addr + ') }');
      if (r.access !== 'ro')
        lines.push('  fn write_' + name + '(v: Word) { ::std::mmio::write32(' + addr + ', v) }');
    }
    lines.push('}');
  });
  for (const m of b.banks ?? [])
    if (m.base !== null) lines.push('fn bank_' + m.name + '(): Uint { ' + m.base + ' }');
  return lines.join('\n') + '\n';
}

// Extract the literal object from the syntax tree. Never evaluate workspace code here.
async function declaration(code: string, key: 'registers' | 'ports') {
  const ts = await compiler();
  const file = ts.createSourceFile('device.ts', code, ts.ScriptTarget.Latest, true);
  function visit(node: import('typescript').Node): import('typescript').ObjectLiteralExpression | undefined {
    if (ts.isCallExpression(node) && node.expression.getText(file) === 'definePeripheral') {
      const spec = node.arguments[0];
      if (!spec || !ts.isObjectLiteralExpression(spec)) return;
      for (const prop of spec.properties) {
        if (
          ts.isPropertyAssignment(prop) &&
          (ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name)) &&
          prop.name.text === key &&
          ts.isObjectLiteralExpression(prop.initializer)
        )
          return prop.initializer;
      }
      return;
    }
    return ts.forEachChild(node, visit);
  }
  const properties = visit(file)?.properties ?? [];
  const entries = properties.flatMap((p) => {
    if (!ts.isPropertyAssignment(p) || !ts.isCallExpression(p.initializer)) return [];
    if (!ts.isIdentifier(p.name) && !ts.isStringLiteral(p.name)) return [];
    const call = p.initializer;
    const args = call.arguments.map((a) => (ts.isNumericLiteral(a) ? Number(a.text) : undefined));
    const comment = /^[ \t]*,?[ \t]*\/\/[ \t]*([^\r\n]*)/.exec(code.slice(p.end, p.end + 512))?.[1]?.trim();
    return [{ name: p.name.text, fn: call.expression.getText(file), args, comment }];
  });
  return { entries, total: properties.length };
}

export async function declaredPorts(code: string) {
  const { entries } = await declaration(code, 'ports');
  const ports = new Map<string, number>();
  for (const { fn, args, name } of entries) if (fn === 'ramPort') ports.set(name, args[1] ?? 4);
  return ports;
}

export async function declaredRegisters(code: string) {
  const { entries, total } = await declaration(code, 'registers');
  const modes = new Map<string, sdk.Register['access']>([
    ['ro32', 'ro'],
    ['rw32', 'rw'],
    ['wo32', 'wo'],
    ['w1c32', 'w1c'],
  ]);
  const rows = entries.flatMap(({ name, fn, args, comment }) => {
    const access = modes.get(fn),
      offset = args[0];
    if (!access || offset === undefined || !Number.isSafeInteger(offset) || offset % 4) return [];
    const reset = args.length < 2 ? 0 : args[1];
    return [{ name, access, offset, reset, description: comment || '' }];
  });
  rows.sort((a, b) => a.offset - b.offset);
  return { rows, partial: rows.length !== total };
}
