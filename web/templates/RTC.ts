import { clock, definePeripheral, irqLine, rw32, w1c32 } from '../sdk.js';

// The time is wall clock seconds plus a programmable offset, split into two words.
const wall = () => BigInt(Math.floor(Date.now() / 1000));
const join = (lo: number, hi: number) => (BigInt(hi) << 32n) | BigInt(lo);
export default definePeripheral({
  name: 'RTC',
  registers: {
    low: rw32(0),       // Low 32 bits of Unix time.
    high: rw32(4),      // High 32 bits of Unix time.
    alarmLow: rw32(8),  // Alarm time, low word.
    alarmHigh: rw32(12), // Alarm time, high word.
    enabled: rw32(16),  // Bit 0 enables the alarm.
    pending: w1c32(20), // Write one to acknowledge and disarm.
  },
  ports: {}, clocks: { sample: clock(10) }, irq: irqLine(),
  initial: () => ({ offset: 0n }),
  comb({ regs, state }) {
    const now = BigInt.asUintN(64, wall() + state.offset);
    const irq = !!regs.enabled && now >= join(regs.alarmLow, regs.alarmHigh);
    return { irq, read: { low: Number(now & 0xffffffffn), high: Number(now >> 32n), pending: +irq } };
  },
  risingEdge({ next, nextRegs, write }) {
    nextRegs.enabled &= 1;
    if (write?.name === 'pending' && (write.value & 1)) nextRegs.enabled = 0;
    if (write?.name !== 'low' && write?.name !== 'high') return;
    const now = wall();
    const old = BigInt.asUintN(64, now + next.offset);
    const updated = write.name === 'low' ? (old & ~0xffffffffn) | BigInt(write.value)
      : (old & 0xffffffffn) | (BigInt(write.value) << 32n);
    next.offset = updated - now;
  },
  status(r) {
    const date = new Date((r.low + r.high * 2 ** 32) * 1000);
    return (isNaN(+date) ? 'Out of range' : date.toISOString()) + (r.pending ? ' · alarm' : '');
  },
});
