import { definePeripheral, ro32, rw32, settings } from '../sdk.js';

// One word per character. Bits 0..7 hold ASCII, then foreground and background RGB332.
const columns = settings.columns ?? 40, rows = settings.rows ?? 12;
function rgb(n: number, fallback: string) {
  if (!n) return fallback;
  return 'rgb(' + Math.round((n >> 5) * 255 / 7) + ',' + Math.round(((n >> 2) & 7) * 255 / 7) + ',' + (n & 3) * 85 + ')';
}

export default definePeripheral({
  name: 'Display',
  registers: {
    columns: ro32(0, columns), // Characters per row.
    rows: ro32(4, rows),       // Number of rows.
    cursor: rw32(8),           // Index of the cursor cell.
    control: rw32(12),         // Bit 0 enables the cursor.
  },
  buffer: { offset: 16, words: columns * rows },
  ports: {}, clocks: {},
  initial: () => ({}),
  risingEdge({ nextRegs }) { nextRegs.control &= 1; },
  canvas: { width: 20 * columns, height: 36 * rows },
  render(ctx, { regs, buffer }) {
    ctx.font = '28px monospace';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    for (let i = 0; i < columns * rows; i++) {
      const cell = buffer![i], ch = cell & 255;
      const x = (i % columns) * 20, y = Math.floor(i / columns) * 36;
      let fg = rgb((cell >>> 8) & 255, '#a9ffb9'), bg = rgb((cell >>> 16) & 255, '#061512');
      if (cell & 0x1000000) [fg, bg] = [bg, fg];
      ctx.fillStyle = bg;
      ctx.fillRect(x, y, 20, 36);
      ctx.fillStyle = fg;
      if (ch >= 32 && ch < 127) ctx.fillText(String.fromCharCode(ch), x + 10, y + 19);
      if ((regs.control && i === regs.cursor) || cell & 0x2000000) ctx.fillRect(x, y + 32, 20, 3);
    }
  },
});
