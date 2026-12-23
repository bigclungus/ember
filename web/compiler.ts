import { lex, parse, Diagnostic, type Tree, type Token, type Span } from './language.js';
import { analyze, type Analysis, type Binding } from './analysis.js';
import { assemble, type Program, type LineAddresses } from './assembler.js';
import type { Cpu } from './cpu.js';

export interface Build {
  source: string;
  tokens: Token[];
  ast?: Tree;
  analysis?: Analysis;
  assembly?: string;
  lines: Span[];
  addresses: LineAddresses;
  locations: Span[];
  program?: Program;
  error?: Diagnostic;
}
export function compile(source: string, encode: Cpu['encode']): Build {
  const build: Build = {source, tokens:[], lines:[], addresses:[], locations:[]};
  try {
    lex(source, build.tokens);
    build.ast = parse(build.tokens);
    build.analysis = analyze(build.ast);
    build.assembly = generate(build.analysis, build.lines);
    build.program = assemble(build.assembly, encode, build.addresses);
    build.addresses.forEach((range, i) => {
      if (range) for (let pc = range.start; pc <= range.end; pc++) build.locations[pc] = build.lines[i];
    });
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    const line = Number(/^Line (\d+)/.exec(message)?.[1]) - 1;
    build.error = e instanceof Diagnostic ? e : new Diagnostic(build.lines[line] ?? build.ast ??
      {start:0, end:0, line:1, col:1}, message);
  }
  return build;
}

const arithmetic = new Map(Object.entries({'+':'add','-':'sub','*':'mul','/':'div','&':'and','|':'or','^':'xor','<<':'shl','>>':'shr'}));
const compare = new Map(Object.entries({'==':'je','!=':'jne','<':'jlt','>':'jgt','<=':'jle','>=':'jge'}));
export function location(v: Binding) { return '[f ' + (v.offset < 0 ? '- ' : '+ ') + Math.abs(v.offset) + ']'; }

// Every instruction is a single word. No directives below emit data or expand macros.
// A holds the expression result. B and C are scratch. F anchors the current frame.
function generate(info: Analysis, lines: Span[]) {
  const output: string[] = [];
  let pc = 0, serial = 0, depth = 0, exit = '';
  const loops: {start:string; end:string; depth:number}[] = [];
  const label = () => '__L' + serial++;
  function emit(node: Tree, ...rows: string[]) {
    for (const row of rows) {
      const instruction = !row.startsWith('@') && !row.endsWith(':');
      if (instruction) pc++;
      output.push(instruction ? '  ' + row : row);
      lines.push(node);
    }
  }
  const wrappers = new Map<string,string>();
  const portNames = new Map<string,string>();
  for (const [name, device] of info.ports) {
    const {node,address,width,handler} = device;
    if (handler && !wrappers.has(handler.label)) wrappers.set(handler.label, label());
    const extra = handler ? ', ' + wrappers.get(handler.label) : node.annotation === 'textout' ? ', ' + width : '';
    const symbol = /^(?:[a-fs]|pc|sp)$/i.test(name) || /^(?:fn_|__)/i.test(name) ? '__io_' + name : name;
    portNames.set(name, symbol);
    emit(node, '@io:' + node.annotation + ' ' + symbol + ', ' + address + extra);
  }
  const main = info.main;
  emit(main.node, '@conf:stack');
  if (wrappers.size) emit(main.node, 'enableint');
  emit(main.node, 'call ' + main.label, 'halt');
  for (const [target, wrapper] of wrappers) {
    const node = info.functions.get(target.slice(3))!.node;
    emit(node, wrapper + ':', 'push a','push b','push c','call ' + target,'pop c','pop b','pop a','iret');
  }
  let variables: Binding[];
  for (const fn of info.functions.values()) {
    const node = fn.node;
    variables = fn.variables;
    exit = label();
    fn.entry = pc;
    emit(node, fn.label + ':', 'push f', 'mov f, sp');
    fn.frame = pc;
    for (const v of variables) {
      if (v.offset < 0) emit(node, 'push ' + (v.node.kind === 'Parameter' ? 'abc'[-v.offset - 1] : 'a'));
      if (v.node.kind === 'Parameter') v.from = pc;
    }
    visit(node.children.at(-1)!);
    emit(node, exit + ':', 'mov sp, f', 'pop f');
    fn.exit = pc;
    emit(node, 'ret');
    fn.end = pc;
  }
  return output.join('\n');

  function push(node: Tree) { emit(node,'push a'); depth++; }
  function pop(node: Tree, reg: string) { emit(node,'pop ' + reg); depth--; }
  function visit(n: Tree) {
    const [x,y,z] = n.children, op = n.text;
    const binding = info.bindings.get(n);
    const out = (...instructions: string[]) => emit(n, ...instructions);
    switch (n.kind) {
      case 'Block':
        n.children.forEach(visit);
        for (const v of variables) if (v.scope === n) v.until = pc;
        break;
      case 'Discard': case 'Cast': visit(x); break;
      case 'Number': {
        const value = Number(op);
        if (value <= 0xfffff) out('mov a, ' + value);
        else out('mov a, ' + (value >>> 16),'shl a, 16','or a, ' + (value & 65535));
        break;
      }
      case 'Name': out('mov a, ' + (binding ? location(binding) : portNames.get(op))); break;
      case 'Let':
        visit(x);
        out('mov ' + location(binding!) + ', a');
        binding!.from = pc;
        break;
      case 'Assign':
        if (x.kind === 'Name') {
          visit(y);
          out('mov ' + location(info.bindings.get(x)!) + ', a');
        } else {
          visit(x.children[0]);
          push(n);
          visit(y);
          pop(n,'b');
          out('mov [b], a');
        }
        break;
      case 'Return':
        if (x) visit(x);
        out('jmp ' + exit);
        break;
      case 'Call': {
        const count = n.children.length;
        if (count <= 3) {
          n.children.forEach((item,i) => {
            visit(item);
            if (i < count - 1) push(n);
          });
          if (count > 1) out('mov ' + 'abc'[count-1] + ', a');
          for (let i = count - 2; i >= 0; i--) pop(n,'abc'[i]);
        } else {
          // Reserve in reverse stack order, evaluate arguments left to right.
          for (let i = 0; i < count; i++) push(n);
          n.children.forEach((item,i) => { visit(item); out('mov [sp + ' + i + '], a'); });
          for (const reg of 'abc') pop(n,reg);
        }
        out('call ' + info.functions.get(op)!.label);
        if (count > 3) { out('add sp, ' + (count-3)); depth -= count-3; }
        break;
      }
      case 'If': {
        const otherwise = label(), end = label();
        visit(x);
        emit(x,'cmp a, 0','je ' + otherwise);
        visit(y);
        if (z) out('jmp ' + end);
        out(otherwise + ':');
        if (z) { visit(z); out(end + ':'); }
        break;
      }
      case 'Loop': case 'While': {
        const start = label(), end = label();
        loops.push({start,end,depth});
        out(start + ':');
        if (y) { visit(x); emit(x, 'cmp a, 0', 'je ' + end); }
        visit(y ?? x);
        out('jmp ' + start, end + ':');
        loops.pop();
        break;
      }
      case 'Break': case 'Continue': {
        const loop = loops.at(-1)!;
        if (depth > loop.depth) out('add sp, ' + (depth-loop.depth));
        out('jmp ' + (n.kind === 'Break' ? loop.end : loop.start));
        break;
      }
      case 'Unary':
        if (op === '&') {
          const offset = info.bindings.get(x)!.offset;
          out('mov a, f', (offset < 0 ? 'sub' : 'add') + ' a, ' + Math.abs(offset));
        } else {
          visit(x);
          if (op === '*') out('mov a, [a]');
          if (op === '-') out('mov b, a', 'mov a, 0', 'sub a, b');
          if (op === '!') boolean('je');
        }
        break;
      case 'Binary':
        visit(x);
        if (op === '&&' || op === '||') {
          const end = label();
          boolean('jne');
          out('cmp a, 0', (op === '&&' ? 'je ' : 'jne ') + end);
          visit(y);
          boolean('jne');
          out(end + ':');
        } else {
          push(n);
          visit(y);
          out('mov b, a');
          pop(n,'a');
          if (compare.has(op)) boolean(compare.get(op)!, 'b');
          else if (op === '%') out('mov c, a','div c, b','mul c, b','sub a, c');
          else out(arithmetic.get(op) + ' a, b');
        }
        break;
    }
    function boolean(branch: string, operand = '0') {
      const done = label();
      out('cmp a, ' + operand,'mov a, 1',branch + ' ' + done,'mov a, 0',done + ':');
    }
  }
}
