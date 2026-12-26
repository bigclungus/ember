import { location, stopReason, type Build } from './compiler.js';
import { displayWord, type Ty } from './types.js';
import { MEMORY_BYTES, STACK_BOTTOM, type Cpu } from './cpu.js';
import type { Program, Device } from './assembler.js';

export function mountDevices(container: HTMLElement, cpu: Cpu, devices: Device[], changed: () => void) {
  const refreshDevices: Array<() => void> = [];
  container.replaceChildren();
  if (!devices.length) {
    container.textContent = 'No I/O devices declared.';
    return refreshDevices;
  }
  for (const device of devices) {
    const row = document.createElement('div');
    row.className = `device device-${device.kind}`;
    const label = document.createElement('div');
    label.className = 'device-label';
    label.textContent = `${device.name} · ${device.kind} · ${device.address}`;
    row.append(label);
    if (device.kind === 'lamp') {
      const control = document.createElement('output');
      control.className = 'indicator';
      row.append(control);
      refreshDevices.push(() => {
        const on = cpu.device_state(device.address) === 1;
        control.setAttribute('aria-label', `${device.name}: ${on ? 'on' : 'off'}`);
        control.classList.toggle('on', on);
      });
    } else if (device.kind === 'switch') {
      const housing = document.createElement('label');
      housing.className = 'toggle-housing';
      const control = document.createElement('input');
      control.type = 'checkbox';
      control.setAttribute('aria-label', `${device.name} switch`);
      const lever = document.createElement('span');
      lever.className = 'toggle-lever';
      lever.setAttribute('aria-hidden', 'true');
      control.addEventListener('change', () => {
        cpu.device_set_switch(device.address, Number(control.checked));
        changed();
      });
      housing.append(control, lever);
      row.append(housing);
      refreshDevices.push(() => {
        control.checked = cpu.device_state(device.address) === 1;
      });
    } else if (device.kind === 'textout') {
      const display = document.createElement('pre');
      display.className = 'crt-screen crt-output';
      display.setAttribute('aria-label', `${device.name} text output`);
      const notice = document.createElement('div');
      notice.className = 'device-notice';
      row.append(display, notice);
      refreshDevices.push(() => {
        let text = '';
        for (let i = 0; i < device.width; i++)
          text += String.fromCharCode(cpu.text_byte(device.address + i, 0) || 32);
        if (display.textContent !== text) display.textContent = text;
      });
    } else {
      const pad = document.createElement('div');
      pad.className = 'crt-input crt-screen';
      // Native editing surface for software keyboards. Never retain an input history.
      const control = document.createElement('textarea');
      control.autocomplete = 'off';
      control.autocapitalize = 'off';
      control.spellcheck = false;
      control.setAttribute('autocorrect', 'off');
      control.setAttribute('aria-label', device.name + ' keyboard. Press Escape to release.');
      const hint = document.createElement('span');
      hint.textContent = 'Tap to use keyboard';
      const display = document.createElement('div');
      display.className = 'device-notice';
      const notice = document.createElement('div');
      notice.className = 'device-notice';
      notice.setAttribute('role', 'status');
      function key(byte: number) {
        if (byte < 1 || byte > 127) {
          notice.textContent = 'Only ASCII keys are supported.';
          return;
        }
        notice.textContent = '';
        cpu.text_stage_clear();
        cpu.text_stage_push(byte);
        cpu.text_submit(device.address);
        changed();
      }
      const codes: Record<string, number> = {
        Enter: 10, Tab: 9, Backspace: 8, Delete: 127,
        ArrowLeft: 28, ArrowRight: 29, ArrowUp: 30, ArrowDown: 31,
      };
      control.addEventListener('focus', () => { hint.textContent = 'Keyboard active · Esc to release'; });
      control.addEventListener('blur', () => {
        hint.textContent = 'Tap to use keyboard';
        control.value = '';
      });
      control.addEventListener('keydown', e => {
        e.stopPropagation();
        if (e.isComposing || e.keyCode === 229) return;
        if (e.key === 'Escape') {
          e.preventDefault();
          control.blur();
          return;
        }
        if (e.metaKey || e.altKey) return;
        const code = e.ctrlKey
          ? (/^[a-z]$/i.test(e.key) ? e.key.toUpperCase().charCodeAt(0) - 64 : undefined)
          : e.key.length === 1 ? e.key.charCodeAt(0) : codes[e.key];
        if (code === undefined) return;
        e.preventDefault();
        key(code);
      });
      control.addEventListener('beforeinput', e => {
        if (e.isComposing) return;
        const code = e.inputType === 'deleteContentBackward' ? 8 :
          e.inputType === 'deleteContentForward' ? 127 :
          e.inputType === 'insertLineBreak' || e.inputType === 'insertParagraph' ? 10 : undefined;
        if (code !== undefined && e.cancelable) {
          e.preventDefault();
          key(code);
        }
      });
      control.addEventListener('input', e => {
        if ((e as InputEvent).isComposing) return;
        const value = control.value;
        control.value = '';
        if (value) key(value.charCodeAt(value.length - 1));
      });
      pad.append(control, hint);
      row.append(pad, display, notice);
      refreshDevices.push(() => {
        display.textContent = cpu.text_length(device.address) ? 'One character waiting' : 'Ready';
      });
    }
    container.append(row);
  }
  return refreshDevices;
}

import {board,kinds,checkLayout} from './board.js';
export function loadImage(cpu: Cpu, assembled: Program, build?: Build, boardConfig = board) {
  const board = boardConfig;
  const { words } = assembled;
  if(board)checkLayout(board,assembled.memoryBytes,assembled.stackEnabled?assembled.stackBytes:0,words.length*4,!!assembled.devices.length);
  if (!cpu.configure(assembled.memoryBytes, assembled.stackBytes)) throw Error("Invalid target memory layout.");
  if (assembled.stackEnabled && !cpu.enable_stack()) throw new Error('Could not enable stack.');
  for (const word of words) {
    if (!cpu.append(word)) throw new Error('Could not load program into memory.');
  }
  if(board){
    if(!cpu.board_init(board.base,board.hz,Math.floor(Date.now()/1000)))throw Error('Cannot reserve board I/O.');
    for(const p of board.parts){
      if(!cpu.board_attach(kinds.indexOf(p.kind)+1,p.base,p.irq,p.x,p.y))throw Error('Cannot connect '+p.kind);
    }
  }
  for (const device of assembled.devices) {
    for (let i = 0; i < (device.width || 1); i++) {
      if (!cpu.device_add(device.address + i, { lamp: 1, switch: 2, textout: 3, textin: 4 }[device.kind]))
        throw new Error('Could not map I/O device.');
    }
    if (device.handler !== undefined && !cpu.device_handler(device.address, device.handler))
      throw new Error('Could not configure interrupt handler.');
  }
  if (build?.analysis) {
    const symbols = new Map(assembled.symbols);
    for (const [name, fn] of build.analysis.functions) symbols.set(name.toUpperCase(), fn.entry);
    for (const [name, port] of build.analysis.ports) symbols.set(name.toUpperCase(), port.address);
    for (const name of build.analysis.globals.keys()) {
      const address = symbols.get(build.analysis.globalLabels.get(name)!.toUpperCase());
      if (address !== undefined) symbols.set(name.toUpperCase(), address);
    }
    assembled.symbols = symbols;
  }
}

export function instructionStatus(result: number, cpu: Cpu, length: number, build?: Build) {
  if (result === 13) {
    return 'Alignment fault. Word accesses require an address divisible by four.';
  }
  if (result === 12) {
    return (build && stopReason(build, cpu)) ?? 'Program halted. Load / reset to run again.';
  }
  if (result === 2) {
    return 'Invalid instruction in memory.';
  }
  if (result === 3) {
    return board?'Memory access fault. Check board addresses, word width and register permissions.':'Memory access fault (out of range or invalid device access).';
  }
  if (result === 10) {
    return 'Division by zero. EmberCPU state unchanged.';
  }
  if (result === 14) return 'Invalid interrupt vector. Check the handler address at 4 + 4 × n.';
  if (result === 15) return 'Cannot invoke INT inside an interrupt handler.';
  if (result === 11) {
    return 'IRET outside an interrupt handler.';
  }
  const stackErrors: Partial<Record<number, string>> = {
    5: 'Stack is not enabled.',
    6: 'Stack overflow.',
    7: 'Stack underflow.',
    8: 'Invalid stack pointer.',
    9: 'Invalid return address.',
  };
  if (stackErrors[result]) {
    return stackErrors[result];
  }
  if (result === 0 || cpu.pc() >>> 0 >= length) return 'Program finished.';
  return 'Stepped one instruction.';
}

export function inspectValue(
  cpu: Cpu,
  snapshot: Build | undefined,
  t: Ty,
  address: number,
  level = 0,
): string {
  if (level >= 4) return '…';
  if (t.record) {
    const tag = t.kind === 'enum' ? cpu.memory_read(address) >>> 0 : 0;
    const shape = t.shapes[tag];
    if (!shape) return 'invalid tag ' + tag;
    const name = t.kind === 'enum' ? shape.name : t.kind === 'tuple' ? '' : t.name;
    if (shape.form === 'unit') return name;
    const named = shape.form === 'fields';
    const fields = shape.fields
      .slice(0, 6)
      .map(
        (f) =>
          (named ? f.name + ': ' : '') + inspectValue(cpu, snapshot, f.type, address + f.offset, level + 1),
      );
    if (shape.fields.length > 6) fields.push('…');
    return (
      name +
      (named ? ' { ' : '(') +
      fields.join(', ') +
      (named ? ' }' : t.kind === 'tuple' && fields.length === 1 ? ',)' : ')')
    );
  }
  if (!t.size) return '0 bytes';
  const word = t.narrow ? cpu.memory_byte(address) : cpu.memory_read(address) >>> 0;
  if (t.callable)
    return (
      [...snapshot!.analysis!.functions.values()].find((fn) => fn.entry === word)?.node.text ?? 'fn @ ' + word
    );
  if (t.slice) return '@' + word + ' · size ' + (cpu.memory_read(address + 4) >>> 0);
  if (t.array) {
    if (t.element!.aggregate || t.element!.size !== 1) return '@' + address + ' · size ' + t.length;
    const items = Array.from({ length: Math.min(t.length!, 6) }, (_, i) =>
      displayWord(
        t.element!,
        t.element!.narrow ? cpu.memory_byte(address + i) : cpu.memory_read(address + i * t.stride),
      ),
    );
    return '[' + items.join(', ') + (t.length! > 6 ? ', …' : '') + ']';
  }
  return displayWord(t, word);
}

export function localRows(cpu: Cpu, snapshot?: Build) {
  let pc = cpu.pc() >>> 0,
    f = cpu.register_f() >>> 0;
  const functions = snapshot?.analysis && [...snapshot.analysis.functions.values()];
  const rows: string[] = [];
  if (functions) {
    const raw = functions.find(
      (fn) => fn.entry <= pc && pc < fn.end && fn.node.children.at(-1)?.kind === 'AsmBody',
    );
    if (raw) rows.push(raw.node.text + '()    asm fn · arguments in registers / stack');
    const top = snapshot?.program?.memoryBytes ?? MEMORY_BYTES;
    const bottom = top - (snapshot?.program?.stackBytes ?? MEMORY_BYTES - STACK_BOTTOM);
    while (f >= bottom && f <= top - 8) {
      const fn = functions.find((fn) => fn.frame <= pc && pc < fn.exit);
      if (!fn) break;
      rows.push(fn.node.text + '()    F = ' + f);
      const visible = new Map(
        fn.variables.filter((v) => pc >= v.from && pc < v.until).map((v) => [v.node.text, v]),
      );
      for (const v of visible.values())
        rows.push(
          '  ' +
            v.node.text +
            ': ' +
            v.type +
            ' = ' +
            inspectValue(cpu, snapshot, v.type, f + v.offset) +
            '    ' +
            location(v),
        );
      const parent = cpu.memory_read(f) >>> 0;
      if (parent <= f) break;
      pc = (cpu.memory_read(f + 4) >>> 0) - 4;
      f = parent;
    }
  }
  for (const [name, g] of snapshot?.analysis?.globals ?? []) {
    const addr = snapshot?.program?.symbols.get(snapshot.analysis!.globalLabels.get(name)!.toUpperCase());
    if (addr !== undefined)
      rows.push(
        'static ' + name + ': ' + g.declared + ' = ' + inspectValue(cpu, snapshot, g.declared!, addr),
      );
  }
  return rows;
}
