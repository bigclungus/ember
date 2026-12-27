import {
  board,
  boardPath,
  selectBoard,
  boardText,
  parseBoard,
  validate,
  starter,
  emptyBoard,
  type Bank,
  type Connection,
  type Part,
  part,
  size,
  hex,
  wired,
  kinds,
  type Kind,
  type Board,
} from './board.js';

import { expandDevices } from './device-files.js';
import { registerReference } from './register-reference.js';
import { textBoard, demo720 } from './text720.js';
import { availablePath } from './ide-files.js';
import { templates } from './template-sources.js';
import { counterSource, counterDemo, declaredPorts } from './sdk-loader.js';
const count = (b: Board) => b.parts.length + (b.nodes?.length ?? 0);
const asmExample = `jmp start
@asm:data 0, keyIRQ

start:
  mov a, 1
  mov [0xE0008], a
  enableint
wait: wfi
  jmp wait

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
  let event = *(0xE0000 as *Word)
  let key = (event & 255) as Uint
  if (event & 256) == 0 && key >= 4 && key <= 29 {
    *(0xE1010 as *Word) = (65 + key - 4) as Word
  }
}

fn main() {
  *(8 as *() -> ()) = keyIRQ
  *(0xE0008 as *Word) = 1
  asm { enableint }
  loop { asm { wfi } }
}`;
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
type Device = Part | Connection;
type Item = Device | Bank;
type Page = 'overview' | 'settings' | 'add' | 'examples' | 'files' | Item;
const deviceName = (d: Device) => ('kind' in d ? d.kind : d.label ?? d.source);
const name = (i: Item) => ('name' in i ? i.name : deviceName(i));
const icon = (id: string) => el('i', '', 'codicon codicon-' + id);
const glyph = (i: Item) =>
  'name' in i
    ? 'database'
    : 'source' in i
      ? i.source === 'Text720'
        ? 'device-desktop'
        : 'file-code'
      : {
          Keyboard: 'keyboard',
          Display: 'device-desktop',
          Timer: 'watch',
          RTC: 'history',
          Speaker: 'unmute',
          GPIO: 'settings',
        }[i.kind];
const summary: Record<Kind, string> = {
  Keyboard: 'Queue key presses and releases for the CPU.',
  Display: 'Draw characters and colors in a grid.',
  Timer: 'Count virtual time and schedule interrupts.',
  RTC: 'Read wall time and set an alarm.',
  Speaker: 'Play a square wave at a programmed frequency.',
  GPIO: 'Read switches and drive 32 digital pins.',
};
const range = (start: number, bytes: number) => hex(start) + ' … ' + hex(start + bytes - 1);
function select(label: string, choices: string[], index: number, set: (index: number) => void) {
  const s = el('select');
  s.setAttribute('aria-label', label);
  choices.forEach((c, i) => s.add(new Option(c, String(i))));
  s.selectedIndex = index;
  s.onchange = () => set(s.selectedIndex);
  return s;
}

interface HardwareHost {
  save: (board: Board, demo: boolean, generated?: { path: string; text: string }, text?: string) => Promise<void>;
  text: () => string | undefined;
  editText: (area: HTMLElement, changed: () => void) => {
    read(): string;
    write(text: string): void;
    dispose(): void;
  };
  local: () => boolean;
  area: HTMLElement;
  outline: HTMLElement;
  row: (icon: string, title: string, action: () => void, extra: string) => HTMLButtonElement;
  directory: (title: string) => HTMLElement;
  show: () => void;
  changed: (modified: boolean, devices: number) => void;
  source: (path: string) => void;
}

export function hardware(
  trigger: HTMLElement,
  onApply: (demo?: string, file?: string) => void,
  paths: () => string[] = () => [],
  create?: (file: string, source: string, program: string) => void,
  source?: (p: string) => string | undefined,
  host?: HardwareHost,
) {
  let mounted: { dispose(): void; save(): void; resume(): void; addDraft(files: Map<string,string>): void } | undefined;
  const badge = () => {
    trigger.title = board ? 'Hardware · ' + count(board) + ' devices' : 'Hardware';
    trigger.classList.toggle('hw-on', !!board);
  };
  badge();
  trigger.addEventListener('click', () => {
    if (mounted) {
      host!.show();
      mounted.resume();
      return;
    }
    const dialog = host ? el('div', '', 'hw') : el('dialog', '', 'hw'),
      head = el('div', '', 'hw-head'),
      foot = el('div', '', 'hw-foot'),
      body = el('div', '', 'hw-body'),
      list = host?.outline ?? el('div', '', 'hw-list'),
      mobile = el('div', '', 'hw-mobile'),
      panel = el('div', '', 'hw-panel'),
      status = el('div', '', 'hw-status');
    dialog.setAttribute('aria-label', 'Hardware');
    // Mobile keyboards can shrink the visual viewport without changing 100dvh.
    const viewport = window.visualViewport;
    const fit = () => {
      if (!viewport || host?.area.hidden) return;
      const keyboard = window.innerHeight - viewport.height > 120 && viewport.scale === 1;
      dialog.classList.toggle('hw-keyboard', keyboard);
      dialog.style.setProperty('--hw-height', viewport.height + 'px');
      dialog.style.setProperty('--hw-top', viewport.offsetTop + 'px');
      if (keyboard && panel.contains(document.activeElement))
        document.activeElement?.scrollIntoView({ block: 'nearest' });
    };
    viewport?.addEventListener('resize', fit);
    function dispose() {
      editor?.dispose();
      viewport?.removeEventListener('resize', fit);
      dialog.remove();
      list.replaceChildren();
      mounted = undefined;
    }
    if (dialog instanceof HTMLDialogElement) dialog.onclose = dispose;
    status.setAttribute('role', 'status');
    const current = () => board ? structuredClone(board) : host ? emptyBoard() : starter();
    let draft = current(),
      page: Page = 'overview';
    const snapshot = () => JSON.stringify({ ...draft, nodes: draft.nodes ?? [], banks: draft.banks ?? [] });
    let baseline = snapshot();
    // Keep the exact spelling (including comments) until the visual model changes.
    let original = host?.text() ?? (host ? boardText(draft) : '');
    let raw = original, rawSnapshot = baseline;
    let editor: ReturnType<HardwareHost['editText']> | undefined;
    const code = el('div', '', 'hw-code');
    code.hidden = true;
    const editing = () => !code.hidden;
    function textForDraft() {
      if (snapshot() === rawSnapshot) return raw;
      if (raw && raw !== boardText(parseBoard(raw)) &&
          !confirm('Visual changes will reformat board.toml and remove comments. Continue?')) return;
      return boardText(draft);
    }
    let counter = availablePath(new Set(paths()), '/counter.ts');
    const discovered = new Map<string, Map<string, number>>([['Text720', new Map([['vram', 14400]])]]);
    const nodes = () => (draft.nodes ??= []),
      banks = () => (draft.banks ??= []),
      devices = (): Device[] => [...draft.parts, ...nodes()];
    const all = () => [...devices(), ...banks()];
    const findBank = (key: string) => banks().find((m) => m.name === key);
    let pendingCounter: Connection | undefined;
    const needsFiles = () => draft.parts.length || pendingCounter || draft.nodes?.some(n => n.source === 'Text720');
    function required(n: Connection) {
      return discovered.get(n.source) ?? new Map<string, number>();
    }
    function message(e: unknown) {
      status.textContent = String(e).replace(/^Error: /, '');
      status.classList.add('invalid');
    }
    function attempt(fn: () => void) {
      try {
        fn();
      } catch (e) {
        message(e);
      }
    }
    const apply = button(host?.local() ? 'Save board' : 'Apply', () => commit(), 'accent');
    if (host) apply.title = 'Save board.toml to this workspace (Ctrl+S)';
    let saving = false;
    // Port discovery revalidates the same draft asynchronously after a save.
    let saveFailure: { draft: string; reason: string } | undefined;
    function check() {
      status.classList.remove('invalid');
      if (status.textContent !== 'Saved board.toml' || snapshot() !== baseline) status.textContent = '';
      apply.disabled = false;
      try {
        if (editing()) {
          raw = editor!.read();
          try {
            draft = parseBoard(raw);
            rawSnapshot = snapshot();
          } catch (e) {
            host?.changed(raw !== original, 0);
            throw e;
          }
        }
        host?.changed(snapshot() !== baseline || raw !== original, count(draft));
        if (!editing() && panel.querySelector('input:invalid')) {
          host?.changed(true, count(draft));
          throw Error('Use a unique bank name starting with a letter.');
        }
        validate(draft);
        for (const n of nodes()) {
          const code = source?.(n.source);
          const settings = n.settings ?? {};
          const range = (v: number, max: number) => Number.isInteger(v) && v >= 1 && v <= max;
          if (code === templates.Display) {
            const { columns = 40, rows = 12 } = settings;
            if (!range(columns,160) || !range(rows,80)) throw Error('Use 1–160 columns and 1–80 rows.');
            if (n.bytes < 16 + columns * rows * 4) throw Error('Increase the register space for the display cells.');
          }
          if (code === templates.Keyboard && !range(settings.capacity ?? 32,1024)) throw Error('Use 1–1,024 buffered events.');
          if (code === templates.Timer && !range(settings.rate ?? 1000,10000000)) throw Error('Use 1–10,000,000 Hz.');
          if (n === pendingCounter && n.bytes < 12)
            throw Error('The counter needs 12 bytes for three registers.');
          if (n === pendingCounter && paths().includes(counter))
            throw Error(counter + ' already exists. Remove this counter and add another.');
          if (n.source !== 'Text720' && n !== pendingCounter && !paths().includes(n.source))
            throw Error('Missing workspace file ' + n.source);
          for (const [key, bytes] of required(n)) {
            if ((findBank(n.ports[key])?.bytes ?? 0) < bytes)
              throw Error(
                'Connect ' + n.source + '.' + key + ' to at least ' + bytes.toLocaleString() + ' bytes.',
              );
          }
        }
        if (saveFailure?.draft === snapshot()) message(saveFailure.reason);
        else saveFailure = undefined;
      } catch (e) {
        apply.disabled = true;
        message(e);
      }
    }
    async function commit(demo?: { file: string; code: string }, openSource = false) {
      if (saving) return;
      saveFailure = undefined;
      try {
        check();
        if (apply.disabled) return;
        const selected = devices().findIndex(d => d === page);
        const next = structuredClone(draft);
        const converting = host && (draft.parts.length || nodes().some(n => n.source === 'Text720'));
        if (host) {
          saving = dialog.inert = list.inert = true;
          const generated = pendingCounter && nodes().includes(pendingCounter)
            ? { path: counter, text: counterSource } : undefined;
          const text = textForDraft();
          if (text === undefined) return;
          await host.save(next, !!demo, generated, text);
          if (!dialog.isConnected) return;
        } else selectBoard(next);
        const counterBase = pendingCounter && nodes().includes(pendingCounter) ? pendingCounter.base : undefined;
        pendingCounter = undefined;
        if (converting) {
          draft = structuredClone(next);
          if (selected >= 0) page = nodes()[selected];
          render();
          discover();
        }
        baseline = rawSnapshot = snapshot();
        if (host) {
          original = raw = host.text()!;
          if (editing() && editor!.read() !== raw) editor!.write(raw);
        }
        badge();
        host?.changed(false, count(draft));
        if (dialog instanceof HTMLDialogElement) dialog.close();
        if (counterBase !== undefined) {
          create?.(counter, counterSource, counterDemo(counterBase));
          counter = availablePath(new Set(paths()), '/counter.ts');
          if (host) render();
        }
        onApply(demo?.code, demo?.file);
        if (host && !demo) status.textContent = 'Saved board.toml';
        if (openSource && selected >= 0) host?.source(nodes()[selected].source);
      } catch (e) {
        message(e);
        saveFailure = { draft: snapshot(), reason: status.textContent ?? '' };
      } finally {
        saving = dialog.inert = list.inert = false;
      }
    }
    function replace(next: Board, demo?: string) {
      draft = next;
      pendingCounter = undefined;
      if (demo) commit({ file: next.nodes?.length ? '/text720.mbr' : '/keyboard.asm', code: demo });
      else go('overview');
    }
    const upload = el('input');
    upload.type = 'file';
    upload.accept = '.toml,.json';
    upload.hidden = true;
    upload.onchange = async () => {
      try {
        const f = upload.files?.[0];
        if (!f) return;
        if (f.size > 1_000_000) throw Error('Board files must be smaller than 1 MB.');
        replace(parseBoard(await f.text()));
        discover();
      } catch (e) {
        message(e);
      } finally {
        upload.value = '';
      }
    };
    function save() {
      attempt(() => {
        if (host && needsFiles())
          throw Error('Save the board first to create the TypeScript files.');
        const a = el('a');
        a.download = 'board.toml';
        a.href = URL.createObjectURL(
          new Blob([host && snapshot() === rawSnapshot ? raw : boardText(draft)], { type: 'application/toml' }),
        );
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 1000);
      });
    }
    function tool(label: string, id: string, fn: () => void) {
      const b = button('', fn);
      b.setAttribute('aria-label', label);
      b.title = label;
      b.append(icon(id));
      return b;
    }
    const mode = button('Source', () => attempt(() => {
      if (editing()) {
        // Re-parse before switching. Never replace malformed text with an old board.
        draft = parseBoard(editor!.read());
        code.hidden = true;
        body.hidden = clear.hidden = mobile.hidden = examples.hidden = fileTool.hidden = false;
        filename.hidden = true;
        mode.textContent = 'Source';
        go('overview');
        discover();
      } else {
        if (panel.querySelector('input:invalid')) return check();
        if (needsFiles()) throw Error('Save the board first to create the TypeScript files.');
        const text = textForDraft();
        if (text !== undefined) openText(text);
      }
    }), 'hw-mode');
    const filename = el('code', 'board.toml', 'hw-filename');
    filename.hidden = true;
    function openText(text: string) {
      if (!host) return;
      body.hidden = clear.hidden = mobile.hidden = examples.hidden = fileTool.hidden = true;
      filename.hidden = code.hidden = false;
      mode.textContent = 'Visual';
      list.replaceChildren(host.row('file-code', 'board.toml', host.show, 'Source'));
      editor ??= host.editText(code, () => {
        if (!editing()) return;
        status.textContent = '';
        saveFailure = undefined;
        check();
      });
      if (editor.read() !== text) editor.write(text);
      check();
    }
    const fileTool = tool('Board files', 'folder-opened', () => go(page === 'files' ? 'overview' : 'files'));
    const examples = button('Examples', () => go(page === 'examples' ? 'overview' : 'examples'));
    head.append(
      icon('circuit-board'),
      el('strong', 'Hardware'),
      el('span', '', 'space'),
      ...(host ? [filename, mode] : []),
      examples,
      fileTool,
      ...(dialog instanceof HTMLDialogElement ? [tool('Close', 'close', () => dialog.close())] : []),
    );
    const clear = button('Clear board', () => replace(emptyBoard()), 'hw-clear');
    foot.append(
      clear,
      status,
      button(host ? 'Revert' : 'Cancel', () => {
        if (dialog instanceof HTMLDialogElement) return dialog.close();
        saveFailure = undefined;
        raw = original;
        rawSnapshot = baseline;
        pendingCounter = undefined;
        if (editing() || (host && !board && host.text() !== undefined)) return openText(original);
        replace(current());
        discover();
      }, 'hw-cancel'),
      apply,
    );
    if (host) {
      head.prepend(mobile);
      examples.prepend(icon('beaker'));
      examples.title = 'Examples';
      examples.setAttribute('aria-label', 'Examples');
      host.area.append(dialog);
    } else {
      body.append(list);
      document.body.append(dialog);
    }
    body.append(panel);
    dialog.append(head);
    if (!host) dialog.append(mobile);
    dialog.append(body, code, foot, upload);
    function go(p: Page) {
      page = p;
      render();
      panel.scrollTop = 0;
    }
    const inspectedSources = new Map<string, string>();
    function discover() {
      for (const file of new Set(nodes().map((n) => n.source))) {
        const code = source?.(file);
        if (file === 'Text720' || code === inspectedSources.get(file)) continue;
        discovered.delete(file);
        if (!code) {
          inspectedSources.delete(file);
          continue;
        }
        inspectedSources.set(file, code);
        declaredPorts(code)
          .then((ports) => {
            if (!dialog.isConnected || inspectedSources.get(file) !== code) return;
            discovered.set(file, ports);
            if (editing()) return;
            if (typeof page === 'object' && 'source' in page && page.source === file) wiring(page);
            if (page === 'overview') render();
            else check();
          })
          .catch(() => {
            /* Manual connections remain available. */
          });
      }
    }
    function navigation() {
      const scroll = list.scrollTop;
      list.replaceChildren();
      mobile.replaceChildren();
      const pages: Page[] = ['overview', 'settings', ...all(), 'add', 'examples', 'files'];
      const titles = pages.map((p) =>
        typeof p === 'string'
          ? {
              overview: 'Overview',
              settings: 'CPU & bus',
              add: 'Add hardware',
              examples: 'Examples',
              files: 'Board files',
            }[p]
          : name(p),
      );
      function row(p: Page, id: string, extra = '') {
        const title = titles[pages.indexOf(p)];
        const activate = () => {
          host?.show();
          go(p);
        };
        const b = host ? host.row(id, title, activate, extra) : button('', activate, 'hw-tree');
        if (host) {
          b.classList.toggle('current', p === page);
          b.classList.toggle('nested', typeof p === 'object');
        } else {
          b.title = title;
          b.append(icon(id), el('span', title));
          if (extra) b.append(el('small', extra));
        }
        b.setAttribute('aria-current', String(p === page));
        list.append(b);
      }
      row('overview', 'type-hierarchy');
      row('settings', 'chip');
      row('add', 'add');
      for (const [label, items] of [
        ['Devices', devices()],
        ['Memory', banks()],
      ] as const) {
        if (host && !items.length) continue;
        list.append(host ? host.directory(label) : el('div', label + '  ·  ' + items.length, 'hw-label'));
        for (const d of items) row(d, glyph(d), d.base === null ? 'Private' : hex(d.base));
      }
      list.scrollTop = scroll;
      const labels = titles.map((t, i) => {
        const item = pages[i];
        return typeof item === 'object' && titles.indexOf(t) !== titles.lastIndexOf(t)
          ? t + ' · ' + (item.base === null ? 'Private' : hex(item.base))
          : t;
      });
      const add = button('Add', () => go('add'), 'hw-add');
      add.setAttribute('aria-label', 'Add hardware');
      mobile.append(
        select('Component', labels, pages.indexOf(page), (i) => go(pages[i])),
        add,
      );
    }
    function heading(title: string, help = '', action?: HTMLElement) {
      const bar = el('div', '', 'hw-heading');
      bar.append(el('h3', title));
      if (action) bar.append(action);
      panel.append(bar);
      if (help) panel.append(el('p', help));
    }
    function section(label: string) {
      panel.append(el('div', label, 'hw-label'));
    }
    function choice(title: string, description: string, id: string, fn: () => void) {
      const b = button('', fn, 'hw-choice'),
        copy = el('span');
      copy.append(el('strong', title), el('small', description));
      b.append(icon(id), copy, icon('chevron-right'));
      panel.append(b);
    }
    function field(label: string, input: HTMLElement, help: string, host: HTMLElement = panel) {
      const wrap = el('label', '', 'hw-field'),
        text = el('span');
      text.append(el('strong', label), el('small', help));
      wrap.append(text, input);
      host.append(wrap);
    }
    function numeric(
      label: string,
      value: number,
      set: (v: number) => void,
      help: string,
      format: 'hex' | 'irq' | 'decimal' = 'decimal',
      host: HTMLElement = panel,
    ) {
      const i = el('input');
      i.setAttribute('aria-label', label);
      i.spellcheck = false;
      i.autocomplete = 'off';
      i.autocapitalize = 'none';
      i.inputMode = format === 'hex' ? 'text' : 'numeric';
      i.value = format === 'hex' ? hex(value) : format === 'irq' && value === 256 ? '' : String(value);
      if (format === 'irq') i.placeholder = 'Polling';
      i.oninput = () => {
        const s = i.value.trim();
        set(format === 'irq' && !s ? 256 : /^(0x[0-9a-f]+|[0-9]+)$/i.test(s) ? Number(s) : NaN);
        check();
        navigation();
        if (typeof page === 'object') route(page);
      };
      field(label, i, help, host);
    }
    function details(title: string, text: string) {
      const d = el('details');
      d.append(el('summary', title), el('p', text));
      panel.append(d);
    }
    function nextBase() {
      const used = all().filter(
        (i) => i.base !== null && Number.isFinite(i.base) && Number.isFinite('kind' in i ? size(i) : i.bytes),
      );
      return (
        Math.ceil(
          Math.max(
            Number.isFinite(draft.base) ? draft.base : 0xe0000,
            ...used.map((i) => i.base! + ('kind' in i ? size(i) : i.bytes)),
          ) / 256,
        ) * 256
      );
    }
    function addMemory(prefix = 'ram', bytes = 16384) {
      let id = 1,
        key = prefix;
      while (findBank(key)) key = prefix + ++id;
      const m: Bank = {
        name: key,
        base: nextBase(),
        system: false,
        bytes,
        latency: 1,
        lanes: prefix === 'video' ? 2 : 1,
        interval: 1,
        policy: 'round-robin',
      };
      banks().push(m);
      return m;
    }
    function addNode(path: string) {
      const n: Connection = {
        source: path,
        bytes: path === counter ? 12 : 128,
        base: nextBase(),
        irq: 256,
        ports: {},
      };
      if (path === counter) pendingCounter = n;
      nodes().push(n);
      if (path === 'Text720') {
        const unused = banks().filter(
          (b) =>
            !b.system &&
            b.base !== null &&
            b.bytes >= 14400 &&
            !nodes().some((d) => Object.values(d.ports).includes(b.name)),
        );
        n.ports.vram = (unused.length === 1 ? unused[0] : addMemory('video', 14400)).name;
      }
      go(n);
      discover();
    }
    function remove(i: Item) {
      if ('name' in i) {
        draft.banks = banks().filter((m) => m !== i);
        for (const n of nodes())
          for (const [k, v] of Object.entries(n.ports)) if (v === i.name) delete n.ports[k];
      } else if ('kind' in i) draft.parts = draft.parts.filter((p) => p !== i);
      else draft.nodes = nodes().filter((p) => p !== i);
      go('overview');
    }
    function catalog() {
      heading('Add hardware', 'Select a component to configure it on this board.');
      section('Memory');
      choice('Memory bank', 'Map RAM for the CPU, share system RAM or keep it private.', 'database', () =>
        go(addMemory()),
      );
      section('Workspace');
      for (const path of paths()) choice(path, 'TypeScript peripheral', 'file-code', () => addNode(path));
      if (!paths().length)
        panel.append(el('p', 'Open a workspace .ts peripheral or create a counter in Examples.'));
      section('Device templates');
      panel.append(el('p', 'Saving creates a separate editable .ts file for each new device.'));
      choice(
        'Text720',
        '80 × 45 text. Uses an available mapped bank or adds video RAM.',
        'device-desktop',
        () => addNode('Text720'),
      );
      for (const k of kinds)
        choice(k, summary[k], glyph(part(k, 0)), () => {
          let irq = 1;
          while (devices().some((d) => d.irq === irq)) irq++;
          const p = part(k, nextBase(), wired(k) ? irq : 256);
          draft.parts.push(p);
          go(p);
        });
    }
    function files() {
      heading(
        'Board files',
        host ? 'Save board.toml at the workspace root. Commit it with your Ember files and any TypeScript peripherals. Paths start at the workspace root.'
          : 'This browser stores one board. Export its settings and connections as TOML.',
      );
      choice('Import board', 'Open board.toml or a legacy board.json for review.', 'folder-opened', () =>
        upload.click(),
      );
      choice('Export TOML', 'Download the current configuration.', 'save', save);
      choice(
        'Download SDK types',
        'Save sdk.ts beside your peripheral for an external TypeScript editor.',
        'file-code',
        () => {
          const a = el('a');
          a.href = new URL('./sdk.txt', import.meta.url).href;
          a.download = 'sdk.ts';
          a.click();
        },
      );
    }
    function demos() {
      heading(
        'Examples',
        'Load a preset to inspect it first. Running a demo applies its preset and opens a new program file.',
      );
      function sample(title: string, text: string, next: () => Board, run: string, code: () => string) {
        const box = el('div', '', 'hw-sample');
        box.append(
          el('strong', title),
          el('small', text),
          button('Load preset', () => replace(next())),
          button(run, () => replace(next(), code()), 'hw-run'),
        );
        panel.append(box);
      }
      if (create)
        sample(
          '720p text display',
          'Ember · Double buffering, cursor and vblank interrupts.',
          textBoard,
          'Run 720p demo',
          demo720,
        );
      sample(
        'Keyboard and display',
        'Assembly · Type letters into the starter board keyboard.',
        starter,
        'Run keyboard demo',
        () => asmExample,
      );
      const copy = el('details');
      copy.append(
        el('summary', 'Ember keyboard driver'),
        el('pre', example),
        button('Copy code', () =>
          navigator.clipboard.writeText(example).catch(() => message('Select the code to copy it.')),
        ),
      );
      panel.append(copy);
      if (!create) return;
      section('Workspace example');
      choice(
        'Counter in TypeScript',
        'Add a 10 Hz counter. Saving creates ' + counter + ' with a matching Ember program.',
        'file-code',
        () => {
          const found = pendingCounter && nodes().includes(pendingCounter) ? pendingCounter : undefined;
          if (found) go(found);
          else addNode(counter);
        },
      );
    }
    function endpoint(title: string, detail: string, fn: () => void, id: string) {
      const b = button('', fn, 'hw-end'),
        words = el('span');
      words.append(el('strong', title), el('small', detail));
      b.append(icon(id), words);
      return b;
    }
    function wire(host: HTMLElement, left: HTMLElement, label: string, right: HTMLElement) {
      const row = el('div', '', 'hw-wire');
      row.append(left, el('span', label, 'hw-edge'), right);
      host.append(row);
    }
    function overview() {
      heading('Board overview', 'Select a component to edit its settings and connections.');
      const cpu = () => endpoint('CPU', draft.hz.toLocaleString() + ' Hz', () => go('settings'), 'chip');
      if (!all().length) {
        panel.append(cpu());
        section('No devices or memory');
        panel.append(el('p', 'Save to use this empty board. Source files stay in your workspace.'));
        choice('Add hardware', 'Connect a device or allocate memory.', 'add', () => go('add'));
        choice('Browse examples', 'Start from a working board.', 'circuit-board', () => go('examples'));
        return;
      }
      section('CPU address map');
      const map = el('div', '', 'hw-map');
      for (const i of all().sort((a, b) => (a.base ?? Infinity) - (b.base ?? Infinity))) {
        const row = button('', () => go(i), 'hw-maprow');
        const bytes = 'kind' in i ? size(i) : i.bytes;
        const label = el('span', name(i));
        label.prepend(icon(glyph(i)));
        row.append(
          label,
          el('code', i.base === null ? 'Private' : range(i.base, bytes)),
          el('small', 'irq' in i ? (i.irq === 256 ? '' : 'IRQ ' + i.irq) : i.system ? 'Shared' : 'Memory'),
        );
        map.append(row);
      }
      panel.append(map);
      const links = nodes().flatMap((n) =>
        [...new Set([...Object.keys(n.ports), ...required(n).keys()])].map((k) => ({ n, k })),
      );
      if (links.length) {
        section('Memory connections');
        for (const { n, k } of links) {
          const m = findBank(n.ports[k]);
          wire(
            panel,
            endpoint(n.source, 'Port · ' + k, () => go(n), glyph(n)),
            'uses',
            endpoint(
              m?.name ?? 'Connect',
              m ? m.bytes.toLocaleString() + ' bytes' : 'Choose memory',
              () => go(m ?? n),
              'database',
            ),
          );
          if (n.source === 'Text720' && m)
            panel.append(
              el(
                'p',
                m.base === null
                  ? 'Only connected devices can fill this private bank.'
                  : 'The CPU writes characters at ' +
                      hex(m.base) +
                      '. Text720 reads them through its vram port.',
              ),
            );
        }
      }
      const interrupts = devices().filter((d) => d.irq < 256);
      if (interrupts.length) {
        section('Interrupts');
        panel.append(
          el(
            'p',
            'When a device signals its IRQ, the CPU reads the handler address from the vector shown below.',
          ),
        );
        for (const d of interrupts)
          wire(
            panel,
            endpoint(deviceName(d), 'Interrupt output', () => go(d), glyph(d)),
            'IRQ ' + d.irq,
            endpoint('CPU', 'Vector ' + hex(4 + 4 * d.irq), () => go('settings'), 'chip'),
          );
      }
    }
    function settings() {
      heading('CPU & bus', 'Addresses are in bytes. Use decimal or 0x hexadecimal notation.');
      numeric(
        'CPU clock',
        draft.hz,
        (v) => (draft.hz = v),
        'Virtual cycles per second (Hz). Sets the time scale for devices and RAM waits.',
      );
      numeric(
        'I/O start',
        draft.base,
        (v) => (draft.base = v),
        'First address reserved for devices. The Ember heap ends here. Choose a multiple of 4 below the stack.',
        'hex',
      );
      details(
        'How the CPU reaches devices',
        'Reading or writing a device address accesses its registers. The CPU transfers one aligned 32-bit word at a time. Unmapped slots between I/O start and the stack fault. A device can also signal an IRQ to request attention.',
      );
    }
    const preview = el('div', '', 'hw-preview'),
      ports = el('div');
    function route(i: Item) {
      preview.replaceChildren();
      const cpu = () => endpoint('CPU', 'Bus settings', () => go('settings'), 'chip');
      const bytes = 'kind' in i ? size(i) : i.bytes;
      const target = () => endpoint(name(i), bytes.toLocaleString() + ' bytes', () => go(i), glyph(i));
      if (i.base !== null) wire(preview, cpu(), hex(i.base), target());
      if ('irq' in i && i.irq < 256)
        wire(
          preview,
          target(),
          'IRQ ' + i.irq,
          endpoint('CPU', 'Vector ' + hex(4 + 4 * i.irq), () => go('settings'), 'chip'),
        );
      if ('name' in i) {
        for (const n of nodes())
          for (const [k, v] of Object.entries(n.ports))
            if (v === i.name)
              wire(
                preview,
                endpoint(n.source, 'Port · ' + k, () => go(n), glyph(n)),
                'uses',
                target(),
              );
        if (!preview.childElementCount)
          preview.append(
            el('p', 'Private bank with no connections. Select a device to connect a memory port.'),
          );
      }
    }
    function wiring(n: Connection) {
      ports.replaceChildren();
      const known = required(n);
      if (n === pendingCounter) {
        ports.append(
          el(
            'p',
            'This counter only uses registers. Saving creates ' +
              counter +
              ' and selects a matching Ember program. Press Run to try it.',
          ),
        );
        return;
      }
      const keys = [...new Set([...known.keys(), ...Object.keys(n.ports)])];
      for (const k of keys) {
        const requiredBytes = known.get(k) ?? 4;
        const names = banks().map((m) => m.name);
        const picker = select(
          'Bank for ' + k,
          ['Unconnected', ...names, 'New bank…'],
          names.indexOf(n.ports[k]) + 1,
          (index) => {
            if (!index) delete n.ports[k];
            else
              n.ports[k] =
                index > names.length
                  ? addMemory(
                      n.source === 'Text720' ? 'video' : 'ram',
                      Math.max(requiredBytes, n.source === 'Text720' ? 14400 : 16384),
                    ).name
                  : names[index - 1];
            render();
          },
        );
        const bank = findBank(n.ports[k]);
        field(
          k,
          picker,
          n.source === 'Text720'
            ? 'Reads both text pages from this bank. Needs 14,400 bytes.'
            : 'Memory port on ' + n.source + '. Minimum ' + requiredBytes.toLocaleString() + ' bytes.',
          ports,
        );
        if (bank) {
          wire(
            ports,
            endpoint(n.source, 'Port · ' + k, () => go(n), glyph(n)),
            'uses',
            endpoint(
              bank.name,
              bank.base === null ? 'Private' : 'CPU ' + hex(bank.base),
              () => go(bank),
              'database',
            ),
          );
        }
      }
      if (n.source === 'Text720') return;
      if (!keys.length)
        ports.append(el('p', 'No memory ports detected. Register-only devices need no bank.'));
      const more = el('details'),
        row = el('div', '', 'hw-inline'),
        input = el('input');
      input.placeholder = 'Port name';
      input.autocapitalize = 'none';
      input.spellcheck = false;
      input.setAttribute('aria-label', 'Port name');
      const dest = select(
        'Destination bank',
        banks().map((m) => m.name),
        0,
        () => {},
      );
      more.append(
        el('summary', 'Connect a port by name'),
        el(
          'p',
          'Use the exact key from the ports object in your TypeScript file, for example pixels in pixels: ramPort(16).',
        ),
      );
      if (!banks().length) more.append(button('Add memory bank', () => go(addMemory())));
      else {
        row.append(
          input,
          dest,
          button('Connect', () => {
            const key = input.value.trim();
            if (!/^[a-zA-Z]\w*$/.test(key)) return message('Enter a port name starting with a letter.');
            n.ports[key] = banks()[dest.selectedIndex].name;
            render();
          }),
        );
        more.append(row);
      }
      ports.append(more);
    }
    function memory(m: Bank) {
      const id = el('input');
      id.value = m.name;
      id.autocapitalize = 'none';
      id.spellcheck = false;
      id.setAttribute('aria-label', 'Bank name');
      id.oninput = () => {
        const value = id.value.trim();
        if (!/^[a-zA-Z]\w*$/.test(value) || banks().some((b) => b !== m && b.name === value)) {
          id.setCustomValidity('Invalid bank name');
          apply.disabled = true;
          host?.changed(true, count(draft));
          message('Use a unique bank name starting with a letter.');
          return;
        }
        id.setCustomValidity('');
        for (const n of nodes())
          for (const [k, v] of Object.entries(n.ports)) if (v === m.name) n.ports[k] = value;
        m.name = value;
        check();
        route(m);
        navigation();
        panel.querySelector('h3')!.textContent = value;
      };
      field('Bank name', id, 'Devices select this name in their port settings. Renaming keeps links intact.');
      const access = m.system ? 1 : m.base === null ? 2 : 0;
      field(
        'CPU access',
        select('CPU access', ['Mapped', 'Shared', 'Private'], access, (i) => {
          m.system = i === 1;
          m.base = i === 2 ? null : i === 1 ? Math.max(0, draft.base - m.bytes) : nextBase();
          render();
        }),
        [
          'Dedicated memory in the I/O window, such as video RAM.',
          'Uses existing system RAM. Reserve this region in your program so DMA cannot overwrite other data.',
          'Only devices with a connected port can access this bank.',
        ][access],
      );
      if (m.base !== null)
        numeric(
          'Base address',
          m.base,
          (v) => (m.base = v),
          m.system
            ? 'First shared byte in system RAM, below I/O start.'
            : 'First CPU address for this bank, at or above I/O start.',
          'hex',
        );
      numeric(
        'Capacity',
        m.bytes,
        (v) => (m.bytes = v),
        'Total bytes available to all connected ports. Use a multiple of 4.',
      );
      const advanced = el('details');
      advanced.append(el('summary', 'Timing and arbitration'));
      panel.append(advanced);
      field(
        'Lanes',
        select('Lanes', ['1', '2'], m.lanes - 1, (i) => (m.lanes = i + 1)),
        'Number of independent requests that can start together.',
        advanced,
      );
      numeric(
        'Latency',
        m.latency,
        (v) => (m.latency = v),
        'CPU cycles from accepting a transfer to completing it.',
        'decimal',
        advanced,
      );
      numeric(
        'Interval',
        m.interval,
        (v) => (m.interval = v),
        'Minimum CPU cycles between transfers on each lane. 1 allows a new transfer every cycle.',
        'decimal',
        advanced,
      );
      field(
        'Arbitration',
        select(
          'Arbitration',
          ['Round robin', 'Fixed priority'],
          m.policy === 'priority' ? 1 : 0,
          (i) => (m.policy = i ? 'priority' : 'round-robin'),
        ),
        'Round robin takes turns. Fixed priority serves the CPU first, then devices in connection order.',
        advanced,
      );
    }
    function inspector(i: Item, reference = false) {
      const removeButton = button('Remove', () => remove(i), 'hw-remove');
      heading(name(i), '', 'name' in i ? removeButton : undefined);
      if (!('name' in i)) {
        const bar = el('div', '', 'reg-nav');
        function switchView(show: boolean) {
          panel.replaceChildren();
          inspector(i, show);
          panel.scrollTop = 0;
          panel
            .querySelector<HTMLButtonElement>('.reg-nav [aria-pressed=true]')
            ?.focus({ preventScroll: true });
        }
        const settings = button('Settings', () => switchView(false));
        const registers = button('Register reference', () => switchView(true));
        settings.setAttribute('aria-pressed', String(!reference));
        registers.setAttribute('aria-pressed', String(reference));
        bar.append(settings, registers);
        if (!reference) bar.append(removeButton);
        panel.append(bar);
        if (reference) {
          const view = el('div');
          panel.append(view);
          const file =
            'source' in i ? (i === pendingCounter ? counterSource : source?.(i.source)) : undefined;
          void registerReference(view, i, 'source' in i ? findBank(i.ports.vram) : undefined, file);
          return;
        }
      }
      if (host && ('kind' in i || ('source' in i && i.source === 'Text720'))) {
        const open = button('Save & open TypeScript', () => commit(undefined, true), 'hw-source');
        open.prepend(icon('go-to-file'));
        panel.append(open);
      }
      if (host && 'source' in i && i !== pendingCounter && paths().includes(i.source)) {
        const open = button('Open ' + i.source, () => host.source(i.source), 'hw-source');
        open.prepend(icon('go-to-file'));
        panel.append(open);
      }
      route(i);
      panel.append(preview);
      if ('name' in i) return memory(i);
      section('CPU connection');
      numeric(
        'Base address',
        i.base,
        (v) => (i.base = v),
        'Address of the first register. Add each register’s byte offset to this value.',
        'hex',
      );
      if ('source' in i)
        numeric(
          'Register space',
          i.bytes,
          (v) => (i.bytes = v),
          'Bytes reserved for registers, including gaps. Memory banks have their own addresses.',
        );
      if ('source' in i || wired(i.kind))
        numeric(
          'IRQ line',
          i.irq,
          (v) => (i.irq = v),
          'Interrupt number (0 to 255). Leave blank to poll registers. Vector address = 4 + 4 × IRQ.',
          'irq',
        );
      if ('kind' in i) {
        if (i.kind === 'Keyboard')
          numeric(
            'Input queue',
            i.x,
            (v) => (i.x = v),
            'Maximum buffered key events (1 to 1,024). New events are dropped when full.',
          );
        if (i.kind === 'Timer')
          numeric(
            'Timer rate',
            i.x,
            (v) => (i.x = v),
            'Timer ticks per virtual second (Hz). At 1,000 Hz one tick takes 1 ms.',
          );
        if (i.kind === 'Display') {
          numeric(
            'Columns',
            i.x,
            (v) => (i.x = v),
            'Characters per row (1 to 160). Each cell uses four bytes.',
          );
          numeric(
            'Rows',
            i.y,
            (v) => (i.y = v),
            'Text rows on screen (1 to 80). More rows reserve more addresses.',
          );
        }
        return;
      }
      if (i.settings) {
        const values = i.settings;
        const labels: Record<string, [string,string]> = {
          capacity: ['Input queue', 'Maximum buffered key events.'],
          columns: ['Columns', 'Characters per row. Each cell takes four bytes.'],
          rows: ['Rows', 'Number of text rows.'],
          rate: ['Timer rate', 'Ticks per virtual second, in Hz.'],
        };
        section('Parameters');
        for (const [key, value] of Object.entries(values)) {
          const [label, help] = Object.hasOwn(labels, key) ? labels[key] : [key, 'Passed to settings.' + key];
          numeric(label, value, v => {
            values[key] = v;
            if (source?.(i.source) === templates.Display && (key === 'columns' || key === 'rows')) {
              i.bytes = 16 + values.columns * values.rows * 4;
              const bytes = panel.querySelector<HTMLInputElement>('input[aria-label="Register space"]');
              if (bytes) bytes.value = String(i.bytes);
            }
          }, help);
        }
      }
      section('Memory ports');
      panel.append(ports);
      wiring(i);
    }
    function render() {
      if (editing()) return;
      panel.replaceChildren();
      panel.classList.toggle('hw-component', page !== 'overview');
      examples.setAttribute('aria-pressed', String(page === 'examples'));
      navigation();
      if (page === 'examples') demos();
      else if (page === 'files') files();
      else if (page === 'overview') overview();
      else if (page === 'settings') settings();
      else if (page === 'add') catalog();
      else inspector(page);
      check();
    }
    if (host) {
      mounted = {
        dispose,
        save: () => apply.click(),
        // Export a detached copy, without applying hardware or writing a local folder.
        addDraft(files) {
          if (editing()) {
            files.set(boardPath, editor!.read());
            return;
          }
          if (panel.querySelector('input:invalid')) throw Error('Fix the invalid bank name before exporting.');
          const copy = structuredClone(draft);
          if (pendingCounter && draft.nodes?.includes(pendingCounter)) {
            if (files.has(counter)) throw Error(counter + ' already exists. Resolve the conflict in Hardware.');
            files.set(counter, counterSource);
          }
          const created = expandDevices(copy, files.keys());
          for (const [path, text] of created) files.set(path, text);
          files.set(boardPath, !created.size && snapshot() === rawSnapshot ? raw : boardText(copy));
        },
        resume: () => {
          fit();
          if (editing()) return check();
          if (!pendingCounter) counter = availablePath(new Set(paths()), '/counter.ts');
          if (page === 'add' || page === 'examples') render();
          if (typeof page === 'object' && 'source' in page && page !== pendingCounter &&
              inspectedSources.get(page.source) !== source?.(page.source)) {
            const reference = panel.querySelector('.reg-nav button:nth-child(2)')?.getAttribute('aria-pressed') === 'true';
            panel.replaceChildren();
            inspector(page, reference);
          }
          discover();
          check();
        },
      };
      host.show();
    }
    if (host && !board && host.text() !== undefined) openText(original);
    else {
      render();
      discover();
    }
    if (dialog instanceof HTMLDialogElement) dialog.showModal();
  });
  return {
    dispose: () => {
      mounted?.dispose();
      badge();
    },
    save: () => mounted?.save(),
    addDraft: (files: Map<string,string>) => {
      if (!mounted) throw Error('Open Hardware to review the pending board edits.');
      mounted.addDraft(files);
    },
  };
}

// The browser host and inspector must use the same versioned module instance.
export { activateBoard, boardText, parseBoard } from './board.js';
export { expandDevices };
