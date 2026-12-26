import { definePeripheral, rw32, ro32, w1c32, clock, ramPort, irqLine } from './sdk.js';
import type { Board } from './board.js';

export const textBoard = (): Board => ({
  version: 1,
  hz: 27000000,
  base: 0xe0000,
  parts: [],
  nodes: [{ source: 'Text720', base: 0xe0000, bytes: 128, irq: 1, ports: { vram: 'video' } }],
  banks: [
    {
      name: 'video',
      base: 0xe1000,
      system: false,
      bytes: 14400,
      latency: 1,
      lanes: 2,
      interval: 1,
      policy: 'round-robin',
    },
  ],
});
const palette = [
  0x101929, 0x345bea, 0x46c986, 0x36cdd3, 0xf46565, 0xc274df, 0xeea655, 0xd4dbe6, 0x536380, 0x80aaff,
  0x71e5bf, 0x83eef5, 0xff9970, 0xffafe3, 0xffdd88, 0xffffff,
];
const colors: Record<string, ReturnType<typeof rw32>> = {};
palette.forEach((rgb, i) => (colors['color' + i] = rw32(0x40 + 4 * i, rgb)));

// Printable ASCII in codepoint order. Each base-32 digit describes five
// pixels of a row. Pad each glyph into its own eight-byte cell in the ROM.
const rows = [
  '0000000 4444404 aa00000 aavavaa 4fke5u4 ph248j3 cin8lik 4400000',
  '2488842 8422248 0alela0 004v400 0000048 000v000 0000004 112448g',
  'ehjlphe 4c4444e eh1248v u11211u 26aiv22 vggu11u 68guhhe v124888',
  'ehhehhe ehhf12c 0004040 0004048 1248421 00v0v00 g84248g eh12404',
  'ehlnlgf ehhhvhh uhhuhhu eggggge uhhhhhu vgguggv vgguggg eggnhhe',
  'hhhvhhh e44444e 72222ic hikokih ggggggv hrllhhh hpljhhh ehhhhhe',
  'uhhuggg ehhhlib uhhukih egge11u v444444 hhhhhhe hhhhha4 hhhllla',
  'hha4ahh hha4444 v1248gv e88888e gg84421 e22222e 4ah0000 000000v',
  '8400000 00e1fhf gguhhhu 00fgggf 11fhhhf 00ehvge 348u888 0fhhf1e',
  'gguhhhh 40c444e 202222c ggikoki c44444e 00qllll 00uhhhh 00ehhhe',
  '00uhhug 00fhhf1 00moggg 00fge1u 88u8887 00hhhhf 00hhha4 00hhlla',
  '00ha4ah 00hhf1e 00v248v 3448443 4444444 o44244o 000di00',
];
const rom = new Uint8Array(256 * 8);
rows
  .flatMap((group) => group.split(' '))
  .forEach((glyph, index) => {
    for (let y = 0; y < 7; y++) rom[(32 + index) * 8 + y] = parseInt(glyph[y], 32) << 2;
  });

export const text720 = definePeripheral({
  name: 'Text720',
  ports: { vram: ramPort(16, 14400) },
  irq: irqLine(),
  // 24 active intervals + one blank interval, equivalent to 720 + 30 lines.
  clocks: { slice: clock(1500) },
  registers: {
    control: rw32(0, 1),
    status: ro32(4),
    cursor: rw32(8),
    page: rw32(12),
    irqEnable: rw32(16),
    irqStatus: w1c32(20),
    frames: ro32(24),
    ...colors,
  } as Record<string, ReturnType<typeof rw32>>,
  initial: () => ({
    phase: 0,
    front: 0,
    fetching: false,
    pending: false,
    miss: false,
    scan: new Uint32Array(3600),
  }),
  comb({ state, regs }) {
    return {
      irq: !!(regs.irqEnable & regs.irqStatus & 1),
      read: {
        status: +(state.phase === 24) | (+state.pending << 1) | (state.front << 2) | (+state.miss << 3),
      },
    };
  },
  risingEdge({ next, state, regs, nextRegs, ports, edges, write }) {
    if (write?.name === 'page') next.pending = true;
    if (!edges.has('slice')) return;
    next.phase = (state.phase + 1) % 25;
    if (next.phase === 24) {
      if (state.pending) {
        next.front = regs.page & 1;
        next.pending = write?.name === 'page';
      }
      nextRegs.frames++;
      nextRegs.irqStatus |= 1;
      // Frame-granularity scanout. Fetch the selected page over the real bus.
      ports.vram.take(); // Discard a late response from an earlier blank.
      next.fetching = !ports.vram.busy;
      if (next.fetching) ports.vram.read(next.front * 7200, 3600);
      else next.miss = true;
    }
    if (next.phase === 0) {
      const frame = ports.vram.take();
      next.miss = !frame || !state.fetching;
      if (frame && state.fetching) next.scan = frame.slice();
    }
  },
  canvas: { width: 1280, height: 720 },
  render(ctx, { state, regs }) {
    const frame = ctx.createImageData(1280, 720);
    const pixels = new Uint32Array(frame.data.buffer);
    const rgb = palette.map((_, i) => {
      const v = regs['color' + i];
      return 0xff000000 | ((v & 255) << 16) | (v & 65280) | ((v >> 16) & 255);
    });
    for (let i = 0; i < 3600; i++) {
      const cell = regs.control & 1 ? state.scan[i] : 0;
      const cursor = (regs.control & 3) === 3 && regs.cursor === i;
      const origin = Math.floor(i / 80) * 16 * 1280 + (i % 80) * 16;
      for (let y = 0; y < 8; y++) {
        const row = rom[(cell & 255) * 8 + y];
        for (let x = 0; x < 8; x++) {
          const p = origin + 2 * y * 1280 + 2 * x;
          const color =
            rgb[cursor && y === 7 ? 15 : (row >> (7 - x)) & 1 ? (cell >> 8) & 15 : (cell >> 12) & 15];
          pixels[p] = pixels[p + 1] = pixels[p + 1280] = pixels[p + 1281] = color;
        }
      }
    }
    ctx.putImageData(frame, 0, 0);
  },
});

export function demo720() {
  return `// Text720 • 80 columns, 45 rows, two pages in video RAM.
// Each 16-bit cell holds an ASCII character and a foreground palette index.
static frames: Uint = 0;

fn cell(ch: Char, color: Uint): Word {
    ((color << 8) | (ch as Uint)) as Word
}

/// Write to page 1 while the display is still showing page 0.
/// The CPU writes two cells at a time, starting at an even column.
fn print(row: Uint, column: Uint, text: &Char, color: Uint) {
    let backPage = 0xE1000 + 7200;
    let address = backPage + (row * 80 + column) * 2;
    let i = 0;
    while i < text.size {
        let left = cell(text[i], color);
        let right = cell(' ', color);
        if i + 1 < text.size {
            right = cell(text[i + 1], color);
        }
        *(address as *Word) = left | (right << 16);
        address = address + 4;
        i = i + 2;
    }
}

/// Acknowledge the display interrupt by writing a one to its pending bit.
fn onVblank() {
    *(0xE0014 as *Word) = 1;
    frames = frames + 1;
}

// Interrupt entry must preserve the interrupted registers and return with IRET.
asm fn vblankIRQ() {
    @asm:push a, b, c, d, e, f
    call onVblank
    @asm:pop f, e, d, c, b, a
    iret
}

fn main() {
    print(18, 28, "E M B E R   /   7 2 0 P", 10);
    print(21, 28, "80 x 45   TEXT DISPLAY", 15);
    print(23, 28, "PAGE 1    IRQ 1    60 Hz", 9);
    print(26, 28, "READY >", 14);

    *(0xE0008 as *Uint) = 26 * 80 + 36;  // Cursor cell
    *(0xE0000 as *Word) = 3;             // Enable display and cursor

    // IRQ 1 uses vector address 4 + 4 * 1. Switch pages at the next vblank.
    *(8 as *() -> ()) = vblankIRQ;
    *(0xE0010 as *Word) = 1;
    *(0xE000C as *Word) = 1;
    asm { enableint }

    // The CPU can keep working while the display fetches the page.
    let work = 0;
    loop { work = work + 1; }
}
`;
}
