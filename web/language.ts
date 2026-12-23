// Offsets are half-open UTF-16 ranges, directly usable by the editor.
export interface Span { start: number; end: number; line: number; col: number }
export interface Token extends Span { kind: string; text: string }
export type Kind = 'Program' | 'IO' | 'Function' | 'Parameter' | 'Block' | 'Let' | 'Return' |
  'Break' | 'Continue' | 'Discard' | 'If' | 'Loop' | 'While' | 'Call' | 'Cast' |
  'Binary' | 'Unary' | 'Name' | 'Number' | 'Assign' | 'Unit';
export interface Tree extends Span {
  kind: Kind;
  text: string;
  children: Tree[];
  annotation?: string;
}
export class Diagnostic extends Error {
  constructor(public at: Span, message: string) {
    super('Line ' + at.line + ', column ' + at.col + ' · ' + message);
  }
}

// Editors can scan past unfinished tokens. Compilation still matches at the cursor.
export const sourceToken = /\s+|\/\/[^\n]*|[a-zA-Z_]\w*|0[xX][\da-fA-F]+|0[bB][01]+|\d+|->|==|!=|>=|<=|&&|\|\||<<|>>|[{}(),;:+*%/=&|^!<>-]/;

export function lex(source: string, tokens: Token[] = []) {
  const pattern = new RegExp(sourceToken, 'y');
  let start = 0, line = 1, col = 1;
  while (start < source.length) {
    const text = pattern.exec(source)?.[0];
    if (!text) throw new Diagnostic({start, end: start + 1, line, col}, 'Unexpected character ' + source[start]);
    const end = start + text.length;
    if (!/^\s|^\/\//.test(text)) {
      const kind = /^\d/.test(text) ? 'number' : /^[a-zA-Z_]/.test(text)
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
export const keywords: ReadonlySet<string> = new Set('fn let mut return if else loop while break continue io as uint true false _'.split(' '));
const precedence = new Map([
  ['='], ['||'], ['&&'], ['|'], ['^'], ['&'], ['==','!='], ['<','<=','>','>='],
  ['<<','>>'], ['+','-'], ['*','/','%'], ['as'],
].flatMap((ops, n) => ops.map(op => [op, n + 1] as const)));

export function parse(tokens: Token[]): Tree {
  let i = 0;
  const peek = () => tokens[i];
  const is = (s: string) => peek().text === s;
  const eat = (s: string) => { if (!is(s)) return false; i++; return true; };
  function fail(what: string): never {
    throw new Diagnostic(peek(), 'Expected ' + what + ', found ' + (peek().text || 'end of file'));
  }
  function need(s: string) { if (!eat(s)) fail(s); }
  function name() { return peek().kind === 'identifier' ? tokens[i++].text : fail('an identifier'); }
  function type(): string {
    if (eat('(')) { need(')'); return '()'; }
    let stars = '';
    while (eat('*')) stars += '*';
    need('uint');
    return stars + 'uint';
  }
  function node(at: Span, kind: Kind, text = '', children: Tree[] = [], annotation?: string): Tree {
    return {start:at.start, end:tokens[i-1]?.end ?? at.end, line:at.line, col:at.col, kind, text, children, annotation};
  }
  function list(item: () => Tree) {
    const items: Tree[] = [];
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
        else if (['Block','If','Loop','While'].includes(expr.kind)) items.push(node(at, 'Discard', '', [expr]));
        else fail('; or }');
      }
    }
    need('}');
    return node(start, 'Block', '', items);
  }
  function prefix(): Tree {
    const at = peek();
    if (is('{')) return block();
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
      need(')');
      return inner;
    }
    if (['*','&','!','-'].includes(at.text)) { i++; return node(at, 'Unary', at.text, [prefix()]); }
    if (at.kind === 'number' || is('true') || is('false')) {
      i++;
      return node(at, 'Number', at.text === 'true' ? '1' : at.text === 'false' ? '0' : at.text);
    }
    const id = name();
    return is('(') ? node(at, 'Call', id, list(() => expression())) : node(at, 'Name', id);
  }
  function expression(min = 1): Tree {
    let lhs = prefix();
    while (true) {
      const op = peek().text, level = precedence.get(op) ?? 0;
      if (level < min) return lhs;
      i++;
      if (op === 'as') lhs = node(lhs, 'Cast', type(), [lhs]);
      else lhs = node(lhs, op === '=' ? 'Assign' : 'Binary', op, [lhs, expression(level + 1)]);
    }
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
    need('fn');
    const id = name();
    const params = list(() => {
      const at = peek(), param = name();
      need(':');
      return node(at, 'Parameter', param, [], type());
    });
    const result = eat('->') ? type() : '()';
    decls.push(node(at, 'Function', id, [...params, block()], result));
  }
  return node(start, 'Program', '', decls);
}
