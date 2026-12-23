// One word for scalars, two for slices, inline storage for fixed arrays.
export class Ty {
  constructor(readonly name: string, readonly kind: string = name,
    readonly size = 1, readonly element?: Ty, readonly length?: number,
    readonly args?: Ty[], readonly result?: Ty) {}
  toString() { return this.name; }
  get numeric() { return this === UINT || this === INT; }
  get pointer() { return this.kind === 'pointer'; }
  get slice() { return this.kind === 'slice'; }
  get array() { return this.kind === 'array'; }
  get callable() { return this.kind === 'function'; }
  get stride() { return this.element!.size; }
  same(other: Ty) { return this.name === other.name; }
}
export const UINT = new Ty('uint'), INT = new Ty('int'), BOOL = new Ty('bool'), CHAR = new Ty('char');
export const UNIT = new Ty('()', 'unit', 0), NEVER = new Ty('!', 'never', 0);
export const primitives = new Map([UINT,INT,BOOL,CHAR].map(t => [t.name,t]));
export function pointer(t: Ty) { return new Ty('*' + t,'pointer',1,t); }
export function slice(t: Ty) { return new Ty('*[' + t + ']','slice',2,t); }
export function array(t: Ty, count: number) {
  return new Ty('[' + t + '; ' + count + ']','array',t.size*count,t,count);
}
export function signature(args: Ty[], result: Ty) {
  return new Ty('(' + args.join(', ') + ') -> ' + result,'function',1,undefined,undefined,args,result);
}
export function displayWord(t: Ty, word: number) {
  if (t === INT) return String(word | 0);
  if (t === BOOL) return word ? 'true' : 'false';
  if (t === CHAR) {
    const n = word & 127;
    const ch = n === 0 ? '\\0' : n === 10 ? '\\n' : n === 9 ? '\\t' :
      n >= 32 && n < 127 ? String.fromCharCode(n) : '\\x' + n.toString(16).padStart(2,'0');
    return "'" + ch + "' (" + n + ")";
  }
  return String(word >>> 0);
}
