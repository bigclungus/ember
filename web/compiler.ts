import { NEVER, INT, BYTE, BOOL, CHAR, type Ty } from './types.js';
import { allocator, signedDivide } from './runtime.js';
import { lex, parse, Diagnostic, type Tree, type Token, type Span } from './language.js';
import { analyze, type Analysis, type Binding } from './analysis.js';
import { assemble, ops, registers, branches, tokenize, argumentsOf, type Program, type LineAddresses } from './assembler.js';
import type { Cpu } from './cpu.js';

export const ENTRY = '/main';
export function validPath(path: string) {
  return /^(?:\/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*)+$/.test(path);
}

interface Origin { file: string; line: number; delta: number; end: number }
export interface Build {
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
  if (!row || at.file) return at;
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

function expand(build: Build, files: ReadonlyMap<string,string>) {
  if (!build.source.includes('@!include')) return;
  const rows: string[] = [], origins: Origin[] = [], stack: string[] = [];
  let offset = 0, visits = 0, size = 0;
  function visit(file: string, source: string) {
    stack.push(file);
    // Only the Ember lexer knows whether a directive occurs in raw assembly,
    // a literal or a comment. Keep the ordinary strict lex after expansion.
    const includes = new Map<number,Token>();
    if (source.includes('@!include')) {
      for (const t of lex(source,[],true)) if (t.kind === 'include') includes.set(t.line,t);
    }
    let start = 0, line = 0;
    for (const text of source.split('\n')) {
      const token = includes.get(++line);
      if (token) {
        const at = {...token,file};
        const match = /^\s*@!include\s*\(([^()]*)\)\s*;?\s*(?:\/\/.*)?\s*$/.exec(text);
        if (!match) throw new Diagnostic(at,'Expected @!include(/path/to/file) on its own line');
        const path = match[1].trim();
        if (!validPath(path)) throw new Diagnostic(at,'Expected an absolute project path such as /lib/math');
        if (stack.includes(path)) throw new Diagnostic(at,'Include cycle: ' + [...stack,path].join(' → '));
        const body = files.get(path);
        if (body === undefined) throw new Diagnostic(at,'File not found: ' + path);
        // Bound repeated expansion, including diamonds with empty leaves.
        if (stack.length >= 64 || ++visits > 1024 || (size += body.length) > 1_000_000)
          throw new Diagnostic(at,'Include expansion limit exceeded');
        build.included.add(path);
        visit(path,body);
      } else {
        rows.push(text);
        origins.push({file,line,delta:start-offset,end:start+text.length});
        offset += text.length+1;
      }
      start += text.length+1;
    }
    stack.pop();
  }
  visit(ENTRY,build.source);
  if (visits) {
    build.source = rows.join('\n');
    build.origins = origins;
  }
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
export function compile(source: string, encode: Cpu['encode'], files: ReadonlyMap<string,string> = new Map()): Build {
  const build: Build = {source, origins:[], included:new Set(), tokens:[], faults:new Map(), heapFaults:new Set(), lines:[], addresses:[], locations:[]};
  try {
    expand(build,files);
    lex(build.source, build.tokens);
    build.ast = parse(build.tokens);
    build.analysis = analyze(build.ast);
    build.assembly = generate(build.analysis, build.lines, build.faults, build.heapFaults);
    build.program = assemble(build.assembly, encode, build.addresses);
    build.addresses.forEach((range, i) => {
      if (range) for (let pc = range.start; pc <= range.end; pc++) build.locations[pc] = build.lines[i];
    });
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    const line = Number(/^Line (\d+)/.exec(message)?.[1]) - 1;
    const error = e instanceof Diagnostic ? e : new Diagnostic(build.lines[line] ?? build.ast ??
      {start:0, end:0, line:1, col:1}, build.lines[line] ? message.replace(/^Line \d+: /,'') : message);
    build.error = build.origins.length ? new Diagnostic(sourceSpan(build,error.at),error.reason) : error;
  }
  return build;
}

const arithmetic = new Map(Object.entries({'+':'add','-':'sub','*':'mul','/':'div','&':'and','|':'or','^':'xor','<<':'shl','>>':'shr'}));
const compare = new Map(Object.entries({'==':'je','!=':'jne','<':'jlt','>':'jgt','<=':'jle','>=':'jge'}));
export function location(v: Binding) { return '[f ' + (v.offset < 0 ? '- ' : '+ ') + Math.abs(v.offset) + ']'; }

// Parse only the structure needed for isolation and control flow. The ordinary
// assembler still resolves operands and encodes the final instruction stream.
function embedded(body: Tree, label: () => string, raw: boolean, diverges = false) {
  const labels = new Map<string,{name:string; index:number}>();
  const rows: {at:Tree; text:string}[] = [];
  const instructions: {at:Tree; op:string; args:string[]}[] = [];
  const written = new Set<string>();
  function instruction(at: Tree, op: string, args: string[]) {
    if (!Object.hasOwn(ops,op)) throw new Diagnostic(at,'Unknown instruction ' + op);
    if (op === 'IRET' || (!raw && (op === 'RET' || op === 'CALL')) || (diverges && op === 'RET'))
      throw new Diagnostic(at,op + ' is not allowed in this asm body');
    const dst = args[0]?.toUpperCase();
    if (dst && !branches.has(op) && op !== 'PUSH' && op !== 'CMP') {
      if (dst === 'PC' || (!raw && (dst === 'SP' || dst === 'F')))
        throw new Diagnostic(at,'Cannot write ' + dst + ' in this asm body');
      written.add(dst.toLowerCase());
    }
    instructions.push({at,op,args});
    rows.push({at,text:op.toLowerCase() + (args.length ? ' '+args.join(', ') : '')});
  }
  for (const at of body.children) {
    try {
      let line = tokenize(at.text);
      const def = /^([a-z_]\w*):/i.exec(line);
      if (def) {
        const key = def[1].toUpperCase();
        if (key === 'BYTE' || registers.includes(key) || labels.has(key)) throw new Diagnostic(at,'Duplicate or reserved asm label ' + key);
        const name = label();
        labels.set(key,{name,index:instructions.length});
        rows.push({at,text:name+':'});
        line = line.slice(def[0].length).trim();
      }
      if (!line) continue;
      const match = /^(@asm:push|@asm:pop|[a-z]+)(?:\s+(.*))?$/i.exec(line);
      if (!match) throw new Diagnostic(at,'Expected an instruction, local label, @asm:push or @asm:pop');
      const op = match[1].toUpperCase(), args = argumentsOf(match[2] ?? '');
      if (op.startsWith('@')) {
        if (!args.length) throw new Diagnostic(at,op+' needs at least one register');
        for (const reg of args) instruction(at,op.slice(5),[reg]);
      } else instruction(at,op,args);
    } catch (error) {
      if (error instanceof Diagnostic) throw error;
      throw new Diagnostic(at,(error as Error).message);
    }
  }
  for (const {at,op,args} of instructions) {
    if (branches.has(op) && (args.length !== 1 || !labels.has(args[0].toUpperCase())))
      throw new Diagnostic(at,op + ' requires a label in the same asm body');
  }

  // Every reachable join in inline asm needs a single stack depth. This also
  // checks back edges and branches to a label just after the last instruction.
  const pending = [{index:0, depth:0, at:body}];
  const depths = new Map<number,number>();
  while (pending.length) {
    const {index,depth,at} = pending.pop()!;
    if (index === instructions.length) {
      if (raw) throw new Diagnostic(at,'asm fn can fall through. End the function with ret, halt or a loop');
      if (depth) throw new Diagnostic(at,'Unbalanced push/pop at asm exit');
      continue;
    }
    if (depths.has(index)) {
      if (depths.get(index) !== depth) throw new Diagnostic(at,'Different stack depths at asm branch');
      continue;
    }
    depths.set(index,depth);
    const ins = instructions[index];
    if (ins.op === 'RET' || ins.op === 'HALT') continue;
    const next = raw ? 0 : depth + (ins.op === 'PUSH' ? 1 : ins.op === 'POP' ? -1 : 0);
    if (next < 0) throw new Diagnostic(ins.at,'Cannot pop outside this asm block');
    if (branches.has(ins.op)) pending.push({index:labels.get(ins.args[0].toUpperCase())!.index,depth:next,at:ins.at});
    if (ins.op !== 'JMP') pending.push({index:index+1,depth:next,at:ins.at});
  }
  // Rename operands only. Literals, mnemonics and hex digits must survive.
  for (const row of rows) {
    const split = row.text.indexOf(' ');
    if (split < 0) continue;
    const args = row.text.slice(split+1).replace(/'[^']*'|"[^"]*"|\b[a-z_]\w*\b/gi,
      token => labels.get(token.toUpperCase())?.name ?? token);
    row.text = row.text.slice(0,split+1)+args;
  }
  return {rows,written};
}

// Code precedes static data. A holds scalar results and aggregate addresses.
// Slices use A:B. For aggregate returns the caller supplies a destination in E.
function generate(info: Analysis, lines: Span[], faults: Map<number,string>, heapFaults: Set<number>) {
  const output: string[] = [];
  let pc = 0, serial = 0, depth = 0, exit = '', useDiv = false, indirect = false;
  const loops: {start:string; end:string; depth:number}[] = [];
  const label = () => '__L' + serial++;
  const type = (n: Tree) => info.types.get(n)!;
  function emit(node: Tree, ...rows: string[]) {
    for (const row of rows) {
      const instruction = !row.startsWith('@') && !row.endsWith(':');
      if (instruction) pc += 4;
      output.push(instruction ? '  ' + row : row);
      lines.push(node);
    }
  }
  const wrappers = new Map<string,string>();
  const portNames = new Map<string,string>();
  for (const [name, device] of info.ports) {
    const {node,address,width,handler} = device;
    if (handler && !wrappers.has(handler.label)) wrappers.set(handler.label,label());
    const extra = handler ? ', ' + wrappers.get(handler.label) : node.annotation === 'textout' ? ', ' + width : '';
    const symbol = /^(?:[a-fs]|pc|sp)$/i.test(name) || /^(?:fn_|__)/i.test(name) ? '__io_' + name : name;
    portNames.set(name,symbol);
    emit(node,'@io:' + node.annotation + ' ' + symbol + ', ' + address + extra);
  }
  const main = info.main;
  emit(main.node,'@conf:stack');
  if (wrappers.size) emit(main.node,'enableint');
  emit(main.node,'call ' + main.label,'halt');
  for (const [target, wrapper] of wrappers) {
    const node = info.functions.get(target.slice(3))!.node;
    emit(node,wrapper + ':','push a','push b','push c','call ' + target,'pop c','pop b','pop a','iret');
  }
  let variables: Binding[];
  for (const fn of info.functions.values()) {
    const node = fn.node;
    variables = fn.variables;
    exit = label();
    fn.entry = pc;
    const body = node.children.at(-1)!;
    if (body.kind === 'AsmBody') {
      emit(node,fn.label + ':');
      const asm = embedded(body,label,true,node.declared === NEVER);
      for (const row of asm.rows) emit(row.at,row.text);
      fn.frame = fn.exit = fn.end = pc;
      continue;
    }
    emit(node,fn.label + ':','push f','mov f, sp');
    fn.frame = pc;
    // Spill each argument in ascending address order, even across the
    // register/stack boundary. Each register argument occupies a full stack word.
    let word = 0;
    for (const v of variables) {
      if (v.node.kind !== 'Parameter') continue;
      for (let j=v.type.size-1;j>=0;j--) {
        const i = word+j;
        if (i < 3) emit(node,'push ' + 'abc'[i]);
        else emit(node,'push d','push d','mov d, [f + ' + (i-1)*4 + ']','mov [sp + 4], d','pop d');
      }
      word += v.type.size;
      v.from = pc;
    }
    reserve(node,fn.slots-word);
    visit(node.children.at(-1)!);
    emit(node,exit + ':');
    if (node.declared!.aggregate) {
      emit(node,'mov c, e');
      store(node,node.declared!);
      emit(node,'mov a, e');
    }
    emit(node,'mov sp, f','pop f');
    fn.exit = pc;
    emit(node,'ret');
    fn.end = pc;
  }
  if (indirect) emit(main.node,'__invoke:','push d','ret');
  if (useDiv) emit(main.node,...signedDivide.split('\n'));
  if (info.helpers.size) {
    emit(main.node,...allocator(info.limit).split('\n'));
    for (const [target,reason] of [
      ['__zero','Cannot allocate zero bytes'],
      ['__oom','Out of memory'],
      ['__bad_free','Invalid or repeated free'],
    ]) {
      emit(main.node,target+':');
      if (target !== '__bad_free') emit(main.node,'pop b');
      emit(main.node,'pop e','pop d','pop s');
      heapFaults.add(pc);
      panic(main.node,reason);
    }
  }
  let data = pc;
  function append(node: Tree, name: string, words: string[], packed = false) {
    if (packed) while (words.length % 4) words.push("0");
    const bytes = words.length * (packed ? 1 : 4);
    if (data + bytes > info.limit) throw new Diagnostic(node,'Static data would overlap IO or stack');
    emit(node,name + ':');
    for (let i=0;i<words.length;i+=64) emit(node,(packed ? '@asm:byte ' : '@asm:data ') + words.slice(i,i+64).join(', '));
    data += bytes;
  }
  for (const [node,name] of info.literals) append(node,name,ascii(node),true);
  for (const [name,node] of info.globals) append(node,'__var_'+name,constant(node.children[0]),node.declared!.packed);
  if (info.helpers.size) {
    if (info.limit-data < 12) throw new Diagnostic(main.node,'No room for the heap');
    append(main.node,'__heap',[String(info.limit-data),'0']);
  }
  return output.join('\n');

  function ascii(n: Tree) { return Array.from(n.value! || '\0', c=>String(c.charCodeAt(0))); }
  function named(node: Tree) {
    const name = node.text;
    return info.targets.get(node)?.label ?? info.functions.get(name)?.label ?? portNames.get(name) ?? (name === 'null' ? '0' : '__'+name);
  }
  function constant(n: Tree): string[] {
    const x = n.children[0];
    switch (n.kind) {
      case 'Construct': case 'Tuple': {
        const t = type(n), words = Array<string>(t.size).fill('0');
        const shape = info.shapes.get(n) ?? t.shapes[0];
        if (shape.tag !== undefined) words[0] = String(shape.tag);
        n.children.forEach((init,i)=>{
          const f = n.kind === 'Tuple' ? shape.fields[i] : info.fields.get(init)!;
          const values = constant(n.kind==='Tuple' ? init : init.children[0]);
          const start = f.offset/4;
          if (f.type.packed) {
            for (let j=0;j<values.length;j++) {
              const index = start + (j>>2);
              words[index] = String((Number(words[index]) | ((Number(values[j]) & 255) << (8*(j%4)))) >>> 0);
            }
          } else values.forEach((v,j)=>words[start+j]=v);
        });
        return words;
      }
      case 'Repeat': return Array(Number(n.text)).fill(constant(x)).flat();
      case 'Array': return n.children.flatMap(constant);
      case 'String': return type(n).slice ? [info.literals.get(n)!,String(n.value!.length)] : ascii(n);
      case 'Char': return ascii(n);
      case 'Name': return [named(n)];
      case 'Sizeof': return [String(n.declared!.bytes)];
      case 'Number': return [String(Number(n.text))];
      case 'Bool': return [n.text === 'true' ? '1':'0'];
      case 'Cast': case 'Unary': {
        const word = constant(x)[0];
        // Address constants can still be symbolic until assembly. Slice-to-pointer
        // casts discard the count. Only implicit array coercion supplies a count.
        if (info.decay.has(n)) return [word,String(info.decay.get(n))];
        if (n.kind === 'Cast' && !type(n).narrow) return [word];
        const value = Number(word);
        if (!Number.isFinite(value)) throw new Diagnostic(n,'Expected a numeric constant');
        return [String(n.kind === 'Unary' ? -value>>>0 : type(n) === BOOL ? Number(!!value) : type(n) === CHAR ? value & 127 : type(n) === BYTE ? value & 255 : value)];
      }
      default: throw new Diagnostic(n,'Expected a constant');
    }
  }
  function reserve(n: Tree, words: number) {
    if (words < 5) { for (let i=0;i<words;i++) emit(n,'push a'); return; }
    const again = label();
    emit(n,'mov b, '+words,again+':','push a','sub b, 1','cmp b, 0','jne '+again);
  }
  function push(n: Tree, reg = 'a') { emit(n,'push '+reg); depth++; }
  function pop(n: Tree, reg: string) { emit(n,'pop '+reg); depth--; }
  function local(n: Tree, offset: number, reg='a') {
    emit(n,'mov '+reg+', f','sub '+reg+', '+(-offset));
  }
  function panic(n: Tree, message: string) {
    faults.set(pc,message ? 'Panic: '+message : 'Panic');
    emit(n,'halt');
  }
  function check(n: Tree, success: string) {
    const ok = label();
    emit(n,success+' '+ok);
    panic(n,'Index or range out of bounds');
    emit(n,ok+':');
  }
  function bool(n: Tree, branch: string, operand = '0') {
    const done = label();
    emit(n,'cmp a, '+operand,'mov a, 1',branch+' '+done,'mov a, 0',done+':');
  }
  function normalize(n: Tree, t: Ty) {
    if (t === BOOL) bool(n,'jne');
    if (t === BYTE) emit(n,'and a, 255');
    if (t === CHAR) emit(n,'and a, 127');
  }
  function read(n: Tree) {
    const t = type(n);
    if (t.aggregate) return;
    if (t.slice && !info.decay.has(n)) emit(n,'mov b, [a + 4]');
    emit(n,t.narrow ? 'mov a, byte [a]' : 'mov a, [a]');
    if (t !== BYTE) normalize(n,t);
  }
  // Store A (or A:B) at C. For aggregates A points to the source.
  function store(n: Tree, t: Ty) {
    if (!t.size) return;
    if (!t.aggregate) {
      emit(n,t.narrow ? 'mov byte [c], a' : 'mov [c], a');
      if (t.slice) emit(n,'mov [c + 4], b');
      return;
    }
    const loop = label();
    const unit = t.packed ? 1 : 4, width = t.packed ? 'byte ' : '';
    emit(n,'push d','mov d, '+t.bytes/unit,loop+':','mov b, '+width+'[a]','mov '+width+'[c], b','add a, '+unit,'add c, '+unit,
      'sub d, 1','cmp d, 0','jne '+loop,'pop d');
  }
  function address(n: Tree) {
    const [base,lo,hi] = n.children;
    if (n.kind === 'Name') {
      const v = info.bindings.get(n);
      if (v) local(n,v.offset);
      else emit(n,'mov a, '+(portNames.get(n.text) ?? '__var_'+n.text));
    } else if (n.kind === 'Field') {
      visit(base);
      const offset = info.fields.get(n)!.offset;
      if (offset) emit(n,'add a, '+offset);
    } else if (n.kind === 'Unary') visit(base);
    else if (n.kind === 'Index' || n.kind === 'Range') {
      const t = type(base);
      visit(base);
      if (t.array) emit(n,'mov b, '+t.length);
      push(n);
      if (!t.pointer) push(n,'b');
      visit(lo);
      if (n.kind === 'Range') {
        push(n);
        if (hi) visit(hi); else emit(n,'mov a, [sp + 4]');
        pop(n,'c');
        pop(n,'b');
        emit(n,'cmp a, b');
        check(n,'jle');
        emit(n,'cmp c, a');
        check(n,'jle');
        emit(n,'mov b, a','sub b, c','mov a, c');
      } else if (!t.pointer) {
        pop(n,'b');
        emit(n,'cmp a, b');
        check(n,'jlt');
      }
      pop(n,'c');
      if (t.stride !== 1) emit(n,'mul a, '+t.stride);
      emit(n,'add a, c');
    } else visit(n);
  }
  function call(n: Tree) {
    const [callee,...args] = n.children;
    const direct = callee.kind === 'Name' && !info.bindings.has(callee) && !info.globals.has(callee.text);
    const count = args.reduce((sum,a)=>sum+type(a).size,0);
    const returning = type(n).aggregate;
    if (!direct) { indirect = true; push(n,'d'); visit(callee); push(n); }
    if (returning) push(n,'e');
    reserve(n,count);
    depth += count;
    let i = 0;
    for (const arg of args) {
      visit(arg);
      const t = type(arg);
      emit(n,'mov c, sp');
      if (i) emit(n,'add c, '+i*4);
      // Raw asm functions see the complete ABI slot, including the high bits.
      if (t.narrow) emit(n,'mov [c], a');
      else store(n,t);
      i += t.size;
    }
    if (!direct) emit(n,'mov d, [sp + '+(count+Number(returning))*4+']');
    if (returning) local(n,info.temps.get(n)!,'e');
    for (const reg of 'abc'.slice(0,count)) pop(n,reg);
    emit(n,'call '+(direct ? named(callee) : '__invoke'));
    if (count > 3) { emit(n,'add sp, '+(count-3)*4); depth -= count-3; }
    if (returning) pop(n,'e');
    if (!direct) { pop(n,'d'); pop(n,'d'); }
  }
  function visit(n: Tree) {
    const [x,y,z] = n.children, op = n.text;
    const binding = info.bindings.get(n), t = type(n);
    const out = (...instructions: string[]) => emit(n,...instructions);
    switch (n.kind) {
      case 'Asm': {
        const inputs = n.children.slice(0,-1);
        const asm = embedded(n.children.at(-1)!,label,false);
        const saved = ['d','e'].filter(r=>asm.written.has(r) || inputs.some(arg=>arg.text === r));
        for (const reg of saved) push(n,reg);
        // Stage values left to right before assigning any registers. Later
        // expressions can call functions or contain nested asm.
        for (const arg of inputs) { visit(arg.children[0]); push(arg); }
        for (const arg of inputs.reverse()) pop(arg,arg.text);
        for (const row of asm.rows) emit(row.at,row.text);
        if (op && op !== 'a') out('mov a, '+op);
        for (const reg of saved.reverse()) pop(n,reg);
        break;
      }
      case 'Block':
        n.children.forEach(visit);
        for (const v of variables) if (v.scope === n && !v.until) v.until = pc;
        break;
      case 'Discard': visit(x); break;
      case 'Cast': visit(x); normalize(n,t); break;
      case 'Bool': out('mov a, '+Number(op === 'true')); break;
      case 'Char': out('mov a, '+n.value!.charCodeAt(0)); break;
      case 'String':
        out('mov a, '+info.literals.get(n));
        if (t.slice) out('mov b, '+n.value!.length);
        break;
      case 'Sizeof': out('mov a, '+n.declared!.bytes); break;
      case 'Number': {
        const value = Number(op);
        if (value <= 0xfffff) out('mov a, '+value);
        else out('mov a, '+(value >>> 16),'shl a, 16','or a, '+(value & 65535));
        break;
      }
      case 'Name':
        if (binding || info.globals.has(op)) { address(n); read(n); }
        else out('mov a, '+named(n));
        break;
      case 'Index': address(n); read(n); break;
      case 'Range': address(n); break;
      case 'Field':
        if (info.fields.has(n)) { address(n); read(n); break; }
        visit(x); // Both arrays and slices already have their first address in A.
        if (op === 'size') out('mov a, '+(type(x).array ? type(x).length : 'b'));
        break;
      case 'Construct': case 'Tuple': {
        const offset = info.temps.get(n)!;
        const shape = info.shapes.get(n) ?? t.shapes[0];
        // Clear padding and inactive payload words, then initialize in
        // expression order, even if it differs from declaration order.
        if (t.size) {
          local(n,offset,'c');
          const again = label();
          out('mov a, 0','mov b, '+t.size,again+':','mov [c], a','add c, 4','sub b, 1','cmp b, 0','jne '+again);
        }
        if (shape.tag !== undefined) {
          local(n,offset,'c');
          out('mov a, '+shape.tag,'mov [c], a');
        }
        n.children.forEach((init,i)=>{
          const f = n.kind === 'Tuple' ? shape.fields[i] : info.fields.get(init)!;
          visit(n.kind === 'Tuple' ? init : init.children[0]);
          local(init,offset+f.offset,'c');
          store(init,f.type);
        });
        local(n,offset);
        break;
      }
      case 'Switch': {
        const offset = info.temps.get(n)!;
        visit(x);
        local(n,offset,'c');
        store(n,type(x));
        local(n,offset);
        out('mov a, [a]');
        const end = label();
        for (const arm of n.children.slice(1)) {
          const next = label(), shape = info.shapes.get(arm);
          if (shape) emit(arm,'cmp a, '+shape.tag,'jne '+next);
          const bound = info.bindings.get(arm.children[0])!;
          bound.from = pc;
          visit(arm.children[1]);
          bound.until = pc;
          emit(arm,'jmp '+end,next+':');
        }
        if (n.children.at(-1)!.text !== '_') panic(n,'Invalid enum tag');
        out(end+':');
        break;
      }
      case 'Repeat': case 'Array': {
        const offset = info.temps.get(n)!;
        if (n.kind === 'Repeat') {
          visit(x);
          local(n,offset,'c');
          const loop = label();
          out('push e','mov e, '+op,loop+':');
          if (type(x).aggregate) out('push a');
          store(n,type(x));
          if (type(x).aggregate) out('pop a'); else out('add c, '+type(x).bytes);
          out('sub e, 1','cmp e, 0','jne '+loop,'pop e');
        } else n.children.forEach((item,i)=>{
          visit(item);
          local(n,offset+i*t.stride,'c');
          store(n,type(item));
        });
        local(n,offset);
        break;
      }
      case 'Let':
        visit(x);
        if (info.temps.get(x) !== binding!.offset) {
          local(n,binding!.offset,'c');
          store(n,binding!.type);
        }
        if (binding!.previous) binding!.previous.until = pc;
        binding!.from = pc;
        break;
      case 'Assign':
        address(x);
        push(n);
        visit(y);
        pop(n,'c');
        store(n,type(x));
        break;
      case 'Return':
        if (x) visit(x);
        out('jmp '+exit);
        break;
      case 'Call':
        if (info.panics.has(n)) panic(n,info.panics.get(n)!);
        else call(n);
        break;
      case 'If': {
        const otherwise = label(), end = label();
        visit(x);
        emit(x,'cmp a, 0','je '+otherwise);
        visit(y);
        if (z) out('jmp '+end);
        out(otherwise+':');
        if (z) { visit(z); out(end+':'); }
        break;
      }
      case 'Loop': case 'While': {
        const start = label(), end = label();
        loops.push({start,end,depth});
        out(start+':');
        if (y) { visit(x); emit(x,'cmp a, 0','je '+end); }
        visit(y ?? x);
        out('jmp '+start,end+':');
        loops.pop();
        break;
      }
      case 'Break': case 'Continue': {
        const loop = loops.at(-1)!;
        if (depth > loop.depth) out('add sp, '+(depth-loop.depth)*4);
        out('jmp '+(n.kind === 'Break' ? loop.end : loop.start));
        break;
      }
      case 'Unary':
        if (op === '&') address(x);
        else {
          visit(x);
          if (op === '*') read(n);
          if (op === '-') out('mov b, a','mov a, 0','sub a, b');
          if (op === '!') bool(n,'je');
        }
        break;
      case 'Binary':
        visit(x);
        if (op === '&&' || op === '||') {
          const end = label();
          out('cmp a, 0',(op === '&&' ? 'je ' : 'jne ')+end);
          visit(y);
          out(end+':');
        } else {
          const signed = type(x) === INT;
          push(n);
          visit(y);
          out('mov b, a');
          pop(n,'a');
          if (compare.has(op)) {
            if (signed && op !== '==' && op !== '!=') out('mov c, 1','shl c, 31','xor a, c','xor b, c');
            bool(n,compare.get(op)!,'b');
          } else if (signed && (op === '/' || op === '%')) {
            useDiv = true;
            if (op === '%') out('push a','push b');
            out('call __div');
            if (op === '%') out('pop b','mul a, b','pop c','sub c, a','mov a, c');
          } else if (signed && op === '>>') {
            out('mov c, a','shr c, 31','push b','mov b, 0','sub b, c','mov c, b','pop b','xor a, c','shr a, b','xor a, c');
          } else if (op === '%') out('mov c, a','div c, b','mul c, b','sub a, c');
          else {
            if (t.pointer && t.stride > 1) out('mul b, '+t.stride);
            out(arithmetic.get(op)+' a, b');
          }
          if (t === BYTE) normalize(n,t);
        }
        break;
    }
    if (info.decay.has(n)) out('mov b, '+info.decay.get(n));
  }
}
