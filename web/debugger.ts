import { readSetting, writeSetting } from './program-storage.js';
import { disassemble, type Device, type Program } from './assembler.js';
import { MEMORY_BYTES as TOP, STACK_BOTTOM as BOTTOM, type Cpu } from './cpu.js';
import type { Build } from './compiler.js';

export type StepMode = 'over' | 'into' | 'out';

// Use expanded source lines so identically numbered lines in different
// files remain distinct. Skip generated startup, interrupt and runtime code.
export function stepDestination(mode: StepMode, cpu: Cpu, build?: Build) {
  const start = cpu.pc() >>> 0;
  const line = build?.locations[start]?.line;
  // The compiler's startup call into main shares main's declaration line.
  const depth = Math.max(cpu.call_depth(),build ? 1 : 0);
  const functions = [...(build?.analysis?.functions.values() ?? [])];
  return (pc: number) => {
    const current = cpu.call_depth();
    if (!build) return mode === 'out' && current < depth;
    if (mode === 'out' && current >= depth) return false;
    if (mode === 'over' && current > depth) return false;
    if (current === depth && build.locations[pc]?.line === line) return false;
    return functions.some(fn => fn.entry <= pc && pc < fn.end);
  };
}

type View = 'memory' | 'stack';
const formats = ['DEC', 'HEX', 'ASCII', 'ASM'] as const;
type Format = typeof formats[number];

export function formatWord(word: number, format: Format, cpu: Cpu, width = 4): string {
  switch (format) {
    case 'HEX': return word.toString(16).toUpperCase().padStart(width*2, '0');
    case 'ASCII':
      if (word === 0) return '\\0';
      if (word === 10) return '\\n';
      if (word === 32) return '␠';
      return word >= 33 && word <= 126 ? String.fromCharCode(word) : '·';
    case 'ASM': return disassemble(word);
    default: return String(word);
  }
}

export function lookupAddress(text: string, symbols: Program['symbols']): number | undefined {
  const token = text.trim().toUpperCase();
  const n = /^\d+$/.test(token) ? Number(token) : symbols.get(token);
  return n !== undefined && n >= 0 && n < TOP ? n : undefined;
}

function element<T extends HTMLElement = HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`Missing #${id}`);
  return node as T;
}

function text(node: HTMLElement, value: string) {
  if (node.textContent !== value) node.textContent = value;
}

export function createDebugger(cpu: Cpu) {
  let program: Program | undefined;
  let memoryTop = TOP, bottom = BOTTOM;
  const devices = new Map<number, Device>();
  const names = new Map<number, string[]>();
  const flashUntil = new Float64Array(TOP);
  let timer: ReturnType<typeof setTimeout> | undefined;

  // Device state accessors also expose write-only outputs. memory_byte peeks
  // at text input without acknowledging it or affecting pending interrupts.
  function readByte(address: number): number {
    switch (devices.get(address)?.kind) {
      case 'lamp': return cpu.device_state(address);
      case 'textout': return cpu.text_byte(address, 0);
      default: return cpu.memory_byte(address) >>> 0;
    }
  }

  function isDevice(address: number, width: number) {
    for (let i=0;i<width;i++) if (devices.has(address+i)) return true;
    return false;
  }

  function read(address: number, width: number) {
    if (width === 1) return readByte(address);
    if (!isDevice(address,width)) return cpu.memory_read(address) >>> 0;
    // A synthetic preview of four lanes. CPU word access across I/O faults.
    return (readByte(address) | readByte(address+1)<<8 | readByte(address+2)<<16 | readByte(address+3)<<24) >>> 0;
  }

  function inspect(address: number, width: number) {
    const word = read(address,width);
    text(element('selected-address'), String(address));
    const device = devices.get(address);
    let info = names.get(address)?.join(', ') ?? '';
    if (device) {
      const offset = address - device.address;
      const label = offset ? `${device.name} + ${offset}` : info;
      const direction = device.kind === 'lamp' || device.kind === 'textout' ? 'write only' : 'read only';
      info = `${label} · ${device.kind} · ${direction}`;
    }
    if (width === 4 && isDevice(address,width)) info = 'I/O preview · use byte access';
    if (address === (cpu.pc() >>> 0)) info = info ? 'PC · ' + info : 'PC';
    if (program?.stackEnabled && address === (cpu.register_sp() >>> 0)) info = info ? 'SP · ' + info : 'SP';
    text(element('selected-info'), info);
    for (const mode of formats) {
      text(element('selected-' + mode.toLowerCase()), mode === 'ASM' && (width === 1 || isDevice(address,width)) ? '·' : formatWord(word, mode, cpu,width));
    }
  }

  function createView(id: View) {
    const stack = id === 'stack';
    let start = stack ? bottom : 0;
    const pane = element('side-pane');
    const panel = element('panel-' + id);
    const grid = element(id + '-grid');
    const header = element(id + '-header');
    const space = element(id + '-space');
    const format = element<HTMLSelectElement>(id + '-format');
    const units = stack ? undefined : element<HTMLSelectElement>('memory-width');
    let stride = 4;
    const rows = element<HTMLSelectElement>(id + '-rows');
    const follow = element<HTMLInputElement>(id + '-follow');
    const input = element<HTMLInputElement>(stack ? 'stack-address' : 'address');
    const error = element(id + '-error');
    const key = id + '.rows';
    try {
      const saved = readSetting(window.localStorage, key);
      if (saved && Array.from(rows.options).some(o => o.value === saved)) rows.value = saved;
    } catch { /* Auto sizing works without storage. */ }

    let selected = stack ? memoryTop - 4 : 0;
    let columns = 0, count = 0, height = 0;
    let first = -1;
    let cells: HTMLButtonElement[] = [];
    let pendingJump = true;
    const pointer = () => (stack ? cpu.register_sp() : cpu.pc()) >>> 0;
    const inRange = (a: number) => a >= start && a < memoryTop;
    const visible = () => !!program && !panel.hidden && !element('panel-debugger').hidden;

    function layout() {
      const width = grid.clientWidth;
      const size = window.matchMedia?.('(pointer: coarse)').matches ? 40 : 30;
      // Leave space below the scroll window for the legend and selected word.
      // The controls above it can wrap on narrow screens.
      const controls = grid.getBoundingClientRect().top - pane.getBoundingClientRect().top + pane.scrollTop;
      const room = window.innerHeight - controls - (width < 375 ? 245 : 225) - (pane.offsetTop || 0) + 32;
      const auto = Math.max(3, Math.min(32, Math.floor(room / size) - 1));
      const nextCount = Number(rows.value) || auto;
      const step = units?.value === 'byte' ? 1 : 4;
      const cellWidth = format.value === 'ASM' ? 185 : format.value === 'ASCII' || step === 1 ? 48 : 88;
      const nextColumns = stack ? 1 : width >= 60 + cellWidth * 4 ? 4 : width >= 60 + cellWidth * 2 ? 2 : 1;
      if (stride === step && nextColumns === columns && count === nextCount && height === size) return;
      const oldTop = height ? Math.floor(grid.scrollTop / height) * columns * stride : 0;
      const keepSelected = selected >= start + oldTop && selected < start + oldTop + columns * count * stride;
      stride = step;
      selected -= selected % stride;
      columns = nextColumns;
      count = nextCount;
      height = size;
      first = -1;
      grid.style.setProperty('--columns', String(columns));
      grid.style.setProperty('--row-height', height + 'px');
      grid.style.height = ((count + 1) * height + 2) + 'px';
      space.style.height = (Math.ceil((memoryTop - start) / columns / stride) * height) + 'px';
      header.replaceChildren();
      const titles = stack ? ['Address', 'Word'] : ['Address', ...Array.from({ length: columns }, (_, i) => '+' + i*stride)];
      for (const label of titles) {
        const item = document.createElement('span');
        item.textContent = label;
        header.append(item);
      }
      grid.scrollTop = Math.floor(oldTop / columns / stride) * height;
      if (keepSelected) reveal(selected, false);
    }

    function reveal(address: number, center: boolean) {
      const top = Math.floor((address - start) / columns / stride) * height;
      // Keep as many occupied words as possible in view when following SP.
      if (stack && follow.checked) {
        grid.scrollTop = Math.min(top, ((memoryTop - start)/stride - count) * height);
      } else if (center || top < grid.scrollTop || top + height > grid.scrollTop + count * height) {
        grid.scrollTop = Math.max(0, top - Math.floor(count / 2) * height);
      }
    }

    function select(address: number, center = false) {
      selected = address;
      follow.checked = false;
      input.value = '';
      error.textContent = '';
      reveal(address, center);
      paint();
    }

    // The spacer represents all rows. Keep a small window of real buttons and
    // reuse it between execution batches so pointer and keyboard focus survive.
    function paint() {
      if (!visible() || !height || grid.hidden) return;
      const head = Math.floor(grid.scrollTop / height);
      const base = start + head * columns * stride;
      if (first !== head) {
        first = head;
        cells = [];
        space.replaceChildren();
        for (let i = 0; i <= count && base + i * columns * stride < memoryTop; i++) {
          const row = document.createElement('div');
          row.className = 'word-row';
          row.style.top = (head + i) * height + 'px';
          const label = document.createElement('span');
          label.textContent = String(base + i * columns * stride);
          row.append(label);
          for (let j = 0; j < columns; j++) {
            const address = base + i * columns * stride + j*stride;
            if (address >= memoryTop) break;
            const cell = document.createElement('button');
            cell.type = 'button';
            cell.tabIndex = -1;
            cell.setAttribute('data-address', String(address));
            cell.addEventListener('click', () => select(address));
            row.append(cell);
            cells.push(cell);
          }
          space.append(row);
        }
      }
      const pc = cpu.pc() >>> 0, sp = cpu.register_sp() >>> 0;
      const now = performance.now();
      let expiry = Infinity;
      for (const [i, cell] of cells.entries()) {
        const a = base + i*stride;
        const value = formatWord(read(a,stride), format.value as Format, cpu,stride);
        const reserved = !!program?.stackEnabled && a >= bottom;
        const occupied = reserved && sp >= bottom && a >= sp;
        const classes = ['word'];
        if (isDevice(a,stride)) classes.push('io');
        if (reserved) classes.push(occupied ? 'occupied' : 'reserved');
        if (a === pc) classes.push('pc');
        if (reserved && a === sp) classes.push('sp');
        if (a === selected) classes.push('selected');
        let until = flashUntil[a];
        for (let j=1;j<stride;j++) until = Math.max(until,flashUntil[a+j]);
        if (now < until) {
          classes.push('written');
          expiry = Math.min(expiry, until);
        }
        const style = classes.join(' ');
        if (cell.className !== style) cell.className = style;
        text(cell, value);
        const title = `${a} · ${value}${a === pc ? ' · PC' : ''}${reserved && a === sp ? ' · SP' : ''}`;
        if (cell.title !== title) {
          cell.title = title;
          cell.setAttribute('aria-label', title);
        }
      }
      inspect(selected,stride);
      if (expiry < Infinity && timer === undefined) {
        timer = setTimeout(() => { timer = undefined; refresh(); }, Math.ceil(expiry - now));
      }
    }

    function draw() {
      if (!visible()) return;
      if (stack) {
        const sp = pointer();
        grid.hidden = !program?.stackEnabled;
        const message = !program ? 'Load a program to inspect the stack.'
          : grid.hidden ? 'Stack disabled by @conf:noStack.'
          : sp < bottom || sp > memoryTop || sp%4 ? `Invalid SP (${sp}). Expected ${bottom} to ${memoryTop}.`
          : `${sp === memoryTop ? 'Empty' : sp === bottom ? 'Full' : (memoryTop - sp)/4 + ' of ' + (memoryTop-bottom)/4 + ' words'} · ${bottom} to ${memoryTop - 1} · grows down`;
        text(element('stack-status'), message);
        if (grid.hidden) return;
      }
      layout();
      if (follow.checked) {
        const a = stack && pointer() === memoryTop ? memoryTop - 4 : pointer();
        if (inRange(a)) {
          selected = a;
          reveal(a, false);
        }
      }
      if (pendingJump) {
        reveal(selected, true);
        pendingJump = false;
      }
      paint();
    }

    element(id + '-jump').addEventListener('submit', e => {
      e.preventDefault();
      if (!program || !visible() || grid.hidden) return;
      const address = lookupAddress(input.value, program.symbols);
      if (address === undefined || !inRange(address)) {
        error.textContent = `Enter a label or address from ${start} to ${memoryTop - 1}.`;
        return;
      }
      if (address % stride) {
        if (!units) { error.textContent = 'Stack words start on multiples of four.'; return; }
        units.value = 'byte';
        if (format.value === 'ASM') format.value = 'HEX';
        layout();
      }
      select(address, true);
    });
    follow.addEventListener('change', draw);
    format.addEventListener('change', () => {
      if (units && format.value === 'ASM') units.value = 'word';
      if (units && format.value === 'ASCII') units.value = 'byte';
      pendingJump = true;
      draw();
    });
    units?.addEventListener('change', () => {
      if (units.value === 'byte' && format.value === 'ASM') format.value = 'HEX';
      pendingJump = true;
      draw();
    });
    rows.addEventListener('change', () => {
      try { writeSetting(window.localStorage, key, rows.value); } catch { /* Session only. */ }
      draw();
    });
    grid.addEventListener('scroll', paint);
    grid.addEventListener('keydown', e => {
      const steps: Record<string, number> = {
        ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns,
        PageDown: count * columns, PageUp: -count * columns, Home: -memoryTop, End: memoryTop,
      };
      if (!Object.hasOwn(steps, e.key)) return;
      e.preventDefault();
      select(Math.max(start, Math.min(memoryTop - stride, selected + steps[e.key]*stride)));
      grid.focus({ preventScroll: true });
    });
    return {
      draw,
      reset() {
        start = stack ? bottom : 0;
        input.placeholder = (stack ? 'Stack address' : 'Address') + ' (' + start + ' to ' + (memoryTop-1) + ')';
        first = -1;
        columns = 0;
        selected = stack ? memoryTop - 4 : 0;
        pendingJump = true;
        error.textContent = input.value = '';
      },
    };
  }

  const memory = createView('memory');
  const stack = createView('stack');

  function refresh() {
    const now = performance.now();
    for (let a = cpu.take_write(); a >= 0; a = cpu.take_write()) flashUntil[a] = now + 550;
    const flags = cpu.register_s();
    for (const [name, bit] of Object.entries({ equal: 1, less: 8, overflow: 2, interrupt: 4 })) {
      const node = element('flag-' + name);
      node.classList.toggle('on', (flags & bit) !== 0);
      node.setAttribute('aria-label', node.textContent + ((flags & bit) ? ' on' : ' off'));
    }
    element('debug-empty').hidden = !!program;
    element('debug-content').hidden = !program;
    element('debug-content').classList.toggle('no-stack', !program?.stackEnabled && !element('panel-stack').hidden);
    memory.draw();
    stack.draw();
  }

  window.addEventListener?.('resize', refresh);
  return {
    refresh,
    load(next?: Program) {
      program = next;
      memoryTop = next?.memoryBytes ?? TOP;
      bottom = next ? memoryTop - next.stackBytes : BOTTOM;
      devices.clear();
      names.clear();
      flashUntil.fill(0);
      memory.reset();
      stack.reset();
      if (!next) return;
      for (const device of next.devices) {
        for (let i = 0; i < (device.width ?? 1); i++) devices.set(device.address + i, device);
      }
      for (const [name, address] of next.symbols) {
        const list = names.get(address) ?? [];
        list.push(name);
        names.set(address, list);
      }
    },
  };
}
