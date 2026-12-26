// Physical byte addresses, matching the Rust memory and stack layout.
import { metadata, disconnected } from './toolchain.js';
export const { memory: MEMORY_BYTES, stack: STACK_BOTTOM } = metadata;

// Exports from web/src/lib.rs. WebAssembly i32 results are signed JS numbers.
export interface Cpu {
  encode(op: number, dst: number, operand: number, offset?: number): number;
  valid_instruction(word: number): number;
  reset(): void;
  configure(memory: number, stack: number): number;
  enable_stack(): number;
  append(word: number): number;
  step(): number;
  retired(): number;
  board_lines(irq:number, waiting:number):void;
  board_share(start:number,bytes:number):number;
  dma_write(address:number,value:number):number;
  call_depth(): number;
  register_cause(): number;
  register_s(): number;
  register_a(): number;
  register_b(): number;
  register_c(): number;
  register_d(): number;
  register_e(): number;
  register_f(): number;
  register_sp(): number;
  pc(): number;
  take_write(): number;
  memory_byte(address: number): number;
  memory_read(address: number): number;
  board_init(start:number,hz:number,epoch:number): number;
  board_attach(kind:number,base:number,irq:number,x:number,y:number): number;
  board_input(base:number,value:number): void;
  board_clock(seconds:number): void;
  device_add(address: number, kind: number): number;
  device_handler(address: number, handler: number): number;
  device_set_switch(address: number, value: number): number;
  device_state(address: number): number;
  text_stage_clear(): void;
  text_stage_push(byte: number): number;
  text_submit(address: number): number;
  text_length(address: number): number;
  text_byte(address: number, index: number): number;
}

const arities: { [K in keyof Cpu]: Parameters<Cpu[K]>['length'] } = {
  encode: 4, valid_instruction: 1, reset: 0, configure: 2, enable_stack: 0, append: 1, step: 0, retired:0, board_lines:2, dma_write:2, board_share:2, call_depth: 0,
  register_cause: 0, register_s: 0, register_a: 0, register_b: 0, register_c: 0, register_d: 0, register_e: 0, register_f: 0, register_sp: 0, pc: 0,
  board_init:3, board_attach:5, board_input:2, board_clock:1,
  take_write: 0, memory_byte: 1, memory_read: 1, device_add: 2, device_handler: 2, device_set_switch: 2, device_state: 1,
  text_stage_clear: 0, text_stage_push: 1, text_submit: 1, text_length: 1, text_byte: 2,
};

export async function instantiateCpu(bytes: BufferSource): Promise<Cpu> {
  const { instance } = await WebAssembly.instantiate(bytes,disconnected);
  return cpuExports(instance);
}

export function cpuExports(instance: WebAssembly.Instance): Cpu {
  for (const [name, count] of Object.entries(arities)) {
    const fn = instance.exports[name];
    if (typeof fn !== 'function' || fn.length !== count) {
      throw new Error(`Incompatible EmberCPU module, expected ${name} with ${count} arguments`);
    }
  }
  return instance.exports as WebAssembly.Exports & Cpu;
}
