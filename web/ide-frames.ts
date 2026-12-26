import { sourceSpan, type Build } from './compiler.js';
import type { Cpu } from './cpu.js';
import { sourceFrames, staticBindings, visibleBindings, type SourceFrame } from './runtime.js';
import type { Ty } from './types.js';
import { describe } from './value.js';

function el<K extends keyof HTMLElementTagNameMap>(kind: K, cls: string, text = '') {
  const item = document.createElement(kind);
  item.className = cls;
  item.textContent = text;
  return item;
}

const frameId = ({fn, fp}: SourceFrame) => fn.entry + '@' + fp;
const hint = (text: string) => el('div', 'debug-hint', text);

export function frameInspector(
  fileFor: (file?: string) => string,
  navigate: (path: string, line: number, col: number) => void,
  inspect: (address: number, bytes: number) => void,
) {
  const stack = document.getElementById('frames')!;
  const locals = document.getElementById('locals')!;
  const statics = document.getElementById('statics')!;
  const selectedName = document.getElementById('selected-frame')!;
  const staticPanel = statics.closest('details')!;
  const localPanel = locals.closest('details')!;
  const expanded = new Set<string>();
  const counts = new Map<string, number>();
  let selected = '';
  let lastUpdate = 0;
  let state: {cpu: Cpu; build: Build} | undefined;

  // Disclosure paths belong to a specific call (even during recursion).
  // Read a pointer's target only on expansion, from the actual debugger CPU.
  function variable(key: string, name: string, type: Ty, at: number, path: string[], offset?: number) {
    const info = describe(state!, type, at);
    const id = type.name + '@' + at;
    const error = info.error ?? (path.includes(id) ? 'Cycle to @' + at : path.length >= 32 ? 'Depth limit' : '');
    const box = el('details', 'debug-var');
    const head = el('summary', 'var-line');
    head.title = 'Inspect ' + name + ' at ' + at;
    const fields = info.shape?.fields;
    let value = info.text;
    if (fields && type.kind !== 'enum' && fields.length)
      value = fields.length + (fields.length === 1 ? ' field' : ' fields');
    if (info.size !== undefined && !info.error) {
      value = type.element?.kind === 'char' ? info.preview
        : info.size + (info.size === 1 ? ' item' : ' items');
    }
    head.append(el('span', 'var-name', name), el('span', 'var-type', type.name),
      el('span', error ? 'var-data bad' : 'var-data', error || value));
    box.append(head);
    function open() {
      const parent = [...path, id];
      const body = el('div', 'var-body');
      const meta = el('div', 'var-location');
      const pos = el('button', 'var-address', '@' + at);
      pos.title = 'Show ' + name + ' in memory at ' + at;
      pos.setAttribute('aria-label', pos.title);
      pos.disabled = !!info.error || !type.bytes;
      pos.onclick = () => inspect(at, type.bytes);
      meta.append(pos, el('span', '', type.bytes + ' B'));
      if (offset !== undefined) meta.append(el('span', '', 'F ' + (offset < 0 ? '− ' : '+ ') + Math.abs(offset)));
      if (type.slice && info.base !== undefined) {
        const base = info.base;
        const data = el('button', 'var-address', 'ptr @' + base);
        data.title = 'Show ' + name + ' elements in memory at ' + base;
        data.disabled = !info.size || !type.stride;
        data.onclick = () => inspect(base, type.stride);
        meta.append(data);
      }
      body.append(meta);
      if (!error && fields) {
        for (const f of fields)
          body.append(variable(key + '.' + f.name, f.name, f.type, at + f.offset, parent));
      } else if (!error && info.target !== undefined) {
        body.append(variable(key + '*', '*' + name, type.element!, info.target, parent));
      } else if (!error && info.size !== undefined) {
        const {size, base} = info;
        let i = 0;
        const more = el('button', 'var-more');
        function page(limit: number) {
          more.remove();
          const end = Math.min(size, limit);
          for (; i < end; i++)
            body.append(variable(key + '[' + i + ']', '[' + i + ']', type.element!, base + i * type.stride, parent));
          if (i < size) {
            more.textContent = 'Show ' + Math.min(16, size - i) + ' more (' + (size - i) + ' left)';
            body.append(more);
          }
        }
        more.onclick = () => {
          counts.set(key, i + 16);
          page(i + 16);
        };
        page(counts.get(key) ?? 16);
      }
      box.append(body);
    }
    if (expanded.has(key)) {
      box.open = true;
      open();
    }
    box.ontoggle = () => {
      if (!box.isConnected) return;
      if (box.open) {
        expanded.add(key);
        if (!head.nextElementSibling) open();
      } else {
        expanded.delete(key);
        head.nextElementSibling?.remove();
      }
    };
    return box;
  }

  function showLocals(frame: SourceFrame) {
    selectedName.textContent = frame.fn.node.text;
    selectedName.title = frame.fn.node.text + (frame.fp !== undefined ? ' · F = ' + frame.fp : '');
    locals.replaceChildren();
    if (frame.raw) {
      locals.append(hint('Assembly function. Inspect registers and stack for arguments.'));
      return;
    }
    if (frame.fp === undefined) {
      locals.append(hint(frame.pc < frame.fn.frame ? 'Entering function…' : 'Leaving function…'));
      return;
    }
    const bindings = visibleBindings(frame);
    if (!bindings.length) locals.append(hint('No variables in scope here.'));
    for (const params of [true, false]) {
      const group = bindings.filter(v => (v.node.kind === 'Parameter') === params);
      if (!group.length) continue;
      if (params || group.length < bindings.length)
        locals.append(el('div', 'var-group', params ? 'Parameters' : 'Variables'));
      for (const v of group) {
        const key = frameId(frame) + ':' + v.node.start + ':' + v.offset;
        locals.append(variable(key, v.node.text, v.type, frame.fp + v.offset, [], v.offset));
      }
    }
  }

  function showStatics() {
    statics.replaceChildren();
    if (!state || !staticPanel.open) return;
    for (const v of staticBindings(state.build))
      statics.append(variable('static:' + v.name, v.name, v.type, v.address, []));
  }
  staticPanel.ontoggle = showStatics;

  function render(cpu: Cpu, build: Build | undefined, active: boolean, running: boolean, finished: boolean) {
    if (running && performance.now() - lastUpdate < 250) return;
    lastUpdate = performance.now();
    if (!active || state?.build !== build) {
      selected = '';
      expanded.clear();
      counts.clear();
    }
    state = build?.analysis ? {cpu, build} : undefined;
    const frames = build ? sourceFrames(cpu, build) : [];
    const current = frames.find(frame => frameId(frame) === selected) ?? frames[0];
    if (!current || current === frames[0]) selected = '';
    const rows = [];
    for (const [index, frame] of frames.entries()) {
      const name = frame.fn.node.text;
      const row = el('div', 'frame-row');
      const button = el('button', 'frame-pick');
      button.title = name + (frame.fp !== undefined ? ' · F = ' + frame.fp : '');
      button.setAttribute('aria-pressed', String(frame === current));
      if (!index) button.setAttribute('aria-current', 'step');
      button.append(el('span', 'frame-depth', index ? String(index) : '▶'), el('span', 'frame-name', name));
      button.onclick = () => {
        selected = index ? frameId(frame) : '';
        for (const other of stack.querySelectorAll('.frame-pick'))
          other.setAttribute('aria-pressed', String(button === other));
        localPanel.open = true;
        showLocals(frame);
      };
      row.append(button);
      const at = sourceSpan(build!, build!.locations[frame.pc] ?? frame.fn.node);
      const path = fileFor(at.file);
      const file = path.split('/').pop()!;
      const link = el('button', 'frame-source');
      link.append(el('span', '', file), ':' + at.line);
      link.title = 'Open ' + path + ' at line ' + at.line;
      link.setAttribute('aria-label', link.title);
      link.onclick = () => {
        button.click();
        navigate(path, at.line, at.col);
      };
      row.append(link);
      rows.push(row);
    }
    if (frames.length === 128) rows.push(hint('Showing the first 128 frames.'));
    if (!frames.length) rows.push(hint(!active ? 'Pause or step through Ember code to inspect calls.'
      : !build ? 'Assembly session. Use Registers and Stack.'
      : finished ? 'No active calls.' : 'Outside an Ember function.'));
    stack.replaceChildren(...rows);
    localPanel.hidden = !current;
    if (current) showLocals(current);
    else {
      locals.replaceChildren();
      selectedName.textContent = '';
    }
    staticPanel.hidden = !build?.analysis?.globals.size;
    showStatics();
  }
  return render;
}
