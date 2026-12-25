import { request, Op, metadata } from './toolchain.js';


export type LineAddresses = ({ start: number; end: number } | undefined)[];
export type Device = { name: string; address: number } & (
  | { kind: 'lamp'; width?: never; handler?: never }
  | { kind: 'switch' | 'textin'; width?: never; handler?: number }
  | { kind: 'textout'; width: number; handler?: never }
);
export interface Program {
  memoryBytes: number;
  stackBytes: number;
  words: number[];
  devices: Device[];
  stackEnabled: boolean;
  symbols: ReadonlyMap<string, number>;
}
const { ops:names, registers:regs } = metadata;
export const ops: Readonly<Record<string, number>> = Object.fromEntries(names.map((n,i)=>[n,i]).filter(([n])=>n));
export const registers: readonly string[] = regs;
export function disassemble(word: number) { return request<string>(Op.Disassemble, '', word); }

export interface Image extends Omit<Program,'symbols'> {
  symbols: Record<string,number>;
  addresses: ({start:number; end:number} | null)[];
}
export function program({symbols,addresses,...image}: Image, ranges: LineAddresses): Program {
  addresses.forEach((r,i)=>{ if (r) ranges[i] = r; });
  return {...image,symbols:new Map(Object.entries(symbols))};
}
export function assemble(source: string, addresses: LineAddresses = []) {
  const result = request<{Ok:Image}|{Err:string}>(Op.Assemble,source);
  if ('Err' in result) throw new Error(result.Err);
  return program(result.Ok,addresses);
}
