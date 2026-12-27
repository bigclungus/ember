import type { Cpu } from './cpu.js';
import { hex, type Board } from './board.js';
import { keyboard } from './keyboard.js';
function element<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = '') {
  const e = document.createElement(tag);
  e.className = cls;
  e.textContent = text;
  return e;
}
function rgb(n: number, fallback: string) {
  return n
    ? 'rgb(' +
        Math.round(((n >> 5) * 255) / 7) +
        ',' +
        Math.round((((n >> 2) & 7) * 255) / 7) +
        ',' +
        (n & 3) * 85 +
        ')'
    : fallback;
}
function display(row: HTMLElement, width: number, height: number, read: (off: number) => number) {
  const shell = element('div', '', 'hw-screen'),
    canvas = element('canvas');
  canvas.setAttribute('aria-label', width + ' by ' + height + ' character display');
  canvas.width = width * 20;
  canvas.height = height * 36;
  shell.append(canvas);
  row.append(shell);
  const ctx = canvas.getContext('2d')!;
  ctx.font = '28px monospace';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  const old: number[] = [];
  let prev = -1;
  return () => {
    const cursor = read(12) & 1 ? read(8) : -1;
    for (let i = 0; i < width * height; i++) {
      const cell = read(16 + i * 4);
      if (old[i] === cell && (prev === cursor || (i !== cursor && i !== prev))) continue;
      old[i] = cell;
      let fg = rgb((cell >>> 8) & 255, '#a9ffb9'),
        bg = rgb((cell >>> 16) & 255, '#061512');
      if (cell & 0x1000000) [fg, bg] = [bg, fg];
      const x = (i % width) * 20,
        y = Math.floor(i / width) * 36,
        c = cell & 255;
      ctx.fillStyle = bg;
      ctx.fillRect(x, y, 20, 36);
      ctx.fillStyle = fg;
      if (c >= 32 && c < 127) ctx.fillText(String.fromCharCode(c), x + 10, y + 19);
      if (i === cursor || cell & 0x2000000) ctx.fillRect(x, y + 32, 20, 3);
    }
    prev = cursor;
  };
}
let audio: AudioContext | undefined;
const voices = new Set<OscillatorNode>();
export function silence() {
  for (const v of voices) {
    v.stop();
    v.disconnect();
  }
  voices.clear();
}
export function mountBoard(
  container: HTMLElement,
  cpu: Cpu & { board_clock?(time:number):void; board_input?(base:number,value:number):void },
  b: Board,
  changed: () => void,
  playing: () => boolean,
) {
  const refresh: (() => void)[] = [() => cpu.board_clock?.(Math.floor(Date.now() / 1000))];
  container.replaceChildren();
  container.classList.add('hw-widgets');
  if (!b.parts.length && !b.nodes?.length) container.textContent = 'Empty board. Add devices in Hardware.';
  for (const p of b.parts) {
    const row = element('div', '', 'hw-widget');
    const address = hex(p.base) + (p.irq < 256 ? ' · IRQ ' + p.irq : '');
    const title = element('div', '', 'hw-title'),
      info = element('div', '', 'hw-info');
    title.append(element('strong', p.kind), element('span', address));
    row.append(title);
    container.append(row);
    const read = (offset: number) => cpu.memory_read(p.base + offset) >>> 0;
    const send = (value: number) => {
      cpu.board_input?.(p.base, value);
      changed();
    };
    const text = (s: string) => {
      if (info.textContent !== s) info.textContent = s;
    };
    if (p.kind === 'Keyboard') {
      keyboard(row, send);
      refresh.push(() =>
        text(
          read(12) +
            ' / ' +
            p.x +
            ' queued · ' +
            (read(8) ? 'IRQ enabled' : 'polling') +
            (read(4) & 2 ? ' · overflow' : ''),
        ),
      );
    } else if (p.kind === 'Display') {
      refresh.push(display(row, p.x, p.y, read));
      text(p.x + ' × ' + p.y + ' characters');
    } else if (p.kind === 'GPIO') {
      const grid = element('div', '', 'hw-pins');
      let inputs = 0;
      const pins = Array.from({ length: 32 }, (_, i) => {
        const btn = element('button', String(i));
        btn.type = 'button';
        btn.onclick = () => {
          inputs ^= 1 << i;
          send(inputs);
        };
        grid.append(btn);
        return btn;
      });
      row.append(grid);
      let previous = '';
      refresh.push(() => {
        const bits = read(0),
          dir = read(8),
          version = bits + ':' + dir;
        if (version !== previous)
          pins.forEach((pin, i) => {
            pin.disabled = !!(dir & (1 << i));
            pin.setAttribute('aria-pressed', String(!!(bits & (1 << i))));
            pin.title = 'Pin ' + i + (pin.disabled ? ' · lamp' : ' · toggle input');
          });
        previous = version;
        text('Switches / output lamps · pending ' + hex(read(16)));
      });
    } else if (p.kind === 'Timer') {
      refresh.push(() =>
        text(
          read(4) * 4294967296 +
            read(0) +
            ' ticks · ' +
            p.x +
            ' Hz · ' +
            (read(16) ? 'pending' : read(12) & 1 ? 'armed' : 'idle'),
        ),
      );
    } else if (p.kind === 'RTC') {
      refresh.push(() => {
        const date = new Date((read(4) * 4294967296 + read(0)) * 1000);
        text(
          (isNaN(+date) ? 'Out of date range' : date.toISOString().slice(0, 19).replace('T', ' ') + ' UTC') +
            (read(20) ? ' · alarm' : read(16) ? ' · armed' : ''),
        );
      });
    } else {
      const button = element('button', 'Enable audio');
      button.type = 'button';
      row.append(button);
      let enabled = false,
        voice: OscillatorNode | undefined;
      button.onclick = async () => {
        try {
          audio ??= new AudioContext();
          await audio.resume();
          enabled = !enabled;
          button.textContent = enabled ? 'Mute' : 'Enable audio';
          changed();
        } catch {
          button.textContent = 'Audio unavailable';
        }
      };
      refresh.push(() => {
        const hz = read(0),
          on = !!read(4);
        text(hz + ' Hz · ' + (on ? 'on' : 'off'));
        if (voice && !voices.has(voice)) voice = undefined;
        if (audio && enabled && playing() && on && hz >= 20 && hz <= 20000) {
          if (!voice) {
            voice = audio.createOscillator();
            voices.add(voice);
            voice.type = 'square';
            const gain = audio.createGain();
            gain.gain.value = 0.035;
            voice.connect(gain).connect(audio.destination);
            voice.start();
          }
          voice.frequency.value = hz;
        } else if (voice) {
          voice.stop();
          voice.disconnect();
          voices.delete(voice);
          voice = undefined;
        }
      });
    }
    row.append(info);
  }
  return refresh;
}
