import type { Board } from './board.js';
import { hex } from './board.js';
import type { Frame } from './board-worker.js';
import type { Program } from './assembler.js';
import { keyboard } from './keyboard.js';
import type { Controls, Register } from './sdk.js';
import type { StepMode } from './debugger.js';

// The board worker only needs expanded line numbers and function ranges
// to honor source stepping. The typed program stays in the compiler worker.
export interface BoardDebug {
  locations: {line: number}[];
  analysis: {functions: Map<string, {entry: number; end: number}>};
}

type Meta = { name: string; controls?: Controls; canvas?: { width: number; height: number }; registers: Record<string, Register> };
function el<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = '') {
  const node = document.createElement(tag);
  node.textContent = text;
  node.className = cls;
  return node;
}

export class BoardSession {
  private readonly worker: Worker;
  private timer = 0;
  private diagrams: HTMLCanvasElement[] = [];
  private queue: unknown[] | undefined = [];
  private send(message: unknown) {
    if (this.queue) this.queue.push(message);
    else this.worker.postMessage(message);
  }
  private viewers: ((f: Frame) => void)[] = [];
  private stats = el('div', '', 'hw-info');
  private pending = false;
  private latest?: Frame;
  private overlay?: HTMLDialogElement;
  constructor(
    board: Board,
    program: Program,
    build: BoardDebug | undefined,
    source: (path: string) => string | undefined,
    private update: (f: Frame) => void,
    private fail: (message: string) => void,
  ) {
    const sources = new Map<string, string>();
    for (const node of board.nodes ?? []) {
      const code = source(node.source);
      if (code === undefined) throw Error('Missing peripheral ' + node.source);
      sources.set(node.source, code);
    }
    if (
      sources.size &&
      !confirm(
        'Run trusted TypeScript in this site’s workers? It can access network and site storage. Only run code you trust.\n' +
          Array.from(sources.keys()).join('\n'),
      )
    )
      throw Error('Peripheral execution cancelled.');
    this.worker = new Worker(new URL('./board-worker.js', import.meta.url), { type: 'module' });
    this.worker.onerror = (e) => fail(e.message || 'Could not load board worker');
    this.worker.onmessage = ({ data }) => {
      if (data.ready) {
        for (const msg of this.queue ?? []) this.worker.postMessage(msg);
        this.queue = undefined;
        return;
      }
      if (data.error) return fail(data.error);
      if (data.meta) return this.mount(board, data.meta, data.driver);
      if (data.pictures) {
        data.pictures.forEach((p: ImageBitmap | null, i: number) => {
          if (!p) return;
          this.diagrams[i]?.getContext('2d')?.drawImage(p, 0, 0);
          p.close();
        });
        return;
      }
      const f: Frame = data.frame;
      this.pending = false;
      this.latest = f;
      this.stats.textContent =
        f.cycles.toLocaleString() + ' cycles · ' + f.instructions.toLocaleString() + ' instructions';
      for (const view of this.viewers) view(f);
      this.refreshControls(!!this.timer && !f.reason);
      this.update(f);
    };
    this.send({ type: 'init', board, program, build, sources });
  }
  private mount(board: Board, meta: Meta[], driver: string) {
    const root = document.getElementById('devices')!;
    const head = el('div', '', 'hw-widget');
    head.append(this.stats);
    root.prepend(head);
    if (meta.length) {
      const download = el('button', 'Ember bindings');
      download.onclick = () => {
        const a = el('a');
        a.href = URL.createObjectURL(new Blob([driver], { type: 'text/plain' }));
        a.download = 'hardware.mbr';
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 1000);
      };
      head.append(download);
    }
    meta.forEach(({ name, canvas, registers, controls }, index) => {
      const node = board.nodes![index],
        card = el('section', '', 'hw-widget');
      const title = el('div', '', 'hw-title');
      title.append(
        el('strong', name),
        el('span', hex(node.base) + (node.irq < 256 ? ' · IRQ ' + node.irq : '')),
      );
      card.append(title);
      const send = (value: number) => this.send({ type: 'input', index, value });
      if (controls?.keyboard) keyboard(card, send);
      const switches = controls?.switches;
      if (switches) {
        let inputs = 0;
        const grid = el('div', '', 'hw-pins');
        const pins = Array.from({ length: 32 }, (_, bit) => {
          const pin = el('button', String(bit));
          pin.onclick = () => send(inputs ^= 1 << bit);
          grid.append(pin);
          return pin;
        });
        let last = '';
        this.viewers.push(f => {
          const regs = f.devices[index];
          const value = regs[switches.pins], dir = regs[switches.direction];
          if (last === value + ':' + dir) return;
          last = value + ':' + dir;
          pins.forEach((pin, i) => {
            pin.disabled = !!(dir & (1 << i));
            pin.setAttribute('aria-pressed', String(!!(value & (1 << i))));
            pin.title = 'Pin ' + i + (pin.disabled ? ' · output' : ' · toggle input');
          });
        });
        card.append(grid);
      }
      const tone = controls?.tone;
      if (tone) {
        let enabled = false;
        const toggle = el('button', 'Enable audio');
        let voice: OscillatorNode | undefined;
        const update = (playing: boolean) => {
          const regs = this.latest?.devices[index];
          const hz = regs?.[tone.frequency] ?? 0;
          if (!this.audio || !playing || !enabled || !regs?.[tone.enabled] || hz < 20 || hz > 20000) {
            voice?.stop();
            voice?.disconnect();
            voice = undefined;
            return;
          }
          if (!voice) {
            voice = this.audio.createOscillator();
            voice.type = tone.wave;
            const gain = this.audio.createGain();
            gain.gain.value = 0.035;
            voice.connect(gain).connect(this.audio.destination);
            voice.start();
          }
          voice.frequency.value = hz;
        };
        toggle.onclick = async () => {
          try {
            this.audio ??= new AudioContext();
            await this.audio.resume();
            enabled = !enabled;
            toggle.textContent = enabled ? 'Mute' : 'Enable audio';
            update(!!this.timer);
          } catch { toggle.textContent = 'Audio unavailable'; }
        };
        this.outputs.push(update);
        card.append(toggle);
      }
      const description = el('div', '', 'hw-info');
      this.viewers.push(f => {
        const text = f.descriptions[index];
        if (description.textContent !== text) description.textContent = text;
        description.hidden = !text;
      });
      card.append(description);
      if (canvas) {
        const screen = el('div', '', 'hw-screen'),
          view = el('canvas');
        this.diagrams[index] = view;
        view.width = canvas.width;
        view.height = canvas.height;
        view.setAttribute('aria-label', name);
        view.onclick = (e) => {
          const x = Math.floor((e.offsetX * view.width) / view.clientWidth),
            y = Math.floor((e.offsetY * view.height) / view.clientHeight);
          this.send({ type: 'input', index, value: (y << 16) | x });
        };
        const zoom = el('button', 'Expand');
        zoom.onclick = () => {
          const dialog = (this.overlay = el('dialog', '', 'hw-large'));
          const close = el('button', 'Close');
          close.onclick = () => dialog.close();
          dialog.append(close, view);
          dialog.onclose = () => {
            screen.append(view);
            dialog.remove();
          };
          document.body.append(dialog);
          dialog.showModal();
        };
        title.append(zoom);
        screen.append(view);
        card.append(screen);
      }
      const details = el('details'),
        pre = el('pre');
      details.append(el('summary', 'Registers'), pre);
      const draw = (f: Frame) => {
        if (details.open)
          pre.textContent = Object.entries(registers)
            .map(
              ([k, r]) =>
                hex(node.base + r.offset) +
                ' ' +
                r.access.padEnd(3) +
                ' ' +
                k +
                '  ' +
                hex(f.devices[index][k]),
            )
            .join('\n');
      };
      details.ontoggle = () => {
        if (this.latest) draw(this.latest);
      };
      this.viewers.push(draw);
      card.append(details);
      root.append(card);
    });
    board.banks?.forEach((bank, i) => {
      const viewer = el('details', '', 'hw-widget'),
        pre = el('pre'),
        offset = el('input');
      offset.value = '0';
      offset.setAttribute('aria-label', 'Byte offset in ' + bank.name);
      viewer.append(
        el('summary', bank.name + ' · ' + bank.bytes + ' B'),
        el('label', 'Byte offset '),
        offset,
        pre,
      );
      const draw = (f: Frame) => {
        if (!viewer.open) return;
        const start = Math.max(0, Math.floor(+offset.value / 4));
        pre.textContent = Array.from(
          f.banks[i].slice(start, start + 16),
          (v, j) => hex(4 * (start + j)) + '   0x' + v.toString(16).padStart(8, '0'),
        ).join('\n');
      };
      viewer.ontoggle = offset.oninput = () => {
        if (this.latest) draw(this.latest);
      };
      this.viewers.push(draw);
      root.append(viewer);
    });
  }
  private audio?: AudioContext;
  private outputs: ((playing: boolean) => void)[] = [];
  refreshControls(playing: boolean) {
    for (const update of this.outputs) update(playing);
  }
  resume(stops: Set<number>, first: boolean, mode?: StepMode | 'instruction') {
    this.send({ type: 'run', stops: [...stops], mode, first });
    clearInterval(this.timer);
    this.timer = window.setInterval(() => {
      if (!this.pending) {
        this.pending = true;
        this.send({ type: 'frame' });
      }
    }, 50);
  }
  paused() {
    this.pending = false;
    clearInterval(this.timer);
    this.timer = 0;
    this.refreshControls(false);
  }
  pause() {
    this.send({ type: 'pause' });
  }
  breakpoints(stops: Set<number>) {
    this.send({ type: 'stops', stops: [...stops] });
  }
  close() {
    this.paused();
    void this.audio?.close();
    this.overlay?.close();
    this.worker.terminate();
  }
}
