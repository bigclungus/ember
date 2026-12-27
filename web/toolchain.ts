// The editor and debugger share this instance. Cache-bust the binary with
// exactly the same release query as the importing modules.
async function load() {
  const url = new URL('ember_cpu_web.wasm', import.meta.url);
  url.search = new URL(import.meta.url).search;
  if (url.protocol === 'file:') return (await import('node:fs/promises')).readFile(url);
  const response = await fetch(url);
  if (!response.ok) throw new Error('HTTP ' + response.status);
  return response.arrayBuffer();
}

export const disconnected = {board:{transfer:()=>-1}};
async function instantiate() {
  try { return await WebAssembly.instantiate(await load(),disconnected); }
  catch (error) {
    if (typeof document !== 'undefined') {
      for (const id of ['status','asm-status','compiler-status']) {
        const el = document.getElementById(id);
        if (el) el.textContent = 'Could not load EmberCPU. ' + String(error);
      }
    }
    throw error;
  }
}
export const { instance, module: cpuModule } = await instantiate();
const wasm = instance.exports as WebAssembly.Exports & {
  memory: WebAssembly.Memory;
  request_input(size: number): number;
  request(op: number, arg: number): number;
  response_size(): number;
};
const encoder = new TextEncoder(), decoder = new TextDecoder();
export const enum Op { Metadata, Assemble, Disassemble, Compile, Lex, Upgrade, ValidPath, Inspect, Test, ParseToml, WriteToml, ReadLock, ReadWorkspace }

export function request<T>(op: Op, text = '', arg = 0): T {
  const bytes = encoder.encode(text);
  const input = wasm.request_input(bytes.length);
  new Uint8Array(wasm.memory.buffer, input, bytes.length).set(bytes);
  const output = wasm.request(op, arg);
  // Rust may have grown memory during either call.
  const size = wasm.response_size();
  if (!size) throw new Error('Invalid Ember toolchain request');
  return JSON.parse(decoder.decode(new Uint8Array(wasm.memory.buffer, output, size)));
}

export function toml<T>(op: Op.ParseToml | Op.WriteToml | Op.ReadLock, text: string): T {
  const result = request<{ Ok: T } | { Err: string }>(op, text);
  if ('Err' in result) throw Error(result.Err);
  return result.Ok;
}

export const metadata = request<{
  ops:string[]; registers:string[]; memory:number; stack:number; keywords:string; pattern:string;
}>(Op.Metadata);
