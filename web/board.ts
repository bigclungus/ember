// The selected board belongs to this browser. Source code can only use it.
export const kinds = ['Keyboard', 'Display', 'GPIO', 'Timer', 'Speaker', 'RTC'] as const;
export type Kind = (typeof kinds)[number];
export interface Part {
  kind: Kind;
  base: number;
  irq: number;
  x: number;
  y: number;
}
export interface Board {
  version: 1;
  base: number;
  hz: number;
  parts: Part[];
}
export const hex = (n: number) => '0x' + n.toString(16).toUpperCase().padStart(5, '0');
const key = 'ember.hardware.v1';
export const wired = (k: Kind) => k !== 'Speaker' && k !== 'Display';
export function size(p: Part) {
  return p.kind === 'Display'
    ? 16 + 4 * p.x * p.y
    : { Keyboard: 16, GPIO: 28, Timer: 20, Speaker: 8, RTC: 24 }[p.kind];
}
export function part(kind: Kind, base: number, irq = 256): Part {
  return {
    kind,
    base,
    irq,
    x: kind === 'Keyboard' ? 32 : kind === 'Display' ? 40 : kind === 'Timer' ? 1000 : 0,
    y: kind === 'Display' ? 12 : 0,
  };
}
export const starter = (): Board => ({
  version: 1,
  base: 0xe0000,
  hz: 50000,
  parts: [
    part('Keyboard', 0xe0000, 1),
    part('Display', 0xe1000),
    part('GPIO', 0xe2000, 2),
    part('Timer', 0xe2100, 3),
    part('Speaker', 0xe2200),
    part('RTC', 0xe2300, 4),
  ],
});
function between(n: number, a: number, b: number) {
  return Number.isInteger(n) && n >= a && n <= b;
}
export function validate(b: Board) {
  if (!b || b.version !== 1 || !Array.isArray(b.parts) || b.parts.length > 32)
    throw Error('Expected a version 1 board with up to 32 devices.');
  if (!between(b.hz, 1, 10000000)) throw Error('Board frequency must be 1 through 10,000,000 Hz.');
  if (!between(b.base, 4, 1048572) || b.base % 4)
    throw Error('I/O start must be a positive, word-aligned byte address.');
  const lines = new Set<number>();
  let end = b.base;
  for (const p of [...b.parts].sort((a, b) => a.base - b.base)) {
    if (!kinds.includes(p.kind) || !Number.isInteger(p.x) || !Number.isInteger(p.y))
      throw Error('Invalid device settings.');
    if (!between(p.base, b.base, 1048572) || p.base % 4)
      throw Error(p.kind + ' needs a word-aligned address at or above the I/O start.');
    if (p.kind === 'Keyboard' && !between(p.x, 1, 1024)) throw Error('FIFO capacity must be 1 through 1024.');
    if (p.kind === 'Timer' && !between(p.x, 1, 10000000))
      throw Error('Timer rate must be 1 through 10,000,000 Hz.');
    if (p.kind === 'Display' && (!between(p.x, 1, 160) || !between(p.y, 1, 80)))
      throw Error('Display dimensions must be 1–160 columns and 1–80 rows.');
    if (p.base < end) throw Error(p.kind + ' at ' + hex(p.base) + ' overlaps another device.');
    end = p.base + size(p);
    if (end > 1048576) throw Error(p.kind + ' exceeds the address space.');
    if (!between(p.irq, 0, 256) || (!wired(p.kind) && p.irq !== 256))
      throw Error('Use IRQ 0 through 255 or leave it blank for polling.');
    if (p.irq < 256) {
      if (lines.has(p.irq)) throw Error('IRQ ' + p.irq + ' is already connected.');
      lines.add(p.irq);
    }
  }
  return b;
}
function restore() {
  try {
    const raw = localStorage.getItem(key);
    return raw ? validate(JSON.parse(raw)) : undefined;
  } catch {
    return undefined;
  }
}
export let board: Board | undefined = restore();
export function selectBoard(next?: Board) {
  if (next) localStorage.setItem(key, JSON.stringify(validate(next)));
  else localStorage.removeItem(key);
  board = next;
}
export function checkLayout(b: Board, top: number, stack: number, bytes: number, legacy: boolean) {
  if (legacy) throw Error('Board active. Remove @io declarations or choose Source devices in Hardware.');
  if (bytes > b.base) throw Error('The program overlaps board I/O at ' + hex(b.base) + '.');
  if (b.base >= top - stack || b.parts.some((p) => p.base + size(p) > top - stack))
    throw Error(
      'Board I/O exceeds available memory or overlaps the stack. Check Hardware and memory settings.',
    );
}
