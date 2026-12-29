import type { Board } from './board.js';
import type { Frame } from './board-worker.js';
import type { Program } from './assembler.js';
import type { DeviceSpec } from './sdk.js';
import type { StepMode } from './debugger.js';

// The board worker only needs expanded line numbers and function ranges
// to honor source stepping. The typed program stays in the compiler worker.
export interface BoardDebug {
  locations: {line: number}[];
  analysis: {functions: Map<string, {entry: number; end: number}>};
}

type Meta = Pick<DeviceSpec, 'name' | 'controls' | 'canvas' | 'registers'>;

// Browser services for the shared GPUI devices panel. Only the simulator and
// its nested renderer execute workspace code, after explicit confirmation.
export class BoardSession {
  private readonly worker: Worker;
  private queue: unknown[] | undefined = [];
  private timer = 0;
  private pending = false;
  private latest?: Frame;
  private finished = false;
  private dirty = false;
  private meta: Meta[] = [];
  private driver = '';
  private pictures: (ArrayBuffer | null)[] = [];
  private sound?: AudioContext;
  private voices = new Map<number, OscillatorNode>();

  constructor(
    url: URL,
    private board: Board,
    program: Program,
    build: BoardDebug | undefined,
    source: (path: string) => string | undefined,
    update: (f: Frame) => void,
    fail: (message: string) => void,
  ) {
    const sources = new Map<string, string>();
    for (const node of board.nodes ?? []) {
      const code = source(node.source);
      if (code === undefined) throw Error('Missing peripheral ' + node.source);
      sources.set(node.source, code);
    }
    if (sources.size && !confirm(
      'Run trusted TypeScript in this site’s workers? It can access network and site storage. Only run code you trust.\n' +
        Array.from(sources.keys()).join('\n'),
    )) throw Error('Peripheral execution cancelled.');
    this.worker = new Worker(url, { type: 'module', name: 'Ember board' });
    this.worker.onerror = (e) => fail(e.message || 'Could not load board worker');
    this.worker.onmessage = ({ data }) => {
      if (data.ready) {
        for (const msg of this.queue ?? []) this.worker.postMessage(msg);
        this.queue = undefined;
        return;
      }
      if (data.error) return fail(data.error);
      if (data.meta) {
        this.meta = data.meta;
        this.driver = data.driver;
        return;
      }
      this.dirty = true;
      if (data.pictures) {
        this.pictures = data.pictures;
        return;
      }
      const frame: Frame = data.frame;
      this.pending = false;
      this.latest = frame;
      if (frame.reason) {
        this.finished = frame.reason === 'Stopped';
        this.paused();
      }
      this.updateSound();
      update(frame);
    };
    this.send({ type: 'init', board, program, build, sources });
  }

  private send(message: unknown) {
    if (this.queue) this.queue.push(message);
    else this.worker.postMessage(message);
  }

  // Match ide/hardware/host.ts. GPUI pulls the newest snapshot at its own
  // cadence. Pixels cross the WASM boundary separately, without JSON encoding.
  frame() {
    if (this.timer && this.meta.some(d => d.canvas)) this.send({ type: 'paint' });
    if (!this.latest || !this.dirty) return '';
    this.dirty = false;
    const { cycles, instructions, devices, descriptions } = this.latest;
    return JSON.stringify({
      cycles, instructions, running: !!this.timer, finished: this.finished, driver: this.driver,
      banks: this.board.banks ?? [],
      devices: this.meta.map((device, i) => {
        const { base, irq, source } = this.board.nodes![i];
        return { ...device, base, irq, source, regs: devices[i], status: descriptions[i] };
      }),
    });
  }

  // Keep private VRAM out of CPU memory and the regular GPUI snapshot.
  // Only the visible page crosses the bridge, in CPU byte order.
  bank(data: string) {
    const [index, start]: [number, number] = JSON.parse(data);
    const words = this.latest?.banks[index];
    if (!words || !Number.isInteger(start) || start < 0 || start >= words.byteLength) return '[]';
    const bytes = [];
    for (let p = start; p < Math.min(words.byteLength, start + 128); ++p) {
      bytes.push((words[p >>> 2] >>> (8 * (p & 3))) & 255);
    }
    return JSON.stringify(bytes);
  }

  picture(index: number) {
    const pixels = this.pictures[index];
    if (!pixels) return new Uint8Array();
    this.pictures[index] = null;
    return new Uint8Array(pixels);
  }

  input(index: number, value: number) {
    this.send({type: 'input', index, value});
  }

  audio(enabled: boolean) {
    if (enabled && !this.sound) {
      this.sound = new AudioContext();
      void this.sound.resume().catch(() => this.audio(false));
    } else if (!enabled && this.sound) {
      this.voices.clear();
      void this.sound.close().catch(() => {});
      this.sound = undefined;
    }
    this.updateSound();
  }

  private updateSound() {
    const context = this.sound;
    if (!context) return;
    this.meta.forEach(({controls}, index) => {
      const tone = controls?.tone;
      if (!tone) return;
      const regs = this.latest?.devices[index];
      const hz = regs?.[tone.frequency] ?? 0;
      let voice = this.voices.get(index);
      if (!this.timer || !regs?.[tone.enabled] || hz < 20 || hz > 20000) {
        voice?.stop();
        voice?.disconnect();
        this.voices.delete(index);
        return;
      }
      if (!voice) {
        voice = context.createOscillator();
        voice.type = tone.wave;
        const gain = context.createGain();
        gain.gain.value = 0.035;
        voice.connect(gain).connect(context.destination);
        voice.start();
        this.voices.set(index, voice);
      }
      voice.frequency.value = hz;
    });
  }

  resume(stops: number[], first: boolean, mode?: StepMode | 'instruction') {
    this.finished = false;
    this.send({ type: 'run', stops, mode, first });
    clearInterval(this.timer);
    this.timer = window.setInterval(() => {
      if (!this.pending) {
        this.pending = true;
        this.send({ type: 'frame' });
      }
    }, 50);
  }

  private paused() {
    this.pending = false;
    clearInterval(this.timer);
    this.timer = 0;
  }

  pause() {
    this.send({ type: 'pause' });
  }

  close() {
    this.paused();
    this.audio(false);
    this.worker.terminate();
  }
}
