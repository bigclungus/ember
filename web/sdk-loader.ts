import * as sdk from './sdk.js';
import { text720 } from './text720.js';
import type { DeviceSpec } from './sdk.js';
import type { Board } from './board.js';

async function compiler(): Promise<typeof import('typescript')> {
  const url = new URL('sdk-typescript.js', import.meta.url);
  url.search = new URL(import.meta.url).search;
  return (await import(url.href)).default;
}
export async function definitions(board: Board, sources: Map<string, string>) {
  const specs: DeviceSpec[] = [];
  for (const { source } of board.nodes ?? []) {
    if (source === 'Text720') {
      specs.push(text720 as unknown as DeviceSpec);
      continue;
    }
    const code = sources.get(source);
    if (code === undefined) throw Error('Missing workspace peripheral ' + source);
    const ts = await compiler();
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

// Read literal port declarations for the editor without evaluating workspace code.
// Dynamic definitions can still be wired by name.
export async function declaredPorts(code: string) {
  const ts = await compiler();
  const file = ts.createSourceFile('device.ts', code, ts.ScriptTarget.Latest, true);
  const ports = new Map<string, number>();
  function visit(node: import('typescript').Node) {
    if (ts.isCallExpression(node) && node.expression.getText(file) === 'definePeripheral') {
      const spec = node.arguments[0];
      if (!spec || !ts.isObjectLiteralExpression(spec)) return;
      for (const prop of spec.properties) {
        if (
          !ts.isPropertyAssignment(prop) ||
          prop.name.getText(file) !== 'ports' ||
          !ts.isObjectLiteralExpression(prop.initializer)
        )
          continue;
        for (const p of prop.initializer.properties) {
          if (!ts.isPropertyAssignment(p) || !ts.isCallExpression(p.initializer)) continue;
          if (!ts.isIdentifier(p.name) && !ts.isStringLiteral(p.name)) continue;
          const call = p.initializer;
          if (call.expression.getText(file) !== 'ramPort') continue;
          const bytes = call.arguments[1];
          ports.set(p.name.text, bytes && ts.isNumericLiteral(bytes) ? Number(bytes.text) : 4);
        }
      }
    } else ts.forEachChild(node, visit);
  }
  visit(file);
  return ports;
}
