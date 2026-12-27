import { definePeripheral, irqLine, ro32, rw32, settings } from '../sdk.js';

// Board input delivers a USB key code with release and modifier flags.
const capacity = settings.capacity ?? 32;
export default definePeripheral({
  name: 'Keyboard',
  controls: { keyboard: true },
  registers: {
    data: ro32(0),    // Read one event. Zero means empty.
    status: ro32(4),  // Bit 0 ready, bit 1 overflow.
    control: rw32(8), // Bit 0 enables IRQ. Write 2 to clear overflow, 4 to flush.
    count: ro32(12),  // Number of queued events.
  },
  clocks: {}, ports: {}, irq: irqLine(),
  initial: () => ({ queue: [] as number[], overflow: false }),
  comb({ state, regs }) {
    const count = state.queue.length;
    return {
      irq: !!regs.control && count > 0,
      read: { data: state.queue[0] ?? 0, count, status: +(count > 0) | (+state.overflow << 1) },
    };
  },
  risingEdge({ next, input, read, write, nextRegs }) {
    if (read === 'data') next.queue.shift();
    if (write?.name === 'control') {
      nextRegs.control &= 1;
      if (write.value & 2) next.overflow = false;
      if (write.value & 4) next.queue = [];
    }
    if (input === undefined) return;
    if (next.queue.length < capacity) next.queue.push(input);
    else next.overflow = true;
  },
  status: r => r.count + ' / ' + capacity + ' queued' + (r.status & 2 ? ' · overflow' : ''),
});
