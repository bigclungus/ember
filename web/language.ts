import type { Ty, Shape } from './types.js';
import { request, Op, metadata } from './toolchain.js';

// Offsets are half-open UTF-16 ranges, directly usable by the editor.
export interface Span { file?: string; start: number; end: number; line: number; col: number }
export interface Token extends Span { kind: string; text: string; docs?: string }
export type Kind = 'TypeAlias' | 'Struct' | 'Enum' | 'Variant' | 'Member' | 'Construct' | 'Init' | 'Tuple' | 'Switch' | 'Match' | 'VariantPattern' | 'PatternField' | 'Ignore' | 'LetName' | 'TuplePattern' | 'ArrayPattern' | 'Arm' | 'Bind' | 'Program' | 'Function' | 'Lambda' | 'Parameter' | 'Block' | 'Let' | 'Return' |
  'Break' | 'Continue' | 'Discard' | 'If' | 'Loop' | 'While' | 'Call' | 'Cast' |
  'Binary' | 'Unary' | 'Name' | 'Number' | 'Assign' | 'Unit' | 'Array' | 'Repeat' | 'Index' | 'Range' | 'Field' | 'String' | 'Char' | 'Bool' | 'Static' | 'Sizeof' | 'Asm' | 'AsmInput' | 'AsmBody' | 'AsmLine';
export interface Tree extends Span {
  docs?: string;
  inline?: boolean;
  noinline?: boolean;
  kind: Kind;
  text: string;
  children: Tree[];
  annotation?: string;
  owner?: string;
  declared?: Ty;
  typeParams?: Ty[];
  typeArgs?: Ty[];
  value?: string;
  field?: Span;
  form?: Shape['form'] | 'expression' | 'implicit' | 'trailing' | 'infix' | 'deref' | 'ifLet' | 'letElse';
}
export class Diagnostic extends Error {
  constructor(public at: Span, public reason: string) {
    super((at.file ? at.file + ' · ' : '') + 'Line ' + at.line + ', column ' + at.col + ' · ' + reason);
  }
}
export const sourceToken = new RegExp(metadata.pattern);
export const keywords: ReadonlySet<string> = new Set(metadata.keywords.split(' '));

export function lex(source: string, tokens: Token[] = [], tolerant = false) {
  const [result, error] = request<[Token[],{at:Span;reason:string}|null]>(Op.Lex,source,+tolerant);
  for (const token of result) tokens.push(token);
  if (error) throw new Diagnostic(error.at,error.reason);
  return tokens;
}
export function upgradeDeclarations(source: string) {
  return request<string>(Op.Upgrade, source);
}

// Both symbol indexes read unfinished source. Skip annotation arguments as
// one balanced unit so words, braces and strings inside cannot create symbols.
// This is editor recovery only and does not change what the parser accepts.
export function symbolTokens(source: string) {
  const tokens = lex(source, [], true);
  const result: Token[] = [];
  let pending: string | undefined;
  let end = 0;
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (pending && /\n[ \t\r]*(?:\n|\/\/\/\/)/.test(source.slice(end, t.start))) pending = undefined;
    if (t.text === '@' && tokens[i-1]?.text !== 'return' && /^(identifier|keyword)$/.test(tokens[i + 1]?.kind)) {
      pending = t.docs ?? pending;
      i++;
      if (tokens[i + 1]?.text === '(') {
        let depth = 0;
        do {
          const arg = tokens[++i];
          if (arg.text === '(') depth++;
          if (arg.text === ')') depth--;
        } while (depth && i + 1 < tokens.length);
      }
      end = tokens[i].end;
      continue;
    }
    if (pending) t.docs ??= pending;
    pending = undefined;
    result.push(t);
  }
  return result;
}

// Unknown modifiers lex as identifiers until the language reserves them.
// Stay on the declaration line for those, so an unrelated preceding
// expression cannot donate a comment across an optional semicolon.
export function declarationStart(tokens: Token[], i: number) {
  while (i > 0) {
    const prev = tokens[i - 1];
    if (prev.text !== 'asm' && prev.text !== 'infix' && prev.text !== 'inline' &&
        (prev.line !== tokens[i].line || !['identifier', 'keyword'].includes(prev.kind))) break;
    i--;
  }
  return tokens[i];
}

// Both symbol indexes need the final identifier in fn Vec<T>::pick<U>.
export function functionName(tokens: Token[], start: number) {
  let i = start + 1;
  if (tokens[i]?.text === '<') {
    let depth = 0;
    do {
      const t = tokens[i++].text;
      if (t === '<') depth++;
      else if (t === '>') depth--;
      else if (t === '>>') depth -= 2;
      else if (['{', ';', '=', 'fn'].includes(t)) return start;
    } while (depth > 0 && i < tokens.length);
  }
  return tokens[i]?.text === '::' ? i + 1 : start;
}
