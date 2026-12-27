// Exercise the same WASM bus and workspace TypeScript as the board worker.
// The headless debugger reads snapshots, never MMIO transactions.
import { Machine } from './machine.js';
import { expandDevices } from './device-files.js';
import { definitions } from './sdk-loader.js';
import { cpuExports } from './cpu.js';
import { cpuModule } from './toolchain.js';
import { starter } from './board.js';
import type { Build } from './compiler.js';
import type { Program } from './assembler.js';
import { loadImage } from './runtime.js';

export async function starterCpu() {
  const board = starter();
  const sources = expandDevices(board, []);
  const specs = await definitions(board, sources);
  let sim: Machine;
  const core = cpuExports(new WebAssembly.Instance(cpuModule, { board: {
    transfer: (address:number, op:number, value:number) => sim.transfer(address,op,value),
  }}));
  function read(address: number) {
    for (const device of sim.devices) {
      const off = address - device.config.base;
      if (off < 0 || off >= device.config.bytes) continue;
      if (device.buffer && device.spec.buffer && off >= device.spec.buffer.offset)
        return device.buffer[(off - device.spec.buffer.offset)/4];
      const reg = Object.entries(device.spec.registers).find(([,r]) => r.offset === off);
      return reg ? device.peek()[reg[0]] : 0;
    }
    return core.memory_read(address);
  }
  return {
    ...core,
    load(program: Program, build?: Build) {
      loadImage(core,program,build,board);
      sim = new Machine(core,board,specs);
    },
    step: () => sim.tick(),
    memory_read: read,
    memory_byte: (a: number) => (read(a & ~3) >>> ((a & 3) * 8)) & 255,
    input: (base:number, value:number) => sim.input(sim.devices.findIndex(d => d.config.base === base),value),
  };
}
