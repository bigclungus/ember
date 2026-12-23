import { MEMORY_BYTES, STACK_BOTTOM, type Cpu } from './cpu.js';

export type LineAddresses = ({ start: number; end: number } | undefined)[];
export type Device = { name: string; address: number } & (
  | { kind: 'lamp'; width?: never; handler?: never }
  | { kind: 'switch' | 'textin'; width?: never; handler?: number }
  | { kind: 'textout'; width: number; handler?: never }
);
export interface Program {
  words: number[];
  devices: Device[];
  stackEnabled: boolean;
  symbols: ReadonlyMap<string, number>;
}

type Statement = { index: number; cursor: number } & (
  | { type: 'data'; width: number; values: (string | number)[] }
  | { type: 'instruction'; op: string; args: string[] }
);
interface Declaration {
  kind: Device['kind'];
  name: string;
  reference: string;
  extra?: string;
  index: number;
}

export const ops: Readonly<Record<string, number>> = {
  NOP: 1, MOV: 3, ADD: 4, SUB: 5, CMP: 8, JMP: 9, JE: 10, JNE: 11,
  AND: 12, OR: 13, XOR: 14, JO: 15, PUSH: 18, POP: 19, CALL: 20, RET: 21,
  MUL: 22, DIV: 23, SHL: 24, SHR: 25, ROL: 26, ROR: 27, ENABLEINT: 28,
  DISABLEINT: 29, IRET: 30, HALT: 31, JLT: 32, JGT: 33, JLE: 34, JGE: 35,
};
const names = new Map(Object.entries(ops).map(([name, code]) => [code, name]));
export const registers: readonly string[] = ['A', 'B', 'C', 'S', 'PC', 'SP', 'D', 'E', 'F'];
const noArgs = new Set(['NOP', 'HALT', 'RET', 'ENABLEINT', 'DISABLEINT', 'IRET']);
export const branches = new Set(['JMP', 'JE', 'JNE', 'JO', 'JLT', 'JGT', 'JLE', 'JGE', 'CALL']);
const identifier = /^[a-z_][a-z0-9_]*$/i;

export function disassemble(word: number, valid: Cpu['valid_instruction']): string {
  if (!valid(word)) return 'Invalid instruction';
  const raw = word & 255;
  const code = raw === 38 || raw === 39 ? raw - 32 : raw === 40 || raw === 41 ? raw - 4 : raw;
  const width = raw === code ? '' : 'byte ';
  const dst = registers[(word >>> 8) & 15];
  const src = registers[(word >>> 12) & 15];
  if (code === 36) return `MOV ${dst}, ${width}[${word >>> 12}]`;
  if (code === 37) return `MOV ${width}[${word >>> 12}], ${dst}`;
  if (code === 6 || code === 7) {
    const offset = word >> 16;
    const suffix = offset ? ` ${offset < 0 ? '-' : '+'} ${Math.abs(offset)}` : '';
    return code === 6 ? `MOV ${dst}, ${width}[${src}${suffix}]` : `MOV ${width}[${dst}${suffix}], ${src}`;
  }
  const op = code === 2 ? 'MOV' : names.get(code & 127);
  if (!op) return 'Invalid instruction';
  if (noArgs.has(op)) return op;
  if (branches.has(op)) return `${op} ${word >>> 8}`;
  if (op === 'PUSH' || op === 'POP') return `${op} ${dst}`;
  return `${op} ${dst}, ${code === 2 || code >= 128 ? word >>> 12 : src}`;
}

function reg(text: string): number {
  const index = registers.indexOf(text.toUpperCase());
  if (index < 0) throw new Error('expected a register (A through F, S, PC or SP)');
  return index;
}

// Definitions are textual and scoped from their declaration. Resolve nested
// names on use, allowing a definition to reference one declared later.
class Preprocessor {
  private definitions = new Map<string, { body: string; index: number; expanded?: string }>();

  define(line: string, index: number) {
    const match = /^@pp:define\s+([a-z_][a-z0-9_]*)\s*,\s*(.+)$/i.exec(line);
    if (!match) throw new Error('expected @pp:define name, replacement');
    const name = match[1].toUpperCase();
    if (this.definitions.has(name)) throw new Error(`duplicate definition ${name}`);
    this.definitions.set(name, { body: match[2], index });
  }

  private lookup(name: string, visiting: Set<string>): string {
    const definition = this.definitions.get(name);
    if (!definition) throw new Error(`undefined symbol %${name}`);
    if (definition.expanded !== undefined) return definition.expanded;
    if (visiting.has(name)) throw new Error(`cyclic definition involving %${name}`);
    if (visiting.size >= 128) throw new Error('definitions nested too deeply');
    visiting.add(name);
    definition.expanded = this.expand(definition.body, visiting);
    visiting.delete(name);
    return definition.expanded;
  }

  expand(line: string, visiting = new Set<string>()): string {
    let size = 0;
    return line.replace(/"[^"]*"|'[^']*'|%[a-z_][a-z0-9_]*/gi, token => {
      if (!token.startsWith('%')) return token;
      const replacement = this.lookup(token.slice(1).toUpperCase(), visiting);
      size += replacement.length;
      if (size > 1048576) throw new Error('expanded line too large');
      return replacement;
    });
  }

  validate() {
    for (const [name, { index }] of this.definitions) atLine(index, () => this.lookup(name, new Set()));
  }
}

function atLine<T>(index: number, action: () => T): T {
  try { return action(); } catch (e) {
    throw new Error(`Line ${index + 1}: ${e instanceof Error ? e.message : String(e)}.`);
  }
}

function bounded(n: number, min: number, max: number): number {
  if (!Number.isSafeInteger(n) || n < min || n > max) throw new Error(`value must be between ${min} and ${max}`);
  return n;
}

// Commas and semicolons inside either quote are literal. Quotes are not escapable.
export function tokenize(raw: string) {
  let quote = '', end = raw.length;
  for (let i = 0; i < raw.length; i++) {
    const c = raw[i];
    if (quote) { if (c === quote) quote = ''; }
    else if (c === '"' || c === "'") quote = c;
    else if (c === ';') { end = i; break; }
  }
  if (quote) throw new Error('unterminated literal');
  return raw.slice(0, end).trim();
}
export function argumentsOf(text: string) {
  if (!text) return [];
  const args = [];
  let quote = '', start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) { if (c === quote) quote = ''; }
    else if (c === '"' || c === "'") quote = c;
    else if (c === ',') { args.push(text.slice(start, i).trim()); start = i + 1; }
  }
  args.push(text.slice(start).trim());
  if (args.some(arg => !arg)) throw new Error('empty argument');
  return args;
}
function literal(text: string, stringAllowed: boolean) {
  if (text.startsWith('"') || text.startsWith("'")) {
    const q = text[0];
    if (text.length < 2 || !text.endsWith(q) || text.slice(1, -1).includes(q)) throw new Error('invalid literal');
    const body = text.slice(1, -1);
    if (!body.length) throw new Error('empty literal');
    if (!/^[\x00-\x7f]+$/.test(body)) throw new Error('literals must be ASCII');
    // Only \0 and \n are escapes; preserve all other backslashes literally.
    const decoded = body.replace(/\\[0n]/g, escape => escape === '\\0' ? '\0' : '\n');
    if (q === "'" && decoded.length !== 1) throw new Error('character literal must contain exactly one ASCII character');
    if (q === '"' && !stringAllowed) throw new Error('string allowed only in @asm:data or @asm:byte');
    return Array.from(decoded, c => c.charCodeAt(0));
  }
  return null;
}

export function assemble(source: string, encode: Cpu['encode'], addresses: LineAddresses = []): Program {
  const labels = new Map<string, number | Declaration>();
  const statements: Statement[] = [];
  const declarations: Declaration[] = [];
  const occupied = new Map<number, number>();
  let cursor = 0, started = false, stackEnabled = false;
  const pp = new Preprocessor();
  function place(index: number, count: number, width = 4) {
    if (width === 4 && cursor % 4) throw new Error('word or instruction is not four-byte aligned');
    const after = cursor + count * width;
    if (after > (stackEnabled ? STACK_BOTTOM : MEMORY_BYTES)) throw new Error('program exceeds available memory or overlaps the stack');
    addresses[index] = {start:cursor,end:after-width};
    for (let a=cursor;a<after;a++) occupied.set(a,index);
    cursor = after;
  }
  // Layout directives call this during pass 1. All other expressions can
  // reference forward labels because they are evaluated after layout.
  function resolve(text: string, max: number, min = 0, visiting = new Set<string>(), allowChar = true): number {
    const terms = /\s*([+-]?)\s*('[^']*'|0x[0-9a-f]+|0b[01]+|[0-9]+|[a-z_][a-z0-9_]*)/iy;
    let result = 0;
    if (!text) throw new Error('empty expression');
    while (terms.lastIndex < text.length) {
      const first = terms.lastIndex === 0;
      const match = terms.exec(text);
      if (!match || (!first && !match[1])) throw new Error(`invalid expression ${text}`);
      const [, sign, token] = match;
      let value: number;
      if (identifier.test(token)) {
        const key = token.toUpperCase();
        const entry = labels.get(key);
        if (entry === undefined) throw new Error(`unknown label ${token}`);
        if (typeof entry === 'number') value = entry;
        else {
          if (visiting.has(key)) throw new Error(`cyclic device address involving ${token}`);
          visiting.add(key);
          value = resolve(entry.reference, MEMORY_BYTES - 1, 0, visiting, false);
          visiting.delete(key);
          labels.set(key, value);
        }
      } else if (token.startsWith("'")) {
        if (!allowChar) throw new Error('expected a numeric address or label');
        value = literal(token, false)![0];
      } else value = bounded(Number(token), 0, 0xffffffff);
      result += sign === '-' ? -value : value;
      if (!Number.isSafeInteger(result)) throw new Error('expression too large');
    }
    return bounded(result, min, max);
  }

  function memoryOperand(text: string) {
    if (!text.startsWith('[') || !text.endsWith(']')) throw new Error('expected a bracketed address');
    const address = text.slice(1, -1).trim();
    const m = /^([a-z]+)\s*([+-].*)?$/i.exec(address);
    if (m && registers.includes(m[1].toUpperCase())) {
      return { base: reg(m[1]), offset: m[2] ? resolve(m[2], 32767, -32768) : 0 };
    }
    return { address: resolve(address, MEMORY_BYTES - 1) };
  }
  const define = (name: string, value: number | Declaration) => {
    if (!identifier.test(name)) throw new Error('invalid label name');
    const key = name.toUpperCase();
    if (registers.includes(key)) throw new Error(`reserved register name ${name}`);
    if (labels.has(key)) throw new Error(`duplicate label ${name}`);
    labels.set(key, value);
  };
  // Pass 1: strip comments, expand data strings, lay out code and collect labels.
  for (const [index, raw] of source.split(/\r?\n/).entries()) atLine(index, () => {
    const original = tokenize(raw);
    if (/^@pp:define\b/i.test(original)) return pp.define(original, index);
    let line = pp.expand(original);
    const label = /^([a-z_][a-z0-9_]*):/i.exec(line);
    if (label) {
      started = true;
      if (cursor >= (stackEnabled ? STACK_BOTTOM : MEMORY_BYTES)) throw new Error('label is outside available memory');
      define(label[1], cursor);
      line = line.slice(label[0].length).trim();
    }
    if (!line) return;
    if (line.startsWith('#')) {
      if (/^#\s/.test(line)) throw new Error('expected an address immediately after #');
      started = true;
      const target = resolve(line.slice(1), MEMORY_BYTES - 1, 0, new Set(), false);
      if (target < cursor) throw new Error('address directive cannot move backwards or overlap previous words');
      cursor = target;
      return;
    }
    const directive = /^@([a-z]+):([a-z]+)(?:\s+(.*))?$/i.exec(line);
    if (directive) {
      const type = `${directive[1]}:${directive[2]}`.toLowerCase();
      const args = argumentsOf(directive[3] || '');
      const kind = type.slice(3);
      if (type.startsWith('io:') && (kind === 'lamp' || kind === 'switch' || kind === 'textout' || kind === 'textin')) {
        if (started) throw new Error('I/O declarations must appear before code, labels and assembler directives');
        if (kind === 'textout' ? args.length !== 3 : kind === 'lamp' ? args.length !== 2 : ![2, 3].includes(args.length)) throw new Error('invalid I/O declaration arguments');
        if (!identifier.test(args[0])) throw new Error('invalid device name');
        const device = { kind, name: args[0], reference: args[1], extra: args[2], index } satisfies Declaration;
        define(device.name, device);
        declarations.push(device);
        return;
      }
      if (type === 'asm:stack') throw new Error('use @conf:stack instead of @asm:stack');
      if (type === 'conf:stack') {
        if (started || stackEnabled) throw new Error('@conf:stack must appear once after I/O declarations and before code, labels or other directives');
        if (args.length) throw new Error('@conf:stack takes no operands');
        stackEnabled = true;
        started = true;
        return;
      }
      started = true;
      if (type === 'asm:address') {
        if (args.length !== 1) throw new Error('@asm:address expects one numeric address');
        const target = resolve(args[0], MEMORY_BYTES - 1, 0, new Set(), false);
        if (target < cursor) throw new Error('address directive cannot move backwards or overlap previous words');
        cursor = target;
        return;
      }
      if (type === 'asm:push' || type === 'asm:pop') {
        if (!args.length) throw new Error(`@${type} expects at least one register`);
        const start = cursor;
        place(index,args.length);
        args.forEach((arg,i) => statements.push({index,cursor:start+4*i,type:'instruction',op:type.slice(4).toUpperCase(),args:[arg]}));
        return;
      }
      if (type !== 'asm:data' && type !== 'asm:byte') throw new Error(`unknown directive @${type}`);
      if (!args.length) throw new Error('@'+type+' expects at least one value');
      const values = args.flatMap<number | string>(arg => arg.startsWith('"') ? literal(arg, true)! : [arg]);
      const width = type === 'asm:byte' ? 1 : 4;
      statements.push({ index, cursor, type:'data', width, values });
      place(index,values.length,width);
      return;
    }
    started = true;
    const match = /^([a-z]+)(?:\s+(.*))?$/i.exec(line);
    if (!match) throw new Error('invalid syntax');
    statements.push({ index, cursor, type: 'instruction', op: match[1].toUpperCase(), args: argumentsOf(match[2] || '') });
    place(index,1);
  });

  pp.validate();

  // Pass 2: resolve device ranges, aliases and interrupt handlers.
  const mapped = new Set<number>();
  const devices = declarations.map(({ index, name, kind, extra }) => atLine(index, (): Device => {
    const address = resolve(name, MEMORY_BYTES - 1);
    const width = kind === 'textout' && extra ? resolve(extra, MEMORY_BYTES) : 1;
    if (!width || address + width > MEMORY_BYTES) throw new Error('device range outside memory');
    for (let cell = address; cell < address + width; cell++) {
      if (stackEnabled && cell >= STACK_BOTTOM) throw new Error(`device address ${cell} overlaps the stack`);
      if (mapped.has(cell)) throw new Error(`duplicate device address ${cell}`);
      const line = occupied.get(cell);
      if (line !== undefined) throw new Error(`device address ${cell} overlaps code or data on line ${line + 1}`);
      mapped.add(cell);
    }
    if (kind === 'textout') return { kind, name, address, width };
    if (kind === 'lamp') return { kind, name, address };
    if (!extra) return { kind, name, address };
    if (!stackEnabled) throw new Error('interrupt handlers require @conf:stack');
    return { kind, name, address, handler: resolve(extra, MEMORY_BYTES - 1) };
  }));
  devices.forEach(({ handler }, i) => atLine(declarations[i].index, () => {
    if (handler !== undefined && (handler % 4 || handler >= cursor || [0,1,2,3].some(i=>mapped.has(handler+i)))) throw new Error('interrupt handler must be four-byte aligned and in loaded memory outside I/O');
  }));
  // Pass 3: encode the resolved, desugared statements.
  const words: number[] = [];
  for (const stmt of statements) atLine(stmt.index, () => {
    while (words.length < Math.floor(stmt.cursor/4)) words.push(0);
    if (stmt.type === 'data') {
      let addr = stmt.cursor;
      for (const item of stmt.values) {
        const n = typeof item === 'number' ? item : resolve(item,stmt.width === 1 ? 255 : 0xffffffff);
        if (stmt.width === 4) words.push(n);
        else {
          const i = addr >>> 2;
          words[i] = ((words[i] ?? 0) | (n << ((addr & 3)*8))) >>> 0;
          addr++;
        }
      }
      return;
    }
    const { op, args } = stmt;
    let code = ops[op], dst = 0, operand = 0, offset = 0;
    if (noArgs.has(op)) {
      if (args.length !== 0) throw new Error(`${op} takes no operands`);
    } else if (op === 'PUSH' || op === 'POP') {
      if (args.length !== 1) throw new Error(`${op} expects one register. Use @asm:${op.toLowerCase()} for multiple registers`);
      dst = reg(args[0]);
    } else if (branches.has(op)) {
      if (args.length !== 1) throw new Error(`${op} expects one address`);
      operand = resolve(args[0], MEMORY_BYTES - 1);
      if (operand % 4) throw new Error("branch target must be four-byte aligned");
    } else if (Object.hasOwn(ops, op)) {
      if (args.length !== 2) throw new Error(`${op} expects two comma-separated operands`);
      const byte = args.some(arg => /^byte\s*\[/i.test(arg));
      const [left,right] = byte ? args.map(arg=>arg.replace(/^byte\s*(?=\[)/i,'')) : args;
      if (op === 'MOV' && (left.startsWith('[') || right.startsWith('['))) {
        const store = left.startsWith('[');
        const memory = memoryOperand(store ? left : right);
        const dataReg = reg(store ? right : left);
        if (memory.address !== undefined) {
          code = (store ? 37 : 36) + (byte ? 4 : 0);
          dst = dataReg;
          operand = memory.address;
        } else {
          code = (store ? 7 : 6) + (byte ? 32 : 0);
          dst = store ? memory.base : dataReg;
          operand = store ? dataReg : memory.base;
          offset = memory.offset;
        }
      } else {
        dst = reg(left);
        operand = registers.indexOf(right.toUpperCase());
        if (operand < 0) {
          code = op === 'MOV' ? 2 : code | 0x80;
          operand = resolve(right, 0xfffff);
        }
      }
    } else {
      const replacement: Record<string, string> = { MOVI: 'MOV reg, value', LOAD: 'MOV reg, [base]', STORE: 'MOV [base], reg' };
      throw new Error(`unknown instruction ${op}` + (replacement[op] ? `. Use ${replacement[op]}` : ''));
    }
    const word = encode(code, dst, operand, offset) >>> 0;
    if (!word) throw new Error(`invalid operands for ${op}`);
    words.push(word);
  });
  const symbols = new Map<string, number>();
  for (const [name, value] of labels) {
    // Device references have been resolved and cached by pass 2.
    if (typeof value === 'number') symbols.set(name, value);
  }
  return { words, devices, stackEnabled, symbols };
}
