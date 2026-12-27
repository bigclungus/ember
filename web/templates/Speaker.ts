import { definePeripheral, rw32 } from '../sdk.js';

// The audio output plays only while the user has enabled audio and the board is running.
export default definePeripheral({
  name: 'Speaker',
  controls: { tone: { frequency: 'frequency', enabled: 'enabled', wave: 'square' } },
  registers: {
    frequency: rw32(0, 440), // Pitch in Hz.
    enabled: rw32(4),        // Bit 0 opens the gate.
  },
  ports: {}, clocks: {},
  initial: () => ({}),
  risingEdge({ nextRegs }) { nextRegs.enabled &= 1; },
  status: r => r.frequency + ' Hz · ' + (r.enabled ? 'on' : 'off'),
});
