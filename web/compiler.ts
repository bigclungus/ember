import type { Cpu } from './cpu.js';
import { inspectorTypes, type WireType } from './types.js';
import { Diagnostic, type Tree, type Token, type Span } from './language.js';
import { analysis, type WireAnalysis, type Analysis, type Binding } from './analysis.js';
import { program, type Image, type Program, type LineAddresses } from './assembler.js';
import { request, Op } from './toolchain.js';


export const ENTRY = '/main';
export const workspaceManifest = '/ember.workspace.toml';
export type Pins = ReadonlyMap<string,{commit:string}>;

// Reuse the compiler's TOML parser and path validation in the entry picker.
// An invalid manifest is reported by the build, leaving all files editable.
export function workspaceMembers(text?:string) {
  if (text === undefined) return [];
  const result = request<{ Ok?: string[] }>(Op.ReadWorkspace, text);
  return result.Ok ?? [];
}

export function projectPath(path: string, root: string) {
  if (path.startsWith('workspace:/')) return path.slice('workspace:'.length);
  return path.startsWith('/') ? root + path : path;
}

interface Origin { file: string; line: number; delta: number; end: number }
export interface Build {
  definitions: Record<string, Span>;
  packageAliases?: {files: string[]; redirects: Record<string,string>}[];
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
  dynamicPanics: Set<number>;
  diagnostics: Diagnostic[];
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

// Dynamic messages are Char slices in A:B at HALT. Use the debugger's
// memory snapshot so a board worker and a local CPU behave the same way.
export function faultReason(build: Build, cpu: Cpu) {
  const fallback = build.faults.get(cpu.pc());
  if (!fallback || !build.dynamicPanics.has(cpu.pc())) return fallback;
  const base = cpu.register_a() >>> 0, size = cpu.register_b() >>> 0;
  if (!size) return fallback;
  if (!build.program || base + size > build.program.memoryBytes)
    return fallback + ' (invalid message slice)';
  let text = 'Panic: ';
  for (let i = 0; i < Math.min(size, 4096); i++) text += String.fromCharCode(cpu.memory_byte(base + i));
  return size > 4096 ? text + '…' : text;
}

export function stopReason(build: Build, cpu: Cpu) {
  const reason = faultReason(build, cpu);
  if (!reason) return;
  const span = build.locations[cpu.pc()];
  if (!span) return reason;
  const at = sourceSpan(build,span);
  return reason + ' at ' + (at.file ? at.file + ' ' : '') + 'line ' + at.line;
}
export function location(v: Binding) { return '[f ' + (v.offset < 0 ? '- ' : '+ ') + Math.abs(v.offset) + ']'; }

export function validPath(path: string) { return request<boolean>(Op.ValidPath,path); }

interface WireNode extends Omit<Tree,'children'|'declared'|'typeArgs'|'typeParams'> {
  children:number[]; declared:string; typeArgs:string[]; typeParams:string[];
}
import {board} from './board.js';
interface WireBuild {
  definitions: Record<string, Span>;
  packageAliases?: {files: string[]; redirects: Record<string,string>}[];
  missing?: string;
  source:string; origins:Origin[]; included:string[]; tokens:Token[];
  ast:number|null; nodes:WireNode[]; types:Record<string,WireType>; analysis:WireAnalysis|null;
  lines:number[]; faults:Record<string,string>; dynamicPanics:number[];
  assembly:string|null; program:Image|null; diagnostics:{at:Span;reason:string;file:string|null}[];
}

// The compiler uses project-relative keys. The IDE keeps workspace paths so
// switching between sibling projects never changes editor or breakpoint IDs.
export function compile(source: string, files: ReadonlyMap<string,string> = new Map(), expression?: string, entry = ENTRY, pins?: Pins): Build {
  const {input, library, root} = projectInput(source, files, entry, expression, pins);
  return compileInput(input, library, root, entry, expression);
}

export function projectInput(source: string, files: ReadonlyMap<string,string>, entry: string, expression?: string, pins?: Pins) {
  const root = entry.slice(0, Math.max(0, entry.lastIndexOf('/')));
  const local = new Map<string,string>();
  const workspace = files.get(workspaceManifest);
  const member = root.slice(1);
  const members = workspaceMembers(workspace);
  const siblings = members.includes(member) ? members.filter(x => x !== member).map(x => '/' + x + '/') : [];
  for (const [path, text] of files) {
    if (!path.startsWith('/')) local.set(path, text); // pinned repository keys
    else {
      if (path.startsWith(root + '/')) local.set(path.slice(root.length), text);
      // This namespace is unreachable through an absolute Ember include.
      if (siblings.some(dir => path.startsWith(dir))) local.set('workspace:' + path, text);
    }
  }
  const selected = entry.slice(root.length);
  const isLibrary = selected === '/lib.mbr' || selected === '/lib.ember';
  const library = expression !== undefined ? undefined : isLibrary ? selected :
    !source.trim() ? ['/lib.mbr','/lib.ember'].find(p=>local.has(p)) : undefined;
  const commits = pins && Object.fromEntries([...pins].map(([key, pin]) => [key, pin.commit]));
  const input = [library && !isLibrary ? local.get(library)! : source, Object.fromEntries(local),
    expression, {workspace, member, commits}];
  return {input, library, root};
}

function compileInput(input: unknown[], library: string | undefined, root: string, entry: string, expression?: string): Build {
  const b = expression === undefined ? request<WireBuild>(Op.Compile,JSON.stringify(input),library?1:board?.base??0)
    : request<WireBuild>(Op.Inspect,JSON.stringify(input));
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
  function workspacePath(path: string) {
    if (library && (path === ENTRY || path === '/lib.mbr')) return root + library;
    if (path === ENTRY) return entry;
    return projectPath(path, root);
  }
  if (library) b.included.push(library);
  for (const row of b.origins) row.file = workspacePath(row.file);
  for (const group of b.packageAliases ?? []) group.files = group.files.map(workspacePath);
  const diagnostics = b.diagnostics.map(({at,file,reason})=>{
    const path = file ? workspacePath(file) : library ? root + library : entry !== ENTRY ? entry : undefined;
    return new Diagnostic({...at,file:path},reason);
  });
  return {library:library && root + library,definitions:b.definitions,packageAliases:b.packageAliases,missing:b.missing,source:b.source,origins:b.origins,included:new Set(b.included.map(workspacePath)),tokens:b.tokens,
    ast:b.ast ? nodes[b.ast] : undefined,analysis:b.analysis ? analysis(b.analysis,nodes,types) : undefined,
    assembly:b.assembly ?? undefined,lines,addresses,locations,program:image,
    dynamicPanics:new Set(b.dynamicPanics),
    faults:new Map(Object.entries(b.faults).map(([pc,msg])=>[+pc,msg])),
    diagnostics, error:diagnostics[0]};
}
