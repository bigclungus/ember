// size counts ABI word slots. bytes counts actual storage, including packed array elements.
export class Ty {
  constructor(readonly name: string, readonly kind: string = name,
    readonly size = 1, readonly element?: Ty, readonly length?: number,
    readonly args?: Ty[], readonly result?: Ty) {}
  toString() { return this.name; }
  get symbolic(): boolean { return this.kind === 'parameter' || (this.array && this.element!.symbolic); }
  get numeric() { return this === UINT || this === INT || this === BYTE; }
  get pointer() { return this.kind === 'pointer'; }
  get slice() { return this.kind === 'slice'; }
  get array() { return this.kind === 'array'; }
  get callable() { return this.kind === 'function'; }
  get narrow() { return this === CHAR || this === BOOL || this === BYTE; }
  get bytes(): number { return this.array ? this.stride*this.length! : this.narrow ? 1 : this.size*4; }
  get stride(): number { return this.element!.bytes; }
  get packed(): boolean { return this.array ? this.element!.packed : this.narrow; }
  same(other: Ty) { return this.name === other.name; }
}
export const BYTE = new Ty('byte'), UINT = new Ty('uint'), INT = new Ty('int'), BOOL = new Ty('bool'), CHAR = new Ty('char');
export const UNIT = new Ty('()', 'unit', 0), NEVER = new Ty('!', 'never', 0);
export const primitives = new Map([UINT,BYTE,INT,BOOL,CHAR].map(t => [t.name,t]));
export function pointer(t: Ty) { return new Ty('*' + t,'pointer',1,t); }
export function slice(t: Ty) { return new Ty('&[' + t + ']','slice',2,t); }
export function array(t: Ty, count: number) {
  return new Ty('[' + t + '; ' + count + ']','array',Math.ceil(t.bytes*count/4),t,count);
}
export function signature(args: Ty[], result: Ty) {
  return new Ty('(' + args.join(', ') + ') -> ' + result,'function',1,undefined,undefined,args,result);
}
// Explicit casts are directional. Never infer a path through intermediate types.
const scalarCasts = new Map<Ty,readonly Ty[]>([
  [BOOL, [UINT, INT, BYTE]],
  [BYTE, [UINT, INT, CHAR, BOOL]],
  [CHAR, [BYTE, UINT, INT]],
  [INT,  [UINT, BYTE, CHAR, BOOL]],
  [UINT, [INT, BYTE, CHAR, BOOL]],
]);

export function canCast(from: Ty, to: Ty): boolean {
  if (from.pointer) return to === UINT || to.pointer;
  if (from.array || from.slice) return to.pointer && from.element!.same(to.element!);
  if (to.pointer) return from === UINT;
  return scalarCasts.get(from)?.includes(to) ?? false;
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
