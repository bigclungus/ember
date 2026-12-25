import type { Ty, Shape } from './types.js';
import { request, Op, metadata } from './toolchain.js';

// Offsets are half-open UTF-16 ranges, directly usable by the editor.
export interface Span { file?: string; start: number; end: number; line: number; col: number }
export interface Token extends Span { kind: string; text: string; docs?: string }
export type Kind = 'TypeAlias' | 'Struct' | 'Enum' | 'Variant' | 'Member' | 'Construct' | 'Init' | 'Tuple' | 'Switch' | 'Arm' | 'Bind' | 'Program' | 'IO' | 'Function' | 'Lambda' | 'Parameter' | 'Block' | 'Let' | 'Return' |
  'Break' | 'Continue' | 'Discard' | 'If' | 'Loop' | 'While' | 'Call' | 'Cast' |
  'Binary' | 'Unary' | 'Name' | 'Number' | 'Assign' | 'Unit' | 'Array' | 'Repeat' | 'Index' | 'Range' | 'Field' | 'String' | 'Char' | 'Bool' | 'Static' | 'Sizeof' | 'Asm' | 'AsmInput' | 'AsmBody' | 'AsmLine';
export interface Tree extends Span {
  docs?: string;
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
  form?: Shape['form'] | 'expression' | 'implicit' | 'trailing' | 'infix';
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
