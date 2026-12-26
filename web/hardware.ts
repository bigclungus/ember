import {
  board,
  selectBoard,
  validate,
  starter,
  part,
  size,
  hex,
  wired,
  kinds,
  type Kind,
  type Board,
} from './board.js';

import { textBoard, demo720 } from './text720.js';
import { counterSource } from './sdk-loader.js';
const count = (b: Board) => b.parts.length + (b.nodes?.length ?? 0);
const asmExample = `jmp start
@asm:data 0, keyIRQ

start:
  mov a, 1
  mov [0xE0008], a
  enableint
wait: jmp wait

keyIRQ:
  push a
  mov a, [0xE0000]
  and a, 511
  cmp a, 4
  jlt done
  cmp a, 29
  jgt done
  add a, 61
  mov [0xE1010], a
done:
  pop a
  iret`;
export const example = `asm fn keyIRQ() {
    @asm:push a, b, c, d, e, f
    call onKey
    @asm:pop f, e, d, c, b, a
    iret
}

fn onKey() {
    let event = *(0xE0000 as *Uint)
    let key = event & 255
    if (event & 256) == 0 && key >= 4 && key <= 29 {
        *(0xE1010 as *Uint) = 65 + key - 4
    }
}

fn main() {
    *(8 as *() -> ()) = keyIRQ
    *(0xE0008 as *Uint) = 1
    asm { enableint }
    loop {}
}`;
export const guide: Record<Kind, string> = {
  Keyboard:
    'Read +0 to pop an event. +4 status bits 0 ready, 1 overflow. Write +8 control bits 0 IRQ enable, 1 clear overflow, 2 flush. +12 queued count. Full queues drop new events. IRQ stays high until drained.\n\nEvent bits 0..7 are USB keyboard usage IDs (A..Z = 4..29, 1..0 = 30..39, Enter 40, Backspace 42, Tab 43, Space 44, arrows → ← ↓ ↑ = 79..82). Bit 8 release, 9 Shift, 10 Ctrl, 11 Alt, 12 Meta, 13 repeat. Esc releases focus.',
  Display:
    'Read +0 columns and +4 rows. +8 cursor cell index, +12 bit 0 cursor visible. +16 onwards one readable word per cell, row first. Bits 0..7 ASCII, 8..15 foreground and 16..23 background in RGB332 (zero uses the default), 24 inverse, 25 underline.',
  GPIO: '32 pins. +0 read pin levels, +4 output latch, +8 direction (1 output lamp, 0 input switch), +12 IRQ mask, +16 pending (write ones to clear), +20 rising and +24 falling edge masks. Enable edges and IRQ mask to request an interrupt.',
  Timer:
    'Read +0 and +4 for low and high ticks since reset. +8 interval in timer ticks. +12 bit 0 run, 1 repeat, 2 IRQ. Write interval before control. Both restart timing. +16 pending, write 1 to acknowledge. Missed periods coalesce. For 10 ms at 1000 Hz write 10 then 7.',
  Speaker:
    'Write +0 frequency in Hz and +4 bit 0 enable. 440 Hz at reset. Enable audio in the debugger to hear the square wave. Use a timer or your driver to turn it off.',
  RTC: 'Unix seconds, initialized from the browser clock. +0 low, +4 high. Set an absolute alarm at +8 low, +12 high. +16 bit 0 arm and enable IRQ. +20 pending, write 1 to disarm. Setting the clock affects this board only.',
};
function el<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = '') {
  const e = document.createElement(tag);
  e.className = cls;
  e.textContent = text;
  return e;
}
function button(title: string, action: () => void, cls = '') {
  const e = el('button', title, cls);
  e.type = 'button';
  e.onclick = action;
  return e;
}
export function hardware(
  trigger: HTMLElement,
  onApply: (demo?: string) => void,
  paths: () => string[] = () => [],
  create?: (source: string) => void,
) {
  const badge = () => {
    trigger.title = board ? 'Hardware · ' + count(board) + ' connected' : 'Hardware · Source devices';
    trigger.classList.toggle('hw-on', !!board);
  };
  badge();
  trigger.addEventListener('click', () => {
    const dialog = el('dialog', '', 'hw');
    dialog.setAttribute('aria-label', 'Board hardware');
    dialog.onclose = () => dialog.remove();
    const head = el('div', '', 'hw-head'),
      body = el('div', '', 'hw-body'),
      foot = el('div', '', 'hw-foot'),
      msg = el('div', '', 'hw-status');
    msg.setAttribute('role', 'status');
    let draft = board ? structuredClone(board) : starter(),
      active = !!board;
    function attempt(f: () => void) {
      try {
        f();
      } catch (e) {
        msg.textContent = String(e).replace(/^Error: /, '');
        msg.classList.add('invalid');
      }
    }
    function apply(demo?: string) {
      attempt(() => {
        selectBoard(active ? draft : undefined);
        badge();
        dialog.close();
        onApply(demo);
      });
    }
    head.append(
      el('h2', 'Hardware'),
      button('Close', () => dialog.close()),
    );
    const mode = el('div', '', 'hw-actions');
    const host = el('div');
    const upload = el('input');
    upload.type = 'file';
    upload.accept = '.json';
    upload.hidden = true;
    upload.onchange = async () => {
      try {
        const file = upload.files?.[0];
        if (!file) return;
        if (file.size > 32768) throw Error('Board files must be smaller than 32 KiB.');
        draft = validate(JSON.parse(await file.text()));
        active = true;
        render();
      } catch {
        msg.textContent = 'Could not import this board. Check the JSON and device map.';
      } finally {
        upload.value = '';
      }
    };
    const save = button('Export JSON', () =>
      attempt(() => {
        const link = el('a');
        link.download = 'breadboard.json';
        link.href = URL.createObjectURL(
          new Blob([JSON.stringify(validate(draft), null, 2)], { type: 'application/json' }),
        );
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href), 1000);
      }),
    );
    const enable = button('Board', () => {
      active = true;
      render();
    });
    const off = button('Source devices', () => {
      active = false;
      render();
    });
    mode.append(
      enable,
      off,
      button('Starter preset', () => {
        active = true;
        draft = starter();
        render();
      }),
      button('Text 720p', () => {
        active = true;
        draft = textBoard();
        render();
      }),
      button(
        'Run 720p demo',
        () => {
          active = true;
          draft = textBoard();
          apply(demo720());
        },
        'hw-primary',
      ),
      button('Import JSON', () => upload.click()),
      upload,
      save,
    );
    const demo = el('details', '', 'hw-demo');
    const copy = button('Copy example', () => {
      navigator.clipboard
        .writeText(example)
        .then(() => (copy.textContent = 'Copied'))
        .catch(() => (copy.textContent = 'Select the code to copy'));
    });
    demo.append(
      el('summary', 'Keyboard driver example'),
      el(
        'p',
        'This Ember example uses the starter preset. Focus the keyboard and press A through Z to write a letter to the display. Running the ASM demo below replaces your board with the starter preset.',
      ),
      el('pre', example),
      copy,
      button(
        'Run starter ASM demo',
        () => {
          active = true;
          draft = starter();
          apply(asmExample);
        },
        'hw-primary',
      ),
    );
    const applyBtn = button('Apply', () => apply(), 'hw-primary');
    foot.append(
      msg,
      button('Cancel', () => dialog.close()),
      applyBtn,
    );
    body.append(mode, host, demo);
    dialog.append(head, body, foot);
    document.body.append(dialog);
    function check() {
      msg.classList.remove('invalid');
      msg.textContent = active
        ? count(draft) + ' devices · Applies to the next load'
        : 'Use @io or io declarations on the next load';
      if (active) attempt(() => validate(draft));
    }
    function field(label: string, value: string, change: (n: number) => void, hint = '') {
      const wrap = el('label', label),
        i = el('input');
      i.value = value;
      i.spellcheck = false;
      i.placeholder = hint;
      i.oninput = () => {
        const v = i.value.trim();
        change(v === '' && hint ? 256 : /^(0x[0-9a-f]+|[0-9]+)$/i.test(v) ? Number(v) : NaN);
        check();
      };
      wrap.append(i);
      return wrap;
    }
    function nextBase() {
      return (
        Math.ceil(
          Math.max(
            draft.base,
            ...draft.parts.map((p) => p.base + size(p)),
            ...(draft.nodes ?? []).map((n) => n.base + n.bytes),
            ...(draft.banks ?? []).map((m) => (m.base === null ? 0 : m.base + m.bytes)),
          ) / 256,
        ) * 256
      );
    }
    function option(label: string, values: string[], value: string, set: (v: string) => void) {
      const wrap = el('label', label),
        picker = el('select');
      for (const v of values) picker.append(el('option', v));
      picker.value = value;
      picker.onchange = () => {
        set(picker.value);
        render();
      };
      wrap.append(picker);
      return wrap;
    }
    function stringField(label: string, value: string, set: (v: string) => void) {
      const wrap = el('label', label),
        input = el('input');
      input.value = value;
      input.onchange = () => {
        set(input.value.trim());
        render();
      };
      wrap.append(input);
      return wrap;
    }
    function sdk() {
      const nodes = (draft.nodes ??= []),
        banks = (draft.banks ??= []);
      const actions = el('div', '', 'hw-actions'),
        pick = el('select');
      pick.setAttribute('aria-label', 'Workspace peripheral');
      for (const path of [...paths(), 'Text720']) pick.append(el('option', path));
      const download = el('a', 'SDK types');
      download.href = 'sdk.txt';
      download.download = 'sdk.ts';
      actions.append(
        pick,
        button('Connect', () => {
          const source = pick.value;
          nodes.push({
            source,
            base: nextBase(),
            bytes: 128,
            irq: 256,
            ports: source === 'Text720' ? { vram: banks[0]?.name ?? 'video' } : {},
          });
          render();
        }),
        button('New counter.ts', () => {
          dialog.close();
          create?.(counterSource);
        }),
        button('Add memory', () => {
          let name = 'ram',
            id = 1;
          while (banks.some((m) => m.name === name)) name = 'ram' + ++id;
          banks.push({
            name,
            base: nextBase(),
            bytes: 16384,
            lanes: 1,
            latency: 1,
            interval: 1,
            policy: 'round-robin',
            system: false,
          });
          render();
        }),
        download,
      );
      host.append(el('h3', 'Peripheral SDK'), actions);
      const help = el('details', '', 'hw-demo');
      help.append(
        el('summary', 'Wiring and register guide'),
        el(
          'p',
          'Connect a workspace .ts file exporting definePeripheral from ./sdk. Run asks before executing local code. The debugger shows live registers, memory and Ember bindings.\n\n' +
            'Mapped banks have CPU windows above I/O start. Shared banks alias system RAM below I/O start for DMA. Private banks have no CPU window. Each lane grants one port beat every Interval cycles. Latency is in CPU cycles. Connect named ports to banks below.\n\n' +
            'Text720 uses vram (14,400 bytes). Control +0 bits 0 display, 1 cursor. Status +4 bits 0 vblank, 1 pending, 2 front page, 3 missed fetch. Cursor +8 cell index. Write page +12 to queue a flip. IRQ enable +16, pending +20 (write 1 to clear), frame count +24. Palette +64..124 RGB888. Each page packs 3,600 cells, two per word, low cell first. Cell bits 0..7 glyph, 8..11 foreground, 12..15 background.',
        ),
      );
      host.append(help);
      nodes.forEach((n, i) => {
        const card = el('section', '', 'hw-card'),
          row = el('div', '', 'hw-actions');
        row.append(
          el('strong', n.source),
          field('Base', hex(n.base), (v) => (n.base = v)),
          field('Bytes', String(n.bytes), (v) => (n.bytes = v)),
          field('IRQ', n.irq === 256 ? '' : String(n.irq), (v) => (n.irq = v), 'Off'),
          button(
            'Remove',
            () => {
              nodes.splice(i, 1);
              render();
            },
            'hw-remove',
          ),
        );
        card.append(row);
        for (const [key, bank] of Object.entries(n.ports)) {
          const port = el('div', '', 'hw-actions');
          port.append(
            el('strong', key + ' →'),
            option(
              'Memory bank',
              [...new Set([...banks.map((m) => m.name), bank])],
              bank,
              (v) => (n.ports[key] = v),
            ),
            button('Disconnect', () => {
              delete n.ports[key];
              render();
            }),
          );
          card.append(port);
        }
        const link = el('div', '', 'hw-actions'),
          input = el('input'),
          dest = el('select');
        input.placeholder = 'Port name';
        input.setAttribute('aria-label', 'Port name');
        dest.setAttribute('aria-label', 'Connect to memory');
        for (const m of banks) dest.append(el('option', m.name));
        if (banks.length)
          link.append(
            input,
            dest,
            button('Wire port', () => {
              if (!/^[a-zA-Z]\w*$/.test(input.value)) return input.focus();
              n.ports[input.value] = dest.value;
              render();
            }),
          );
        card.append(link);
        host.append(card);
      });
      banks.forEach((m, i) => {
        const card = el('section', '', 'hw-card'),
          row = el('div', '', 'hw-actions');
        row.append(
          stringField('Bank', m.name, (v) => {
            for (const node of nodes)
              for (const [key, bank] of Object.entries(node.ports)) if (bank === m.name) node.ports[key] = v;
            m.name = v;
          }),
          option(
            'CPU access',
            ['Mapped', 'Shared', 'Private'],
            m.system ? 'Shared' : m.base === null ? 'Private' : 'Mapped',
            (v) => {
              m.system = v === 'Shared';
              m.base = m.system ? 0 : v === 'Private' ? null : nextBase();
            },
          ),
        );
        if (m.base !== null) row.append(field('Base', hex(m.base), (v) => (m.base = v)));
        row.append(
          field('Bytes', String(m.bytes), (v) => (m.bytes = v)),
          button(
            'Remove',
            () => {
              banks.splice(i, 1);
              render();
            },
            'hw-remove',
          ),
        );
        const timing = el('div', '', 'hw-actions');
        timing.append(
          option('Lanes', ['1', '2'], String(m.lanes), (v) => (m.lanes = +v)),
          field('Latency', String(m.latency), (v) => (m.latency = v)),
          field('Interval', String(m.interval), (v) => (m.interval = v)),
          option(
            'Arbitration',
            ['round-robin', 'priority'],
            m.policy,
            (v) => (m.policy = v as typeof m.policy),
          ),
        );
        card.append(row, timing);
        host.append(card);
      });
    }
    function render() {
      host.replaceChildren();
      enable.setAttribute('aria-pressed', String(active));
      off.setAttribute('aria-pressed', String(!active));
      save.disabled = !active;
      check();
      if (!active) {
        host.append(
          el(
            'p',
            'Source devices use io and @io declarations with polled inputs. Choose Board to connect hardware independently of your program. The starter preset includes a keyboard on IRQ 1, display, GPIO, timer, speaker and RTC.',
          ),
        );
        return;
      }
      const settings = el('div', '', 'hw-actions');
      settings.append(
        field('I/O start', hex(draft.base), (v) => (draft.base = v)),
        field('Virtual CPU Hz', String(draft.hz), (v) => (draft.hz = v)),
      );
      const picker = el('select');
      picker.setAttribute('aria-label', 'Device type');
      for (const k of kinds) picker.append(el('option', k));
      const add = button('Add device', () => {
        const kind = picker.value as Kind;
        const used = new Set(draft.parts.map((p) => p.irq));
        let irq = 1;
        while (used.has(irq)) irq++;
        const next = nextBase();
        draft.parts.push(part(kind, Math.ceil(next / 256) * 256, wired(kind) ? irq : 256));
        render();
        host.lastElementChild?.scrollIntoView({ block: 'nearest' });
      });
      settings.append(picker, add);
      host.append(
        settings,
        el(
          'p',
          'Word registers · byte offsets · decimal or hex. The area from I/O start to the stack is reserved. Unmapped slots fault. For IRQ 1, the CPU reads the handler address stored at byte address 8 and jumps there. For IRQ n, store the handler address at 4 + 4 × n. Leave IRQ blank for polling. Clocks advance during CPU waits. RTC follows wall time.',
        ),
      );
      sdk();
      if (!count(draft)) host.append(el('p', 'Empty board. Add a device above.'));
      for (const [index, p] of draft.parts.entries()) {
        const card = el('section', '', 'hw-card');
        const row = el('div', '', 'hw-actions');
        row.append(
          el('strong', p.kind),
          field('Base', hex(p.base), (v) => (p.base = v)),
        );
        if (wired(p.kind))
          row.append(field('IRQ', p.irq === 256 ? '' : String(p.irq), (v) => (p.irq = v), 'Off'));
        if (p.kind === 'Keyboard' || p.kind === 'Timer' || p.kind === 'Display')
          row.append(
            field(
              p.kind === 'Keyboard' ? 'FIFO' : p.kind === 'Timer' ? 'Ticks / sec' : 'Columns',
              String(p.x),
              (v) => (p.x = v),
            ),
          );
        if (p.kind === 'Display') row.append(field('Rows', String(p.y), (v) => (p.y = v)));
        const remove = button(
          'Remove',
          () => {
            draft.parts.splice(index, 1);
            render();
          },
          'hw-remove',
        );
        remove.setAttribute('aria-label', 'Remove ' + p.kind);
        row.append(remove);
        const docs = el('details');
        docs.append(el('summary', 'Registers and wiring'), el('p', guide[p.kind]));
        card.append(row, docs);
        host.append(card);
      }
    }
    render();
    dialog.showModal();
  });
}
