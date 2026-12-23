import { STACK_BOTTOM } from './cpu.js';
import { Ty, tuple, type Shape, primitives, signature, pointer, array, slice, UNIT, NEVER } from './types.js';
// Offsets are half-open UTF-16 ranges, directly usable by the editor.
export interface Span { file?: string; start: number; end: number; line: number; col: number }
export interface Token extends Span { kind: string; text: string }
export type Kind = 'Struct' | 'Enum' | 'Variant' | 'Member' | 'Construct' | 'Init' | 'Tuple' | 'Switch' | 'Arm' | 'Bind' | 'Program' | 'IO' | 'Function' | 'Parameter' | 'Block' | 'Let' | 'Return' |
  'Break' | 'Continue' | 'Discard' | 'If' | 'Loop' | 'While' | 'Call' | 'Cast' |
  'Binary' | 'Unary' | 'Name' | 'Number' | 'Assign' | 'Unit' | 'Array' | 'Repeat' | 'Index' | 'Range' | 'Field' | 'String' | 'Char' | 'Bool' | 'Static' | 'Sizeof' | 'Asm' | 'AsmInput' | 'AsmBody' | 'AsmLine';
export interface Tree extends Span {
  kind: Kind;
  text: string;
  children: Tree[];
  annotation?: string;
  declared?: Ty;
  typeParams?: Ty[];
  typeArgs?: Ty[];
  value?: string;
  field?: Span;
  form?: Shape['form'];
}
export class Diagnostic extends Error {
  constructor(public at: Span, public reason: string) {
    super((at.file ? at.file + ' · ' : '') + 'Line ' + at.line + ', column ' + at.col + ' · ' + reason);
  }
}

// Editors can scan past unfinished tokens. Compilation still matches at the cursor.
export const sourceToken = /@!include\b[^\n]*|\s+|\/\/[^\n]*|"(?:\\[^\n]|[^"\\\n])*"?|'(?:\\[^\n]|[^'\\\n])*'?|\.\.|[.\[\]]|[a-zA-Z_]\w*|0[xX][\da-fA-F]+|0[bB][01]+|\d+|::|->|==|!=|>=|<=|&&|\|\||<<|>>|[{}(),;:+*%/=&|^!<>-]/;

// Inside an asm body EmberASM owns the text up to an unquoted closing brace.
// Semicolon comments and quoted characters can contain braces.
export function lex(source: string, tokens: Token[] = [], tolerant = false) {
  const raw = /(?:;[^\n]*|'[^'\n]*'?|"[^"\n]*"?|[^;}'"\n]+)+|\n/y;
  const headers: number[] = [];
  let depth = 0, assembly = false;
  const pattern = new RegExp(sourceToken, 'y');
  let start = 0, line = 1, col = 1;
  while (start < source.length) {
    const inBody = assembly && source[start] !== '}';
    const scanner = inBody ? raw : pattern;
    scanner.lastIndex = start;
    const text = scanner.exec(source)?.[0] ?? (tolerant ? source[start] : '');
    if (!text) throw new Diagnostic({start, end: start + 1, line, col}, 'Unexpected character ' + source[start]);
    const end = start + text.length;
    if (inBody) {
      if (text.trim()) tokens.push({kind:'assembly',text,start,end,line,col});
    } else if (!/^\s|^\/\//.test(text)) {
      if (text === 'asm') headers.push(depth);
      if (text === '{' && headers.at(-1) === depth) {
        headers.pop();
        assembly = true;
      }
      if (text === '}') assembly = false;
      if (text === '(' || text === '[' || text === '{') depth++;
      if (text === ')' || text === ']' || text === '}') depth--;
      const kind = text.startsWith('@!include') ? 'include' : text.startsWith('"') ? 'string' : text.startsWith("'") ? 'character' : /^\d/.test(text) ? 'number' : /^[a-zA-Z_]/.test(text)
        ? keywords.has(text) ? 'keyword' : 'identifier' : 'operator';
      tokens.push({kind, text, start, end, line, col});
    }
    for (const ch of text) {
      if (ch === '\n') { line++; col = 1; } else col += ch.length;
    }
    start = end;
  }
  tokens.push({kind:'end', text:'', start, end:start, line, col});
  return tokens;
}
export const keywords: ReadonlySet<string> = new Set('asm fn struct enum let mut return if else loop while break continue io static as sizeof byte uint bool int char true false _'.split(' '));
const precedence = new Map([
  ['='], ['||'], ['&&'], ['|'], ['^'], ['&'], ['==','!='], ['<','<=','>','>='],
  ['<<','>>'], ['+','-'], ['*','/','%'], ['as'],
].flatMap((ops, n) => ops.map(op => [op, n + 1] as const)));

export function parse(tokens: Token[], migrate?: (token: Token, replacement: string) => void): Tree {
  let i = 0;
  const peek = () => tokens[i];
  const is = (s: string) => peek().text === s;
  const eat = (s: string) => { if (!is(s)) return false; i++; return true; };
  function fail(what: string): never {
    throw new Diagnostic(peek(), 'Expected ' + what + ', found ' + (peek().text || 'end of file'));
  }
  function need(s: string) { if (!eat(s)) fail(s); }
  function name() { return peek().kind === 'identifier' ? tokens[i++].text : fail('an identifier'); }
  function count() {
    if (peek().kind !== 'number') fail('an array length');
    const n = Number(tokens[i++].text);
    if (!n || n > STACK_BOTTOM) throw new Diagnostic(tokens[i-1],'Array length must be 1 through '+STACK_BOTTOM);
    return n;
  }
  const parameters = new Map<string,Ty>();
  // Split a shift or comparison token only while closing a type argument
  // list. Keep the original tokens intact in the compiler inspector.
  tokens = tokens.slice();
  function closeAngle() {
    if (is('>>') || is('>=')) {
      const t = peek();
      tokens.splice(i,1,{...t,text:'>',end:t.start+1},{...t,text:t.text[1],start:t.start+1,col:t.col+1});
    }
    need('>');
  }
  function typeParameters() {
    if (eat('<')) {
      do {
        const param = peek(), key = name();
        if (parameters.has(key)) throw new Diagnostic(param,'Duplicate type parameter ' + key);
        parameters.set(key,new Ty(key,'parameter'));
      } while (eat(','));
      closeAngle();
    }
    return [...parameters.values()];
  }
  function recordType(t: Ty, at: Token) {
    const args: Ty[] = [];
    if (eat('<')) {
      do { args.push(type()); } while (eat(','));
      closeAngle();
      if (args.some(a=>!a.valueType)) throw new Diagnostic(at,'Expected a value type argument');
    }
    const concrete = args.length ? t.apply(args) : t;
    applications.push([concrete,at]);
    return concrete;
  }
  const applications: [Ty,Span][] = [];
  const named = new Map<string,Ty>();
  const layouts: [Ty,Span][] = [];
  for (const [j,token] of tokens.entries()) {
    if (token.text !== 'struct' && token.text !== 'enum') continue;
    const id = tokens[j+1];
    if (id?.kind !== 'identifier') continue;
    if (named.has(id.text)) throw new Diagnostic(id,'Duplicate type '+id.text);
    const t = new Ty(id.text,token.text);
    named.set(id.text,t);
    layouts.push([t,id]);
  }
  function tupleType(items: Ty[], at: Token) {
    if (items.length > 8) throw new Diagnostic(at,'Tuples support at most 8 elements');
    if (items.some(t=>!t.valueType)) throw new Diagnostic(at,'Expected value types in tuple');
    const t = tuple(items);
    layouts.push([t,at]);
    return t;
  }
  function type(): Ty {
    if (eat('!')) return NEVER;
    if (is('(')) {
      const start = peek(), args = list(type);
      if (eat('->')) {
        if (args.some(t=>!t.valueType)) fail('word-sized or aggregate arguments');
        return signature(args,type());
      }
      if (!args.length) return UNIT;
      if (args.length === 1 && tokens[i-2].text !== ',') return args[0];
      return tupleType(args,start);
    }
    const at = peek();
    const view = eat('&'), indirect = !view && eat('*');
    if (view || is('[')) {
      need('[');
      const elem = type();
      if (!elem.valueType) fail('an element type with storage');
      if (view || (indirect && is(']'))) {
        if (indirect) {
          if (!migrate) throw new Diagnostic(at,'Slice types use &[T]. Use *[T; N] for a pointer to a fixed array');
          migrate(at,'&');
        }
        need(']');
        return slice(elem);
      }
      need(';');
      const length = count();
      need(']');
      const t = array(elem,length);
      layouts.push([t,at]);
      return indirect ? pointer(t) : t;
    }
    if (indirect) {
      const t = type();
      if (!t.valueType) fail('a pointer target with storage');
      return pointer(t);
    }
    const t = primitives.get(peek().text) ?? parameters.get(peek().text) ?? named.get(peek().text);
    if (!t) fail('a type');
    i++;
    return t.record ? recordType(t,at) : t;
  }
  function node(at: Span, kind: Kind, text = '', children: Tree[] = [], declared?: Ty | string): Tree {
    return {start:at.start, end:tokens[i-1]?.end ?? at.end, line:at.line, col:at.col, kind, text, children,
      annotation:declared?.toString(), declared:typeof declared === 'string' ? undefined : declared};
  }
  function list<T>(item: () => T) {
    const items: T[] = [];
    need('(');
    while (!is(')')) {
      items.push(item());
      if (!eat(',')) break;
    }
    need(')');
    return items;
  }
  function block(): Tree {
    const start = peek(), items: Tree[] = [];
    need('{');
    while (!is('}')) {
      const at = peek();
      if (eat('let')) {
        eat('mut');
        const id = name(), annotation = eat(':') ? type() : undefined;
        need('=');
        const value = expression();
        need(';');
        items.push(node(at, 'Let', id, [value], annotation));
      } else if (eat('return')) {
        const values = is(';') ? [] : [expression()];
        need(';');
        items.push(node(at, 'Return', '', values));
      } else if (eat('break') || eat('continue')) {
        need(';');
        items.push(node(at, at.text === 'break' ? 'Break' : 'Continue'));
      } else {
        // A leading block expression can end a statement without a semicolon.
        const expr = ['while','loop','if','{'].includes(at.text) ? prefix() : expression();
        if (eat(';')) items.push(node(at, 'Discard', '', [expr]));
        else if (is('}')) items.push(expr);
        else if (['Block','If','Loop','While','Switch','Asm'].includes(expr.kind)) items.push(node(at, 'Discard', '', [expr]));
        else fail('; or }');
      }
    }
    need('}');
    return node(start, 'Block', '', items);
  }
  function prefix(): Tree {
    const start = peek();
    if (['*','&','!','-'].includes(start.text)) {
      i++;
      const operand = prefix();
      if (start.text === '&' && operand.kind === 'Range') migrate?.(start,'');
      return node(start,'Unary',start.text,[operand]);
    }
    let value = atom();
    while (true) {
      if (is('(')) value = node(value,'Call','',[value,...list(() => expression())]);
      else if (eat('.')) {
        const field = peek(), id = field.kind === 'number' ? tokens[i++].text : name();
        if (id === 'len' && !named.size) migrate?.(field,'size');
        value = {...node(value,'Field',id,[value]),field};
      }
      else if (eat('[')) {
        const low = is('..') ? node(peek(),'Number','0') : expression();
        if (eat('..')) {
          const args = is(']') ? [value,low] : [value,low,expression()];
          need(']');
          value = node(value,'Range','',args);
        } else {
          need(']');
          value = node(value,'Index','',[value,low]);
        }
      } else return value;
    }
  }
  function asmBody() {
    const start = peek(), rows: Tree[] = [];
    need('{');
    while (peek().kind === 'assembly') {
      const line = tokens[i++];
      const indent = line.text.length - line.text.trimStart().length;
      rows.push(node({...line,start:line.start+indent,col:line.col+indent},'AsmLine',line.text.trim()));
    }
    need('}');
    return node(start,'AsmBody','',rows);
  }
  function asmRegister() {
    const reg = peek().text.toLowerCase();
    if (!/^[a-e]$/.test(reg)) fail('a register A through E');
    i++;
    return reg;
  }
  function isTypeListStart(first: Token) {
    return primitives.has(first.text) || parameters.has(first.text) || named.has(first.text) ||
      ['*','&','[','(','!','>'].includes(first.text) ||
      (first.kind === 'identifier' && tokens[i+2]?.text === '>');
  }
  function atom(): Tree {
    const at = peek();
    if (eat('asm')) {
      const inputs = is('(') ? list(() => {
        const at = peek(), reg = asmRegister();
        need('=');
        return node(at,'AsmInput',reg,[expression()]);
      }) : [];
      const output = eat('->') ? asmRegister() : '';
      return node(at,'Asm',output,[...inputs,asmBody()]);
    }
    if (is('{')) return block();
    // Contextual so the switch IO device remains an ordinary device name.
    if (is('switch') && tokens[i+1]?.kind === 'identifier') {
      i++;
      const subject = node(peek(),'Name',name()), arms: Tree[] = [];
      need('{');
      while (!is('}')) {
        const start = peek();
        let id = '_', variant = '_';
        if (!eat('_')) {
          id = name();
          need('::');
          variant = name();
          id += '::'+variant;
        }
        const binding = node(start,'Bind',subject.text);
        need('->');
        const body = expression();
        arms.push({...node(start,'Arm',id,[binding,body]),value:variant});
        if (!eat(',') && body.kind !== 'Block') break;
      }
      need('}');
      return node(at,'Switch','',[subject,...arms]);
    }
    if (eat('if')) {
      const args = [expression(), block()];
      if (eat('else')) args.push(is('if') ? prefix() : block());
      return node(at, 'If', '', args);
    }
    if (eat('loop')) return node(at, 'Loop', '', [block()]);
    if (eat('while')) return node(at, 'While', '', [expression(), block()]);
    if (eat('(')) {
      if (eat(')')) return node(at, 'Unit');
      const inner = expression();
      if (eat(',')) {
        const items = [inner];
        while (!is(')')) {
          items.push(expression());
          if (!eat(',')) break;
        }
        need(')');
        if (items.length > 8) throw new Diagnostic(at,'Tuples support at most 8 elements');
        return node(at,'Tuple','',items);
      }
      need(')');
      return inner;
    }
    if (eat('[')) {
      const args = [expression()];
      if (eat(';')) {
        const length = count();
        need(']');
        return node(at,'Repeat',String(length),args);
      }
      while (eat(',') && !is(']')) args.push(expression());
      need(']');
      return node(at,'Array','',args);
    }
    if (at.kind === 'character' || at.kind === 'string') {
      i++;
      const quote = at.text[0], escapes = new Map(Object.entries({'0':'\0',n:'\n',r:'\r',t:'\t',"'":"'","\"":"\"","\\":"\\"}));
      let value = '', k = 1;
      for (;k<at.text.length-1;k++) {
        let ch = at.text[k];
        if (ch === '\\') {
          const escaped = escapes.get(at.text[++k]);
          if (escaped === undefined) throw new Diagnostic(at,'Unknown escape sequence');
          ch = escaped;
        }
        if (ch.charCodeAt(0)>127) throw new Diagnostic(at,'Expected ASCII');
        value += ch;
      }
      if (at.text[k] !== quote) throw new Diagnostic(at,'Unterminated literal');
      if (quote === "'" && value.length !== 1) throw new Diagnostic(at,'Expected one ASCII character');
      return {...node(at,quote === "'" ? 'Char' : 'String',at.text),value};
    }
    if (eat('sizeof')) {
      need('(');
      const t = type();
      need(')');
      return node(at,'Sizeof',t.name,[],t);
    }
    if (at.kind === 'number' || is('true') || is('false')) {
      i++;
      return node(at,at.kind === 'number' ? 'Number' : 'Bool',at.text);
    }
    const id = name();
    const base = named.get(id);
    if (base) {
      const record = recordType(base,at);
      const variant = record.kind === 'enum' ? (need('::'),name()) : undefined;
      const {form,items} = payload();
      return {...node(at,'Construct',variant ? record.name+'::'+variant : record.name,items,record),value:variant,form};
    }
    const next = tokens[i+1];
    if (is('<') && isTypeListStart(next)) {
      // A comparison can begin with e.g. x < *p. Commit only after a
      // complete type list, or when the first token is unambiguously a type.
      const saved = i++, first = peek();
      if (is('>')) fail('a type argument');
      if (first.kind === 'identifier' && !parameters.has(first.text) && !named.has(first.text))
        throw new Diagnostic(first,'Unknown type argument ' + first.text);
      try {
        const args = [type()];
        while (eat(',')) args.push(type());
        closeAngle();
        return {...node(at,'Name',id),typeArgs:args};
      } catch (error) {
        if (!(error instanceof Diagnostic) || primitives.has(first.text) || named.has(first.text)) throw error;
        i = saved;
      }
    }
    return node(at,'Name',id);
  }
  function expression(min = 1): Tree {
    let lhs = prefix();
    while (true) {
      if (lhs.kind === 'Asm' && !lhs.text) return lhs;
      const op = peek().text, level = precedence.get(op) ?? 0;
      if (level < min) return lhs;
      i++;
      if (op === 'as') { const target = type(); lhs = node(lhs,'Cast',target.name,[lhs],target); }
      else lhs = node(lhs, op === '=' ? 'Assign' : 'Binary', op, [lhs, expression(level + 1)]);
    }
  }
  function shapeForm(): Shape['form'] {
    if (eat('(')) return 'tuple';
    if (eat('{')) return 'fields';
    return 'unit';
  }
  function payload() {
    const items: Tree[] = [];
    const form = shapeForm();
    if (form !== 'unit') {
      const close = form === 'tuple' ? ')' : '}';
      while (!is(close)) {
        const at = peek(), key = form === 'tuple' ? String(items.length) : name();
        const explicit = form === 'tuple' || eat(':');
        const expr = explicit ? expression() : node(at,'Name',key);
        items.push(node(at,'Init',key,[expr]));
        if (!eat(',')) break;
      }
      need(close);
    }
    return {form,items};
  }
  function shape(t: Ty, id: string) {
    const form = shapeForm(), members: Tree[] = [];
    if (form !== 'unit') {
      const close = form === 'tuple' ? ')' : '}';
      while (!is(close)) {
        const at = peek(), key = form === 'tuple' ? String(members.length) : name();
        if (form === 'fields') need(':');
        if (members.some(f=>f.text===key)) throw new Diagnostic(at,'Duplicate field '+key);
        const fieldType = type();
        if (!fieldType.valueType) throw new Diagnostic(at,'A field needs a value type');
        members.push(node(at,'Member',key,[],fieldType));
        if (!eat(',')) break;
      }
      need(close);
    }
    t.shapes.push({name:id,form,tag:t.kind==='enum' ? t.shapes.length : undefined,
      fields:members.map(m=>({name:m.text,type:m.declared!,offset:0}))});
    return members;
  }
  const decls: Tree[] = [], start = peek();
  while (is('io')) {
    const at = tokens[i++], id = name();
    need(':');
    const device = name(), args: Tree[] = [];
    if (device !== 'lamp') {
      need('='); need(device); need('(');
      const arg = peek();
      if (device === 'textout') {
        if (arg.kind !== 'number') fail('a display width');
        i++;
        args.push(node(arg, 'Number', arg.text));
      } else {
        if (!eat('_')) name();
        args.push(node(arg, 'Name', arg.text));
      }
      need(')');
    }
    need(';');
    decls.push(node(at, 'IO', id, args, device));
  }
  while (peek().kind !== 'end') {
    const at = peek();
    if (eat('struct') || eat('enum')) {
      const id = name(), t = named.get(id)!;
      t.params = typeParameters();
      if (t.kind === 'struct') {
        if (is('(')) fail('named fields in braces or a unit struct');
        const members = shape(t,id);
        decls.push(node(at,'Struct',id,members,t));
      } else {
        need('{');
        const variants: Tree[] = [];
        while (!is('}')) {
          const start = peek(), key = name();
          if (t.shapes.some(v=>v.name===key)) throw new Diagnostic(start,'Duplicate variant '+key);
          variants.push(node(start,'Variant',key,shape(t,key)));
          if (!eat(',')) break;
        }
        if (!variants.length) fail('at least one enum variant');
        need('}');
        decls.push(node(at,'Enum',id,variants,t));
      }
      if (t.params.length) decls.at(-1)!.typeParams = t.params;
      parameters.clear();
      eat(';');
      continue;
    }
    if (eat('static')) {
      const id = name();
      need(':');
      const declared = type();
      need('=');
      const init = expression();
      need(';');
      decls.push(node(at,'Static',id,[init],declared));
      continue;
    }
    const assembly = eat('asm');
    need('fn');
    const id = name();
    typeParameters();
    const params = list(() => {
      const at = peek(), param = name();
      need(':');
      return node(at, 'Parameter', param, [], type());
    });
    if (is('->')) fail(': before a function return type');
    const result = eat(':') ? type() : UNIT;
    const fn = node(at, 'Function', id, [...params, assembly ? asmBody() : block()], result);
    if (parameters.size) fn.typeParams = [...parameters.values()];
    parameters.clear();
    decls.push(fn);
  }
  for (const [t,at] of applications) {
    const template = t.base ?? t;
    if (template.params.length !== t.typeArgs.length)
      throw new Diagnostic(at,template.name+' expects '+template.params.length+' type arguments, got '+t.typeArgs.length);
    layouts.push([t,at]);
  }
  for (const [t,at] of layouts) {
    try {
      if (!t.symbolic && t.bytes > STACK_BOTTOM)
        throw new Error(t.array ? 'Expected an array that fits in memory' : t.name+' does not fit in memory');
    } catch (error) { throw new Diagnostic(at,(error as Error).message); }
  }
  return node(start, 'Program', '', decls);
}

// First migrate old return separators following declaration parameter lists.
// Leave comments, literals and arrows inside function types untouched.
export function upgradeDeclarations(source: string) {
  const tokens: Token[] = [];
  try { lex(source,tokens); } catch { /* A draft can end mid-expression. */ }
  const edits: Token[] = [];
  for (let i=0;i<tokens.length;i++) {
    if (tokens[i].text !== 'fn' || tokens[i+2]?.text !== '(') continue;
    let depth = 1, j=i+3;
    for (;j<tokens.length && depth;j++) {
      if (tokens[j].text === '(') depth++;
      if (tokens[j].text === ')') depth--;
    }
    if (tokens[j]?.text === '->') edits.push(tokens[j]);
  }
  for (const tok of edits.reverse()) source = source.slice(0,tok.start).trimEnd()+':'+source.slice(tok.end);
  // Only migrate tokens parsed in type and field positions. In particular,
  // keep pointer-to-array types, literals, EmberASM and multiplication intact.
  const changes: [Token,string][] = [];
  try { parse(lex(source),(token,text)=>changes.push([token,text])); }
  catch { return source; } // Never partially migrate an incomplete draft.
  changes.sort(([a],[b])=>b.start-a.start);
  for (const [token,text] of changes) source = source.slice(0,token.start)+text+source.slice(token.end);
  return source;
}
