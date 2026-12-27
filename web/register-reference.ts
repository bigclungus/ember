import { hex, type Part, type Connection, type Bank } from './board.js';
import { templates } from './template-sources.js';
import { kinds, part } from './board.js';
import { text720 } from './text720.js';
import type { Register } from './sdk.js';
import { declaredRegisters } from './sdk-loader.js';

type Field = [bits: string, meaning: string];
type Access = Register['access'];
export interface Row {
  name: string;
  offset: number;
  access: Access;
  description: string;
  fields?: Field[];
  note?: string;
  reset?: number;
  count?: number;
}
const accessLabels: Record<Access, string> = {
  ro: 'Read only',
  rw: 'Read and write',
  wo: 'Write only',
  w1c: 'Write 1 to clear',
};
function reg(
  name: string,
  offset: number,
  access: Access,
  description: string,
  fields?: Field[],
  note?: string,
): Row {
  return { name, offset, access, description, fields, note };
}

// Rust board offsets are bytes. Array lengths include only implemented words.
export function partRows(p: Part): Row[] {
  switch (p.kind) {
    case 'Keyboard':
      return [
        reg(
          'Data',
          0,
          'ro',
          'Reading removes the oldest event. Empty reads return 0.',
          [
            ['0:7', 'USB key ID. A to Z use 4 to 29. Digits 1 to 0 use 30 to 39.'],
            ['8', 'Release (1) or press (0)'],
            ['9', 'Shift'],
            ['10', 'Ctrl'],
            ['11', 'Alt'],
            ['12', 'Meta'],
            ['13', 'Repeat'],
          ],
          'Enter 40, Backspace 42, Tab 43, Space 44. Right, left, down and up use 79 to 82. Esc releases focus.',
        ),
        reg('Status', 4, 'ro', 'Check the queue before reading Data.', [
          ['0', 'An event is ready.'],
          ['1', 'The queue overflowed. New events were dropped.'],
        ]),
        reg(
          'Control',
          8,
          'rw',
          'Enable interrupts or clear the queue.',
          [
            ['0', 'Enable IRQ while the queue is nonempty.'],
            ['1', 'Write 1 to clear overflow.'],
            ['2', 'Write 1 to discard all queued events.'],
          ],
          'Only bit 0 reads back. Include it when clearing flags to keep interrupts enabled.',
        ),
        reg('Count', 12, 'ro', 'Queued events, up to ' + p.x + '.'),
      ];
    case 'Display':
      return [
        reg('Columns', 0, 'ro', p.x + ' characters per row.'),
        reg('Rows', 4, 'ro', p.y + ' rows on screen.'),
        reg('Cursor', 8, 'rw', 'Cell index, starting at 0 in the top left.'),
        reg('Control', 12, 'rw', 'Set bit 0 to show the cursor.'),
        {
          ...reg(
            'Cells',
            16,
            'rw',
            'One word per cell, in row order.',
            [
              ['0:7', 'Printable ASCII character'],
              ['8:15', 'Foreground color (RGB332)'],
              ['16:23', 'Background color (RGB332)'],
              ['24', 'Swap foreground and background.'],
              ['25', 'Underline the character.'],
            ],
            'Color 0 uses the default. Cell index = row × ' + p.x + ' + column.',
          ),
          count: p.x * p.y,
        },
      ];
    case 'GPIO':
      return [
        reg('Levels', 0, 'ro', 'One bit per pin, 0 to 31. Outputs read back the latch.'),
        reg('Output', 4, 'rw', 'Latch a low (0) or high (1) level on each pin.'),
        reg('Direction', 8, 'rw', 'Select input (0) or output (1) per pin.'),
        reg('IRQ mask', 12, 'rw', 'Enable interrupts for the selected pending pins.'),
        reg('Pending', 16, 'w1c', 'Write 1 to each pin bit to acknowledge its edge.'),
        reg('Rising', 20, 'rw', 'Set a bit to detect a low to high input change.'),
        reg('Falling', 24, 'rw', 'Set a bit to detect a high to low input change.'),
      ];
    case 'Timer':
      return [
        reg('Ticks low', 0, 'ro', 'Bits 0 to 31 of the virtual tick count.'),
        reg('Ticks high', 4, 'ro', 'Bits 32 to 63 of the virtual tick count.'),
        reg(
          'Interval',
          8,
          'rw',
          'Period in ticks at ' + p.x.toLocaleString('en-US') + ' Hz. Zero stops the timer.',
        ),
        reg(
          'Control',
          12,
          'rw',
          'Set Interval before starting the timer.',
          [
            ['0', 'Run the timer.'],
            ['1', 'Repeat after the deadline.'],
            ['2', 'Enable the deadline interrupt.'],
          ],
          'Writing Interval or Control restarts the countdown. Write 7 to run with repeat and IRQ enabled.',
        ),
        reg('Pending', 16, 'w1c', 'Bit 0 indicates expiry. Write 1 to acknowledge missed periods together.'),
      ];
    case 'Speaker':
      return [
        reg('Frequency', 0, 'rw', 'Square wave frequency in Hz. Starts at 440.'),
        reg('Enable', 4, 'rw', 'Bit 0 turns sound on. Enable audio in the debugger to listen.'),
      ];
    case 'RTC':
      return [
        reg('Time low', 0, 'rw', 'Unix seconds, bits 0 to 31. Starts at browser time.'),
        reg('Time high', 4, 'rw', 'Unix seconds, bits 32 to 63. Writes affect only this clock.'),
        reg('Alarm low', 8, 'rw', 'Absolute alarm time in Unix seconds, bits 0 to 31.'),
        reg('Alarm high', 12, 'rw', 'Alarm time, bits 32 to 63.'),
        reg('Control', 16, 'rw', 'Set bit 0 to arm the alarm and enable IRQ.'),
        reg('Pending', 20, 'rw', 'Bit 0 indicates a due alarm. Writing 1 disarms it even before it fires.'),
      ];
  }
}

// Pull addresses, permissions and initial values from the device itself.
export function textRows(): Row[] {
  function entry(key: string, name: string, description: string, fields?: Field[], note?: string): Row {
    return { name, description, fields, note, ...text720.registers[key] };
  }
  return [
    entry('control', 'Control', 'Enable the display and cursor.', [
      ['0', 'Display enabled'],
      ['1', 'Cursor visible when the display is enabled'],
    ]),
    entry('status', 'Status', 'Inspect scanout and queued flips.', [
      ['0', 'Vertical blanking is active.'],
      ['1', 'A page flip is queued.'],
      ['2', 'Active page number (0 or 1)'],
      ['3', 'The display missed a page fetch.'],
    ]),
    entry('cursor', 'Cursor', 'Cell index from 0 to 3,599. Use row × 80 + column.'),
    entry(
      'page',
      'Page',
      'Write 0 or 1 to flip at the next vertical blank. Read Status bit 2 for the active page.',
    ),
    entry('irqEnable', 'IRQ enable', 'Set bit 0 to enable the vblank interrupt.'),
    entry('irqStatus', 'IRQ status', 'Bit 0 is set at vblank. Write 1 to acknowledge it.'),
    entry('frames', 'Frames', 'Number of vertical blanks since reset.'),
    {
      ...entry('color0', 'Palette', '16 RGB888 colors, one word per entry.', [
        ['0:7', 'Blue'],
        ['8:15', 'Green'],
        ['16:23', 'Red'],
      ]),
      count: 16,
      reset: undefined,
    },
  ];
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = '') {
  const node = document.createElement(tag);
  node.className = cls;
  node.textContent = text;
  return node;
}
function bits(fields: Field[]) {
  const list = el('dl', '', 'reg-bits');
  for (const [key, meaning] of fields) {
    const [lo, hi] = key.split(':');
    list.append(el('dt', hi ? 'Bits ' + lo + '–' + hi : 'Bit ' + lo), el('dd', meaning));
  }
  return list;
}
const address = (n: number) => (Number.isInteger(n) && n >= 0 && n < 1048576 ? hex(n) : 'Invalid');
const word = (v: number) => '0x' + (v >>> 0).toString(16).toUpperCase().padStart(8, '0');
function palette(base: number) {
  const grid = el('div', '', 'reg-palette');
  for (let index = 0; index < 16; index++) {
    const r = text720.registers['color' + index];
    const color = '#' + r.reset.toString(16).padStart(6, '0').toUpperCase();
    const cell = el('div'),
      swatch = el('span');
    swatch.style.backgroundColor = color;
    cell.append(swatch, el('b', String(index)), el('code', address(base + r.offset)), el('code', color));
    grid.append(cell);
  }
  return grid;
}
function table(host: HTMLElement, base: number, rows: Row[], isText = false) {
  const group = el('div', '', 'reg-list');
  const header = el('div', '', 'reg-grid reg-head');
  for (const label of ['Register', 'Offset', 'Address', 'Access', 'Function'])
    header.append(el('span', label));
  group.append(header);
  let first = true;
  for (const r of rows) {
    const body = el('div', '', 'reg-extra');
    if (r.fields) body.append(bits(r.fields));
    if (r.note) body.append(el('p', r.note));
    if (r.count) {
      const end = 4 * (r.count - 1);
      body.append(
        el(
          'p',
          'Last word at ' +
            address(base + r.offset + end) +
            ' (+' +
            (r.offset + end) +
            '). Each entry is 4 bytes.',
        ),
      );
      if (isText) body.append(el('strong', 'Palette at reset'), palette(base));
    }
    if (r.reset !== undefined) body.append(el('small', 'Reset value  ' + word(r.reset)));
    const expandable = !!body.childElementCount;
    const line = el(expandable ? 'summary' : 'div', '', 'reg-grid reg-line');
    const access = el('span', r.access.toUpperCase(), 'reg-access reg-' + r.access);
    access.title = accessLabels[r.access];
    access.setAttribute('aria-label', access.title);
    const title = el('strong', r.name);
    line.append(
      title,
      el('code', '+' + r.offset, 'reg-offset'),
      el('code', address(base + r.offset), 'reg-address'),
      access,
      el('span', r.description, 'reg-purpose'),
    );
    if (expandable) {
      const item = el('details');
      item.append(line, body);
      if (first && r.fields) {
        item.open = true;
        first = false;
      }
      group.append(item);
    } else group.append(line);
  }
  host.append(group);
  const legend = el('div', '', 'reg-legend');
  for (const mode of new Set(rows.map((r) => r.access))) {
    const item = el('span');
    item.append(el('b', mode.toUpperCase()), ' ' + accessLabels[mode]);
    legend.append(item);
  }
  host.append(legend);
}
function videoLayout(host: HTMLElement, bank?: Bank) {
  host.append(el('div', 'Video memory', 'hw-label'));
  const box = el('div', '', 'reg-video');
  const base = bank?.base ?? 0;
  for (const page of [0, 1]) {
    const start = base + page * 7200;
    const row = el('div');
    row.append(
      el('strong', 'Page ' + page),
      el(
        'code',
        bank?.base == null ? 'Bank offset +' + start : address(start) + ' … ' + address(start + 7199),
      ),
    );
    box.append(row);
  }
  box.append(
    el('p', 'Each page holds 80 × 45 cells. Pack two 16-bit cells per word, earlier cell in the low half.'),
    bits([
      ['0:7', 'ASCII glyph'],
      ['8:11', 'Foreground palette index'],
      ['12:15', 'Background palette index'],
    ]),
  );
  host.append(box);
}
export async function registerReference(
  host: HTMLElement,
  d: Part | Connection,
  bank?: Bank,
  source?: string,
) {
  host.classList.add('hw-reference');
  host.append(el('p', '32-bit words · Byte offsets from ' + address(d.base)));
  if ('kind' in d) return table(host, d.base, partRows(d));
  const kind = kinds.find(k => source === templates[k]);
  if (kind) {
    const device = part(kind, d.base, d.irq);
    device.x = d.settings?.capacity ?? d.settings?.columns ?? d.settings?.rate ?? device.x;
    device.y = d.settings?.rows ?? device.y;
    return table(host, d.base, partRows(device));
  }
  if (d.source === 'Text720' || source === templates.Text720) {
    table(host, d.base, textRows(), true);
    videoLayout(host, bank);
    return;
  }
  if (source === undefined) {
    host.append(el('p', 'Workspace source unavailable.'));
    return;
  }
  const loading = el('p', 'Reading register declarations…');
  host.append(loading);
  try {
    const { rows, partial } = await declaredRegisters(source);
    loading.remove();
    if (rows.length) table(host, d.base, rows);
    if (partial || !rows.length)
      host.append(
        el(
          'p',
          'Only literal register declarations are listed here. Run a trusted peripheral to inspect its complete register map.',
        ),
      );
  } catch {
    loading.textContent = 'Could not read register declarations.';
  }
}
