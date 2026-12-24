import type { Cpu } from './cpu.js';
import { inspectorTypes, type WireType } from './types.js';
import { Diagnostic, type Tree, type Token, type Span } from './language.js';
import { analysis, type WireAnalysis, type Analysis, type Binding } from './analysis.js';
import { program, type Image, type Program, type LineAddresses } from './assembler.js';
import { request, Op } from './toolchain.js';


export const ENTRY = '/main';

interface Origin { file: string; line: number; delta: number; end: number }
export interface Build {
  library?: string;
  missing?: string;
  source: string;
  origins: Origin[];
  included: Set<string>;
  tokens: Token[];
  ast?: Tree;
  analysis?: Analysis;
  assembly?: string;
  lines: Span[];
  addresses: LineAddresses;
  locations: Span[];
  program?: Program;
  faults: Map<number,string>;
  heapFaults: Set<number>;
  error?: Diagnostic;
}
// The compiler and line stepper use unique expanded lines. Translate back at
// the editor boundary, including UTF-16 offsets for selecting the original text.
export function sourceSpan(build: Build, at: Span): Span {
  const row = build.origins[at.line-1];
  if (!row || at.file) return !at.file && build.library ? {...at,file:build.library} : at;
  const start = at.start + row.delta;
  // Find the final expanded line without rescanning large function bodies
  // on every debugger refresh. end - delta is the expanded line's end.
  let lo = at.line-1, hi = build.origins.length-1;
  while (lo < hi) {
    const mid = (lo+hi) >>> 1, candidate = build.origins[mid];
    if (at.end <= candidate.end-candidate.delta) hi = mid;
    else lo = mid+1;
  }
  const last = build.origins[lo];
  const end = last?.file === row.file ? at.end + last.delta : row.end;
  return {file:row.file, line:row.line, col:at.col, start, end:Math.max(start,end)};
}

// Heap helpers halt with the caller's return address at the top of the stack.
// Attribute a shared helper to the call that failed, including indirect calls.
export function sourcePC(build: Build, cpu: Cpu) {
  const pc = cpu.pc() >>> 0;
  return build.heapFaults.has(pc) ? (cpu.memory_read(cpu.register_sp()) >>> 0) - 4 : pc;
}
export function stopReason(build: Build, cpu: Cpu) {
  const reason = build.faults.get(cpu.pc());
  if (!reason) return;
  const span = build.locations[sourcePC(build,cpu)];
  if (!span) return reason;
  const at = sourceSpan(build,span);
  return reason + ' at ' + (at.file ? at.file + ' ' : '') + 'line ' + at.line;
}
export function location(v: Binding) { return '[f ' + (v.offset < 0 ? '- ' : '+ ') + Math.abs(v.offset) + ']'; }

export function validPath(path: string) { return request<boolean>(Op.ValidPath,path); }

interface WireNode extends Omit<Tree,'children'|'declared'|'typeArgs'|'typeParams'> {
  children:number[]; declared:string; typeArgs:string[]; typeParams:string[];
}
interface WireBuild {
  missing?: string;
  source:string; origins:Origin[]; included:string[]; tokens:Token[];
  ast:number|null; nodes:WireNode[]; types:Record<string,WireType>; analysis:WireAnalysis|null;
  lines:number[]; faults:Record<string,string>; heapFaults:number[];
  assembly:string|null; program:Image|null; error:{at:Span;reason:string;file:string|null}|null;
}

export function compile(source: string, files: ReadonlyMap<string,string> = new Map(), expression?: string): Build {
  const library = expression===undefined && !source.trim() ? ['/lib.mbr','/lib.ember'].find(p=>files.has(p)) : undefined;
  const input = [library ? files.get(library)! : source,Object.fromEntries(files)];
  const b = expression === undefined ? request<WireBuild>(Op.Compile,JSON.stringify(input),library?1:0)
    : request<WireBuild>(Op.Inspect,JSON.stringify([...input,expression]));
  const types = inspectorTypes(b.types);
  const args = (a:string[]) => a.length ? a.map(k=>types.get(k)!) : undefined;
  const nodes: Tree[] = b.nodes.map(n=>({...n,children:[],declared:types.get(n.declared),
    typeArgs:args(n.typeArgs),typeParams:args(n.typeParams)}));
  b.nodes.forEach((n,i)=>{nodes[i].children=n.children.map(id=>nodes[id]);});
  const addresses: LineAddresses = [], locations: Span[] = [];
  const lines = b.lines.map(id=>nodes[id]);
  const image = b.program ? program(b.program,addresses) : undefined;
  addresses.forEach((range,i)=>{
    if (range) for(let pc=range.start;pc<=range.end;pc++) locations[pc]=lines[i];
  });
  if (library) {
    b.included.push(library);
    for (const row of b.origins) if (row.file===ENTRY || row.file==='/lib.mbr') row.file=library;
    if (b.error && (!b.error.file || b.error.file===ENTRY || b.error.file==='/lib.mbr')) b.error.file=library;
  }
  const error = b.error && new Diagnostic({...b.error.at,file:b.error.file ?? undefined},b.error.reason);
  return {library,missing:b.missing,source:b.source,origins:b.origins,included:new Set(b.included),tokens:b.tokens,
    ast:b.ast ? nodes[b.ast] : undefined,analysis:b.analysis ? analysis(b.analysis,nodes,types) : undefined,
    assembly:b.assembly ?? undefined,lines,addresses,locations,program:image,
    faults:new Map(Object.entries(b.faults).map(([pc,msg])=>[+pc,msg])),
    heapFaults:new Set(b.heapFaults),error:error ?? undefined};
}
