import { definePeripheral, irqLine, ro32, rw32, w1c32 } from '../sdk.js';

// One bit per pin. Set a direction bit to drive an output instead of reading a switch.
export default definePeripheral({
  name: 'GPIO',
  controls: { switches: { pins: 'pins', direction: 'direction' } },
  registers: {
    pins: ro32(0),       // Combined input and output levels.
    output: rw32(4),     // Output latch.
    direction: rw32(8),  // One selects output.
    mask: rw32(12),      // Interrupt enable bits.
    pending: w1c32(16),  // Write ones to acknowledge captured edges.
    rising: rw32(20),    // Capture low to high transitions.
    falling: rw32(24),   // Capture high to low transitions.
  },
  ports: {}, clocks: {}, irq: irqLine(),
  initial: () => ({ inputs: 0 }),
  comb({ regs, state }) {
    const pins = (state.inputs & ~regs.direction) | (regs.output & regs.direction);
    return { irq: !!(regs.pending & regs.mask), read: { pins } };
  },
  risingEdge({ input, regs, nextRegs, state, next }) {
    if (input === undefined) return;
    const rising = ~state.inputs & input & regs.rising;
    const falling = state.inputs & ~input & regs.falling;
    nextRegs.pending |= (rising | falling) & ~regs.direction;
    next.inputs = input;
  },
  status: r => 'Pending 0x' + r.pending.toString(16),
});
