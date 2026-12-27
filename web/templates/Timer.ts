import { clock, definePeripheral, irqLine, ro32, rw32, settings, w1c32 } from '../sdk.js';

// Deadlines are measured in virtual ticks. Pausing the CPU pauses this clock.
const rate = settings.rate ?? 1000;
export default definePeripheral({
  name: 'Timer',
  registers: {
    low: ro32(0),      // Low half of the tick count.
    high: ro32(4),     // High half of the tick count.
    interval: rw32(8), // Number of ticks per period. Zero disarms.
    control: rw32(12), // Bit 0 arm, bit 1 repeat, bit 2 enable IRQ.
    pending: w1c32(16), // Write one to acknowledge.
  },
  ports: {}, clocks: { tick: clock(rate) }, irq: irqLine(),
  initial: () => ({ ticks: 0, deadline: 0 }),
  comb({ regs, state }) {
    const pending = +(!!(regs.control & 1) && state.ticks >= state.deadline);
    return {
      irq: !!(pending && (regs.control & 4)),
      read: { low: state.ticks >>> 0, high: Math.floor(state.ticks / 2 ** 32), pending },
    };
  },
  risingEdge({ next, regs, nextRegs, edges, write }) {
    if (write?.name === 'control' || write?.name === 'interval') {
      nextRegs.control &= nextRegs.interval ? 7 : 6;
      next.deadline = next.ticks + nextRegs.interval;
    }
    if (write?.name === 'pending' && (write.value & 1) && (regs.control & 1) && next.ticks >= next.deadline) {
      // Skip missed periods without introducing drift.
      if (regs.control & 2) next.deadline += (1 + Math.floor((next.ticks - next.deadline) / regs.interval)) * regs.interval;
      else nextRegs.control &= ~1;
    }
    if (edges.has('tick')) next.ticks++;
  },
  status: r => (r.high * 2 ** 32 + r.low) + ' ticks · ' + rate + ' Hz' + (r.pending ? ' · pending' : ''),
});
