// Public API for a single workspace peripheral module. Addresses are in bytes.
export type Register = { offset: number; reset: number; access: 'rw' | 'ro' | 'w1c' | 'wo' };
const reg =
  (access: Register['access']) =>
  (offset: number, reset = 0): Register => ({ access, offset, reset });
export const rw32 = reg('rw'),
  ro32 = reg('ro'),
  w1c32 = reg('w1c'),
  wo32 = reg('wo');
export const ramPort = (width: 16 | 32 = 32, bytes = 4) => ({ width, bytes });
export const clock = (hz: number) => ({ hz });
export const irqLine = () => ({ level: true as const });
// Numeric parameters from this instance's [nodes.settings] table in board.toml.
export const settings: Readonly<Record<string, number>> = {};
export type Controls = {
  keyboard?: boolean;
  switches?: { pins: string; direction: string };
  tone?: { frequency: string; enabled: string; wave: OscillatorType };
};
type Registers = Record<string, Register>;
type Ports = Record<string, ReturnType<typeof ramPort>>;
type Clocks = Record<string, ReturnType<typeof clock>>;
type Values<R> = { [K in keyof R]: number };
export interface MemoryPort {
  readonly busy: boolean;
  // One outstanding burst. take() returns undefined until every beat completes.
  read(offset: number, beats?: number): void;
  write(offset: number, values: number | Uint32Array): void;
  take(): Uint32Array | undefined;
}
export interface Snapshot<S, R, P> {
  readonly state: Readonly<S>;
  readonly regs: Readonly<Values<R>>;
  readonly memory: { readonly [K in keyof P]: Readonly<Uint32Array> };
  readonly cycles: number;
  readonly buffer?: Readonly<Uint32Array>;
}
export interface Peripheral<S extends object, R extends Registers, P extends Ports, C extends Clocks> {
  name: string;
  ports: P;
  clocks: C;
  irq?: ReturnType<typeof irqLine>;
  registers: R;
  initial(): S;
  comb?(ctx: { state: Readonly<S>; regs: Readonly<Values<R>> }): { irq?: boolean; read?: Partial<Values<R>> };
  risingEdge?(ctx: {
    state: Readonly<S>;
    next: S;
    regs: Readonly<Values<R>>;
    nextRegs: Values<R>;
    ports: { [K in keyof P]: MemoryPort };
    edges: ReadonlySet<keyof C>;
    cycles: number;
    read?: keyof R;
    write?: { name: keyof R; value: number };
    input?: number;
  }): void;
  // Optional aligned, CPU-visible word array. Its contents are included in render snapshots.
  buffer?: { offset: number; words: number };
  controls?: Controls;
  status?(regs: Readonly<Values<R>>): string;
  canvas?: { width: number; height: number };
  render?(ctx: OffscreenCanvasRenderingContext2D, snapshot: Snapshot<S, R, P>): void;
}
export function definePeripheral<S extends object, R extends Registers, P extends Ports, C extends Clocks>(
  spec: Peripheral<S, R, P, C>,
) {
  return spec;
}
export type DeviceSpec = Peripheral<Record<string, unknown>, Registers, Ports, Clocks>;
