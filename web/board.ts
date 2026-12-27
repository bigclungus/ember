import { Op, toml } from './toolchain.js';

// The IDE selects a board for the current workspace. Programs can only use it.
export const kinds = ['Keyboard', 'Display', 'GPIO', 'Timer', 'Speaker', 'RTC'] as const;
export type Kind = (typeof kinds)[number];
export interface Part {
  kind: Kind;
  base: number;
  irq: number;
  x: number;
  y: number;
}
export interface Connection {
  source: string;
  label?: string;
  settings?: Record<string,number>;
  base: number;
  bytes: number;
  irq: number;
  ports: Record<string, string>;
}
export interface Bank {
  name: string;
  // null for local memory. System banks alias CPU RAM below the I/O window.
  base: number | null;
  system: boolean;
  bytes: number;
  latency: number;
  lanes: number;
  interval: number;
  policy: 'round-robin' | 'priority';
}
export interface Board {
  nodes?: Connection[];
  banks?: Bank[];
  version: 1;
  base: number;
  hz: number;
  parts: Part[];
}
export const hex = (n: number) => '0x' + n.toString(16).toUpperCase().padStart(5, '0');
export const legacyBoardKey = 'ember.hardware.v1';
export const boardPath = '/board.toml';
export const legacyBoardPath = '/board.json';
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
export const emptyBoard = (): Board => ({
  version: 1,
  base: 0xe0000,
  hz: 50000,
  parts: [],
  nodes: [],
  banks: [],
});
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
  if (!between(b.hz, 1, 100000000)) throw Error('Board frequency must be 1 through 100,000,000 Hz.');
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
  const nodes = b.nodes ?? [],
    banks = b.banks ?? [];
  if (!Array.isArray(nodes) || !Array.isArray(banks) || nodes.length > 32 || banks.length > 16)
    throw Error('Up to 32 SDK devices and 16 memory banks per board.');
  const ranges = b.parts.map((p) => ({ base: p.base, bytes: size(p) }));
  const names = new Set<string>();
  const shared: { start: number; end: number }[] = [];
  for (const m of banks) {
    if (
      typeof m.name !== 'string' ||
      typeof m.system !== 'boolean' ||
      !/^[a-zA-Z]\w*$/.test(m.name) ||
      names.has(m.name)
    )
      throw Error('Use unique memory bank names.');
    names.add(m.name);
    if (
      !between(m.latency, 1, 1000000) ||
      !between(m.lanes, 1, 2) ||
      !between(m.interval, 1, 1000000) ||
      !['round-robin', 'priority'].includes(m.policy) ||
      !between(m.bytes, 4, 1048576) ||
      m.bytes % 4
    )
      throw Error('Invalid memory timing or byte size for ' + m.name);
    if (m.system) {
      if (m.base === null || !between(m.base, 0, b.base - m.bytes) || m.base % 4)
        throw Error('Shared RAM must be word aligned below I/O start.');
      const start = m.base,
        end = start + m.bytes;
      if (shared.some((r) => start < r.end && r.start < end)) throw Error('Overlapping shared RAM windows.');
      shared.push({ start, end });
    } else if (m.base !== null) ranges.push({ base: m.base, bytes: m.bytes });
  }
  for (const n of nodes) {
    if (
      typeof n.source !== 'string' ||
      (n.source !== 'Text720' && (!/^\/[^\\\0]+\.ts$/i.test(n.source) ||
        n.source.slice(1).split('/').some(part => !part || part === '.' || part === '..'))) ||
      !n.ports ||
      typeof n.ports !== 'object' ||
      Object.values(n.ports).some((v) => !names.has(v))
    )
      throw Error('Check peripheral paths and connect ports to existing banks.');
    if (n.label !== undefined && typeof n.label !== 'string') throw Error('Invalid peripheral label.');
    if (n.settings !== undefined && (!n.settings || Array.isArray(n.settings) || typeof n.settings !== 'object' ||
      Object.values(n.settings).some(value => !Number.isSafeInteger(value)))) throw Error('Use integer peripheral parameters.');
    if (!between(n.irq, 0, 256) || lines.has(n.irq)) throw Error('Check SDK interrupt wiring.');
    if (n.irq < 256) lines.add(n.irq);
    if (n.source === 'Text720') {
      if (n.bytes < 128) throw Error('Text720 needs 128 bytes for its registers.');
      const video = banks.find((m) => m.name === n.ports.vram);
      if (!video || video.bytes < 14400)
        throw Error('Connect Text720.vram to a bank of at least 14,400 bytes.');
    }
    ranges.push(n);
  }
  end = b.base;
  for (const { base, bytes } of ranges.sort((a, b) => a.base - b.base)) {
    if (!between(base, b.base, 1048572) || base % 4 || !between(bytes, 4, 1048576 - base) || bytes % 4)
      throw Error('Use word-aligned addresses and sizes within the I/O window.');
    if (base < end) throw Error('Overlapping board windows at ' + hex(base));
    end = base + bytes;
  }
  return b;
}
// Board paths use the same leading slash as the workspace file map.
export function parseBoard(text: string): Board {
  try {
    const raw = text.replace(/^\uFEFF/, '').trimStart();
    if (raw.startsWith('{')) return validate(JSON.parse(raw));
    const parsed = toml<Board>(Op.ParseToml, raw);
    // TOML has no null. An unmapped private bank omits base.
    for (const bank of parsed.banks ?? []) if (!bank.system && !('base' in bank)) Object.assign(bank, { base: null });
    return validate(parsed);
  } catch (error) {
    throw Error('Invalid board file. ' + (error instanceof Error ? error.message : String(error)));
  }
}
export function boardText(value: Board): string {
  const encoded = JSON.stringify(validate(value), (key, v) => key === 'base' && v === null ? undefined : v);
  return toml<string>(Op.WriteToml, encoded);
}
export function playgroundBoard(): Board | undefined {
  if (typeof window === 'undefined') return undefined;
  try {
    const raw = window.localStorage.getItem(legacyBoardKey);
    if (raw) return parseBoard(raw);
  } catch {
    // Storage can be unavailable in private browsing.
  }
  return starter();
}
export let board: Board | undefined;
// Folder changes must not modify the browser workspace or the legacy playground.
export function activateBoard(next?: Board) {
  board = next && validate(next);
}
export function selectBoard(next?: Board) {
  if (next) localStorage.setItem(legacyBoardKey, JSON.stringify(validate(next)));
  else localStorage.removeItem(legacyBoardKey);
  board = next;
}
export function checkLayout(b: Board, top: number, stack: number, bytes: number) {
  if (bytes > b.base) throw Error('The program overlaps board I/O at ' + hex(b.base) + '.');
  if (
    b.base >= top - stack ||
    b.parts.some((p) => p.base + size(p) > top - stack) ||
    b.nodes?.some((n) => n.base + n.bytes > top - stack) ||
    b.banks?.some((m) => m.base !== null && m.base + m.bytes > top - stack)
  )
    throw Error(
      'Board I/O exceeds available memory or overlaps the stack. Check Hardware and memory settings.',
    );
}
