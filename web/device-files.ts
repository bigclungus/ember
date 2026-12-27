import { size, validate, type Board, type Connection, type Part } from './board.js';
import { templates } from './template-sources.js';

export function templatePart(p: Part, source: string): Connection {
  const settings: Record<string, number> = {};
  if (p.kind === 'Display') { settings.columns = p.x; settings.rows = p.y; }
  if (p.kind === 'Timer') settings.rate = p.x;
  if (p.kind === 'Keyboard') settings.capacity = p.x;
  return { label: p.kind, source, bytes: size(p), base: p.base, irq: p.irq, ports: {},
    ...(Object.keys(settings).length ? { settings } : {}) };
}

// The IDE is responsible for expanding presets and old boards. Neither the
// simulator nor the renderer looks up a template by label or file name.
export function expandDevices(board: Board, paths: Iterable<string>) {
  const generated = new Map<string,string>();
  if (!board.parts.length && !board.nodes?.some(n => n.source === 'Text720')) return generated;
  validate(board);
  const used = new Set([...paths, ...(board.nodes ?? []).map(n => n.source)].map(p => p.toLowerCase()));
  function allocate(label: string) {
    const base = '/' + label.toLowerCase();
    let path = base + '.ts';
    for (let i = 2; used.has(path); i++) path = base + '-' + i + '.ts';
    used.add(path);
    generated.set(path, templates[label]);
    return path;
  }
  const nodes = board.nodes ?? [];
  for (const node of nodes) {
    if (node.source !== 'Text720') continue;
    node.source = allocate('Text720');
    node.label = 'Text720';
  }
  board.nodes = [...board.parts.map(p => templatePart(p, allocate(p.kind))), ...nodes];
  board.parts = [];
  validate(board);
  return generated;
}
